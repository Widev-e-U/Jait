//! Floorplan requests through the real gateway executable and isolated storage.
#![cfg(unix)]
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::Duration,
};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async, tungstenite::Message};

struct Gateway {
    child: Child,
    directory: PathBuf,
    base: String,
}

impl Gateway {
    fn start() -> Self {
        Self::start_configured(|_, _| {})
    }

    fn start_configured(configure: impl FnOnce(&Path, &mut Command)) -> Self {
        let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/binary-floorplan-tests")
            .join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&directory).unwrap();
        let directory = directory.canonicalize().unwrap();
        let (child, base) = Self::launch(&directory, configure);
        Self {
            child,
            directory,
            base,
        }
    }

    fn launch(directory: &Path, configure: impl FnOnce(&Path, &mut Command)) -> (Child, String) {
        let mut command = Command::new(env!("CARGO_BIN_EXE_jait-gateway"));
        command
            .env_clear()
            .env("HOME", directory)
            .env("JAIT_RUST_APPLICATION", "1")
            .env("JAIT_RUST_PORT", "0")
            .env("JAIT_RUST_PROJECT_ROOT", directory)
            .env("JAIT_RUST_DB", directory.join("gateway.sqlite"))
            .env("JWT_SECRET", "isolated-binary-floorplan-test-secret")
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());
        configure(directory, &mut command);
        let mut child = command.spawn().unwrap();
        let stdout = child.stdout.take().unwrap();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if let Ok(value) = serde_json::from_str::<Value>(&line)
                    && value["event"] == "gateway.ready"
                {
                    let _ = tx.send(value["address"].as_str().unwrap_or("").to_owned());
                    return;
                }
            }
        });
        let address = match rx.recv_timeout(Duration::from_secs(30)) {
            Ok(address) => address,
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("gateway failed to become ready: {error}");
            }
        };
        assert!(address.starts_with("127.0.0.1:"));
        (child, format!("http://{address}"))
    }
}

impl Drop for Gateway {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

fn encode(project: &Path) -> String {
    url::form_urlencoded::Serializer::new(String::new())
        .append_pair("projectRoot", project.to_str().unwrap())
        .finish()
}

const NO_MAP_MESSAGE: &str = "This project has no floor plan yet. Ask Jait to map it first.";

async fn login(client: &reqwest::Client, gateway: &Gateway) -> String {
    let login: Value = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    login["access_token"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn floorplan_serves_status_stores_and_viewer_hooks() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(45))
        .build()
        .unwrap();
    let token = login(&client, &gateway).await;
    let project = gateway.directory.join("project");
    std::fs::create_dir_all(&project).unwrap();
    let query = encode(&project);

    let response = client
        .get(format!("{}/api/floorplan?{query}", gateway.base))
        .send()
        .await
        .unwrap();
    assert!(
        !response.status().is_success(),
        "unauthenticated status was served"
    );

    let status: Value = client
        .get(format!("{}/api/floorplan?{query}", gateway.base))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(status["hasMap"], json!(false), "{status}");

    let missing = client
        .post(format!("{}/api/floorplan/scan", gateway.base))
        .bearer_auth(&token)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), 400);
    assert_eq!(
        missing.json::<Value>().await.unwrap()["error"],
        "projectRoot is required"
    );

    // `build` and `refresh` share the same auth + validation guards. Asserting the
    // guards keeps the contract deterministic: actually invoking the builder script
    // would depend on the machine's node runtime and project contents.
    for route in ["build", "refresh"] {
        let unauthenticated = client
            .post(format!("{}/api/floorplan/{route}", gateway.base))
            .json(&json!({"projectRoot": project}))
            .send()
            .await
            .unwrap();
        assert_eq!(
            unauthenticated.status(),
            401,
            "{route} was served anonymously"
        );

        let no_project = client
            .post(format!("{}/api/floorplan/{route}", gateway.base))
            .bearer_auth(&token)
            .json(&json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(
            no_project.status(),
            400,
            "{route} accepted a missing projectRoot"
        );
        assert_eq!(
            no_project.json::<Value>().await.unwrap()["error"],
            "projectRoot is required",
            "{route}"
        );

        let blank_project = client
            .post(format!("{}/api/floorplan/{route}", gateway.base))
            .bearer_auth(&token)
            .json(&json!({"projectRoot": "   "}))
            .send()
            .await
            .unwrap();
        assert_eq!(
            blank_project.status(),
            400,
            "{route} accepted a blank projectRoot"
        );
    }

    let flows: Value = client
        .get(format!("{}/api/floorplan/api/flows?{query}", gateway.base))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(flows, json!({"flows": []}));

    let saved: Value = client
        .post(format!("{}/api/floorplan/api/flows?{query}", gateway.base))
        .bearer_auth(&token)
        .json(&json!({
            "flow": {"id": "f1", "title": "Login", "steps": [{"path": "src/auth.ts"}]},
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(saved["flows"][0]["id"], "f1", "{saved}");
    assert!(saved.get("ok").is_none(), "{saved}");
    assert!(saved["flows"][0]["createdAt"].is_string());

    let stored: Value = client
        .get(format!("{}/api/floorplan/api/flows?{query}", gateway.base))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(stored["flows"][0]["id"], "f1");
    let written = std::fs::read_to_string(project.join("floorplan/custom-flows.json")).unwrap();
    assert!(written.contains("\"f1\""), "{written}");

    let deleted: Value = client
        .delete(format!("{}/api/floorplan/api/flows?{query}", gateway.base))
        .bearer_auth(&token)
        .json(&json!({"id": "f1"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(deleted["flows"], json!([]));

    let dismissed: Value = client
        .post(format!(
            "{}/api/floorplan/api/health/dismissed?{query}",
            gateway.base
        ))
        .bearer_auth(&token)
        .json(&json!({"id": "cycle-1"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(dismissed["dismissed"][0]["id"], "cycle-1", "{dismissed}");
    assert!(dismissed["dismissed"][0]["at"].is_string(), "{dismissed}");
    assert!(dismissed.get("ok").is_none(), "{dismissed}");
    let listed: Value = client
        .get(format!(
            "{}/api/floorplan/api/health/dismissed?{query}",
            gateway.base
        ))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(listed["dismissed"][0]["id"], "cycle-1");
    let cleared: Value = client
        .delete(format!(
            "{}/api/floorplan/api/health/dismissed?{query}",
            gateway.base
        ))
        .bearer_auth(&token)
        .json(&json!({"id": "cycle-1"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(cleared["dismissed"], json!([]));

    let viewer: Value = client
        .get(format!("{}/api/floorplan/api/status", gateway.base))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        viewer,
        json!({"engine": "jait", "asking": true, "change": false})
    );

    let prompt: Value = client
        .get(format!("{}/api/floorplan/api/cloud/prompt", gateway.base))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(prompt, json!({"show": false}));
    let action: Value = client
        .post(format!("{}/api/floorplan/api/cloud/share", gateway.base))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(action["show"], json!(false));
    assert_eq!(action["ok"], json!(false));
    assert_eq!(
        action["error"],
        "Planning changes runs in Jait chat, not in the map viewer."
    );

    let health: Value = client
        .get(format!("{}/api/floorplan/api/health?{query}", gateway.base))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        health,
        json!({"cli": true, "engine": "jait", "want": "jait", "version": null, "path": null})
    );

    let page = client
        .get(format!("{}/api/floorplan/page?{query}", gateway.base))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(page.status(), 404);
    assert_eq!(
        page.json::<Value>().await.unwrap()["error"],
        "This project has no floor plan yet. Ask Jait to map it."
    );
    let export = client
        .post(format!("{}/api/floorplan/api/export?{query}", gateway.base))
        .bearer_auth(&token)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(export.status(), 409);
    assert_eq!(
        export.json::<Value>().await.unwrap()["error"],
        "The map has not been built yet, so there is nothing to export."
    );

    let asked = client
        .post(format!("{}/api/floorplan/api/ask?{query}", gateway.base))
        .bearer_auth(&token)
        .json(&json!({"question": "what is this?"}))
        .send()
        .await
        .unwrap();
    assert_eq!(asked.status(), 200);
    assert_eq!(
        asked
            .headers()
            .get("content-type")
            .unwrap()
            .to_str()
            .unwrap(),
        "text/event-stream; charset=utf-8"
    );
    let asked = asked.text().await.unwrap();
    assert!(asked.contains("event: failure"), "{asked}");
    assert!(asked.contains(NO_MAP_MESSAGE), "{asked}");

    let change = client
        .post(format!("{}/api/floorplan/api/ask?{query}", gateway.base))
        .bearer_auth(&token)
        .json(&json!({"question": "merge these", "mode": "change"}))
        .send()
        .await
        .unwrap();
    assert_eq!(change.status(), 200);
    let change = change.text().await.unwrap();
    assert!(change.contains("event: failure"), "{change}");
    assert!(change.contains("runs in Jait chat"), "{change}");

    let undo = client
        .post(format!(
            "{}/api/floorplan/api/plan/undo?{query}",
            gateway.base
        ))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(undo.status(), 409);
    let undo = undo.json::<Value>().await.unwrap();
    assert_eq!(undo["ok"], json!(false));
    assert_eq!(undo["error"], "There is no earlier plan to restore.");

    let cancel: Value = client
        .post(format!("{}/api/floorplan/api/cancel", gateway.base))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(cancel, json!({"ok": true}));
}

async fn next_session_event(
    socket: &mut WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>,
    session_id: &str,
    kind: &str,
) -> Value {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Message::Text(text) = socket.next().await.unwrap().unwrap() {
                let event: Value = serde_json::from_str(text.as_ref()).unwrap();
                if event["type"] == kind && event["sessionId"] == session_id {
                    return event;
                }
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {kind} in session {session_id}"))
}

#[tokio::test]
async fn floorplan_scan_build_and_refresh_publish_session_updates() {
    let gateway = Gateway::start_configured(|directory, command| {
        let skill = directory.join("skill");
        let scripts = skill.join("scripts");
        std::fs::create_dir_all(&scripts).unwrap();
        // Exercise the real subprocess boundary with fixture scripts that check their cwd
        // and arguments. These fixtures need only the platform shell.
        std::fs::write(
            scripts.join("scan.mjs"),
            r#"set -eu
[ "$1" = "$PWD" ]
printf '%s' '{"files":[{}]}' > floorplan/.cache/scan.json
printf '%s\n' scan >> invocations
"#,
        )
        .unwrap();
        std::fs::write(
            scripts.join("build.mjs"),
            r#"set -eu
[ "$1" = "$PWD" ]
[ "$2" = --claude-md ]
[ -s floorplan/.cache/scan.json ]
printf '%s' '{}' > floorplan/graph.json
printf '%s' '<html>Floorplan fixture</html>' > floorplan/index.html
printf '%s\n' build >> invocations
"#,
        )
        .unwrap();
        command
            .env("JAIT_FLOORPLAN_SKILL_DIR", skill)
            .env("JAIT_NODE_BIN", "/bin/sh");
    });
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let token = login(&client, &gateway).await;
    let project = gateway.directory.join("project");
    std::fs::create_dir(&project).unwrap();
    let project_record: Value = client
        .post(format!("{}/api/projects", gateway.base))
        .bearer_auth(&token)
        .json(&json!({"title": "Floorplan", "rootPath": project, "nodeId": "gateway"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let session: Value = client
        .post(format!("{}/api/sessions", gateway.base))
        .bearer_auth(&token)
        .json(&json!({"projectId": project_record["id"], "projectPath": project}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let session_id = session["id"].as_str().unwrap();

    let ws_base = gateway.base.replacen("http://", "ws://", 1);
    let (mut socket, _) = tokio::time::timeout(
        Duration::from_secs(5),
        connect_async(format!("{ws_base}/ws?token={token}")),
    )
    .await
    .expect("WebSocket upgrade timed out")
    .unwrap();
    socket
        .send(Message::Text(
            json!({"type": "subscribe", "sessionId": session_id})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    let ack = next_session_event(&mut socket, session_id, "session.created").await;
    assert_eq!(ack["payload"]["subscribed"], true);

    for phase in ["scan", "build", "refresh"] {
        let response: Value = client
            .post(format!("{}/api/floorplan/{phase}", gateway.base))
            .bearer_auth(&token)
            .json(&json!({"projectRoot": project, "sessionId": session_id, "claudeMd": true}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(response["ok"], true, "{phase}: {response}");
        assert_eq!(response["status"]["counts"]["files"], 1, "{phase}");
        assert_eq!(response["status"]["hasMap"], phase != "scan", "{phase}");
        let event = next_session_event(&mut socket, session_id, "ui.command").await;
        assert_eq!(
            event["payload"],
            json!({"command": "floorplan.update", "data": {"projectRoot": project, "phase": phase}}),
        );
    }
    assert_eq!(
        std::fs::read_to_string(project.join("invocations")).unwrap(),
        "scan\nbuild\nscan\nbuild\n",
    );
}

#[tokio::test]
async fn floorplan_events_stream_starts_with_ready() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(45))
        .build()
        .unwrap();
    let token = login(&client, &gateway).await;
    let mut response = client
        .get(format!("{}/api/floorplan/api/events", gateway.base))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(
        response
            .headers()
            .get("content-type")
            .unwrap()
            .to_str()
            .unwrap(),
        "text/event-stream; charset=utf-8"
    );
    let first = tokio::time::timeout(Duration::from_secs(10), response.chunk())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let text = String::from_utf8_lossy(&first);
    assert!(text.contains("event: ready"), "{text}");
}

#[tokio::test]
async fn floorplan_lookup_uses_the_authorized_session_root() {
    let gateway = Gateway::start_configured(|_, command| {
        command.env("PATH", std::env::var_os("PATH").unwrap());
    });
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let token = login(&client, &gateway).await;
    let project = gateway.directory.join("project");
    let map = project.join("floorplan");
    std::fs::create_dir_all(map.join(".cache")).unwrap();
    std::fs::write(map.join(".cache/scan.json"), r#"{"files":[{}]}"#).unwrap();
    std::fs::write(map.join("architecture.json"), r#"{"title":"Session map"}"#).unwrap();
    std::fs::write(map.join("index.html"), "<html>Map fixture</html>").unwrap();
    let graph = json!({
        "project": {"name": "Session map"},
        "generatedAt": "2026-01-02T03:04:05.000Z",
        "nodes": [{"id": "gateway", "label": "Gateway", "kind": "subsystem"}],
        "files": [],
        "links": []
    });
    std::fs::write(map.join("graph.json"), graph.to_string()).unwrap();
    let url = |path: &str| format!("{}/api/{path}", gateway.base);
    let project_record: Value = client
        .post(url("projects"))
        .bearer_auth(&token)
        .json(&json!({"title": "Floor plan", "nodeId": "gateway", "rootPath": project}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let session: Value = client
        .post(url("sessions"))
        .bearer_auth(&token)
        .json(&json!({"projectId": project_record["id"], "projectPath": project}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();

    let execute = async |tool: &str, input: Value| {
        let pending_url = url("consent/pending");
        let request = client
            .post(url("tools/execute"))
            .bearer_auth(&token)
            .json(&json!({"sessionId": session["id"], "tool": tool, "input": input}));
        let approve = async {
            tokio::time::timeout(Duration::from_secs(10), async {
                loop {
                    let pending: Value = client
                        .get(&pending_url)
                        .bearer_auth(&token)
                        .send()
                        .await
                        .unwrap()
                        .error_for_status()
                        .unwrap()
                        .json()
                        .await
                        .unwrap();
                    if let Some(request) = pending["requests"].get(0) {
                        assert_eq!(request["toolName"], tool);
                        assert_eq!(request["sessionId"], session["id"]);
                        let id = request["id"].as_str().unwrap();
                        client
                            .post(url(&format!("consent/{id}/approve")))
                            .bearer_auth(&token)
                            .json(&json!({}))
                            .send()
                            .await
                            .unwrap()
                            .error_for_status()
                            .unwrap();
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(25)).await;
                }
            })
            .await
            .expect("Floor plan tool consent");
        };
        let (response, ()) = tokio::join!(request.send(), approve);
        response
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()
    };
    let result = execute("floorplan.query", json!({"command":"overview"})).await;
    assert_eq!(result["ok"], true, "{result}");
    assert_eq!(result["projectRoot"], json!(project));
    let overview: Value = serde_json::from_str(result["message"].as_str().unwrap()).unwrap();
    assert_eq!(overview["project"], "Session map");
    assert_eq!(overview["systems"][0]["id"], "n:gateway");

    let status = execute("floorplan.status", json!({})).await;
    assert_eq!(status["ok"], true, "{status}");
    assert_eq!(status["projectRoot"], json!(project));
    assert_eq!(status["message"], "Map built 2026-01-02T03:04:05.000Z.");
    assert!(status.get("data").is_none());
    let http_status: Value = client
        .get(url(&format!("floorplan?{}", encode(&project))))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let mut status_payload = status["status"].clone();
    assert_eq!(
        status_payload
            .as_object_mut()
            .expect("status payload")
            .remove("pageLinks"),
        Some(json!([{"pageId": "chat", "title": "Chat", "href": "/"}]))
    );
    assert_eq!(status_payload, http_status);

    let denied = execute(
        "floorplan.query",
        json!({"command":"overview", "projectRoot":gateway.directory}),
    )
    .await;
    assert_eq!(
        denied,
        json!({
            "ok": false,
            "message": "Project root outside authorized scope",
            "data": { "pageLinks": [{ "pageId": "chat", "title": "Chat", "href": "/" }] },
        })
    );
}

#[tokio::test]
async fn real_skill_scan_and_build_embed_every_ui_asset_in_the_viewer_page() {
    // Spawned-script boundary proof against the real reference skill: the
    // native gateway runs the actual scan.mjs/build.mjs from the TS skill
    // directory, and the generated viewer page embeds every ui/*.js asset
    // (scriptCode-transformed, in sorted order) exactly as the TS build does.
    fn script_code(src: &str) -> String {
        // Equivalent of the TS two-step replace in page-safety.mjs.
        let mut result = String::with_capacity(src.len());
        let mut i = 0;
        while i < src.len() {
            let rest = &src[i..];
            if rest.as_bytes().len() >= "</script".len()
                && rest.as_bytes()[.."</script".len()].eq_ignore_ascii_case(b"</script")
            {
                result.push_str("<\\/script");
                i += "</script".len();
            } else if rest.starts_with("<!--") {
                result.push_str("\\x3C!--");
                i += 4;
            } else {
                let ch_len = rest.chars().next().unwrap().len_utf8();
                result.push_str(&rest[..ch_len]);
                i += ch_len;
            }
        }
        result
    }

    let skill_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../gateway/skills/floorplan")
        .canonicalize()
        .unwrap();
    let gateway = Gateway::start_configured(|_, command| {
        command
            .env("JAIT_FLOORPLAN_SKILL_DIR", &skill_dir)
            .env("JAIT_NODE_BIN", "node");
    });
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .build()
        .unwrap();
    let token = login(&client, &gateway).await;
    let project = gateway.directory.join("project");
    std::fs::create_dir_all(project.join("src")).unwrap();
    std::fs::write(
        project.join("src/main.ts"),
        "export const answer = 42;\nconsole.log(answer);\n",
    )
    .unwrap();
    std::fs::write(
        project.join("src/lib.rs"),
        "pub fn greeting() -> &'static str { \"hi\" }\n",
    )
    .unwrap();
    std::fs::write(project.join("README.md"), "# Fixture project\n").unwrap();

    let response: Value = client
        .post(format!("{}/api/floorplan/scan", gateway.base))
        .bearer_auth(&token)
        .json(&json!({"projectRoot": project}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(response["ok"], true, "scan: {response}");

    // The real builder requires the workflow's architecture file between
    // scan and build (references/schema.md); write the minimal valid one.
    std::fs::create_dir_all(project.join("floorplan")).unwrap();
    std::fs::write(
        project.join("floorplan/architecture.json"),
        json!({
            "project": {"name": "Fixture", "summary": "Fixture project.", "entrypoints": ["src/main.ts"]},
            "nodes": [{"id": "app", "label": "App", "kind": "service", "summary": "Fixture application.", "paths": ["src/**"]}],
        })
        .to_string(),
    )
    .unwrap();

    let response: Value = client
        .post(format!("{}/api/floorplan/build", gateway.base))
        .bearer_auth(&token)
        .json(&json!({"projectRoot": project}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(response["ok"], true, "build: {response}");

    let query = encode(&project);
    let page = client
        .get(format!("{}/api/floorplan/page?{query}", gateway.base))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .text()
        .await
        .unwrap();

    let ui_dir = skill_dir.join("assets/ui");
    let mut names: Vec<String> = std::fs::read_dir(&ui_dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".js"))
        .collect();
    names.sort();
    assert_eq!(names.len(), 9, "expected the nine reference ui assets");
    let mut cursor = 0usize;
    for name in &names {
        let marker = format!("/* ui/{name} */");
        let at = page[cursor..]
            .find(&marker)
            .unwrap_or_else(|| panic!("viewer page missing {marker}"));
        cursor += at + marker.len();
        let source = std::fs::read_to_string(ui_dir.join(name)).unwrap();
        assert!(
            page.contains(&script_code(&source)),
            "viewer page does not embed ui/{name} verbatim (scriptCode-transformed)"
        );
    }
}
