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
async fn floorplan_concurrent_flow_saves_preserve_all_distinct_ids() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(45))
        .build()
        .unwrap();
    let token = login(&client, &gateway).await;
    let project = gateway.directory.join("project");
    std::fs::create_dir_all(&project).unwrap();
    let flow_file = project.join("floorplan/custom-flows.json");
    let endpoint = format!(
        "{}/api/floorplan/api/flows?{}",
        gateway.base,
        encode(&project)
    );
    let alternate = format!(
        "{}/api/floorplan/api/flows?{}",
        gateway.base,
        encode(&project.join("unused").join(".."))
    );

    let denied = client
        .post(&endpoint)
        .json(&json!({"flow": {"id": "unauthorized", "steps": []}}))
        .send()
        .await
        .unwrap();
    assert_eq!(denied.status(), reqwest::StatusCode::UNAUTHORIZED);
    assert!(!flow_file.exists());

    let ids: Vec<_> = (0..16).map(|index| format!("flow-{index:02}")).collect();
    let saves = ids.iter().enumerate().map(|(index, id)| {
        let request = client
            .post(if index % 2 == 0 {
                &endpoint
            } else {
                &alternate
            })
            .bearer_auth(&token)
            .json(&json!({"flow": {"id": id, "steps": []}}));
        async move {
            let response = request
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json::<Value>()
                .await
                .unwrap();
            assert!(
                response["flows"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|flow| flow["id"] == id.as_str())
            );
        }
    });
    futures_util::future::join_all(saves).await;

    let stored: Value = client
        .get(&endpoint)
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let flows = stored["flows"].as_array().unwrap();
    let mut stored_ids: Vec<_> = flows
        .iter()
        .map(|flow| flow["id"].as_str().unwrap())
        .collect();
    stored_ids.sort_unstable();
    assert_eq!(stored_ids, ids);
    let persisted: Value = serde_json::from_slice(&std::fs::read(&flow_file).unwrap()).unwrap();
    assert_eq!(persisted, stored);

    let replaced: Value = client
        .post(&endpoint)
        .bearer_auth(&token)
        .json(&json!({"flow": {"id": ids[0], "title": "Updated", "steps": []}}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let remaining = replaced["flows"].as_array().unwrap();
    assert_eq!(remaining.len(), ids.len());
    assert_eq!(remaining.last().unwrap()["id"], ids[0]);
    assert_eq!(remaining.last().unwrap()["title"], "Updated");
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
async fn floorplan_refresh_build_excludes_same_project_scan() {
    let gateway = Gateway::start_configured(|directory, command| {
        let skill = directory.join("skill");
        let scripts = skill.join("scripts");
        std::fs::create_dir_all(&scripts).unwrap();
        std::fs::write(
            scripts.join("scan.mjs"),
            r#"set -eu
[ "$1" = "$PWD" ]
cache=floorplan/.cache/scan.json
generation=1
if [ -f "$cache" ]; then
    generation=2
fi
printf '{"generation":%s}' "$generation" > "$cache"
printf 'scan:%s\n' "$generation" >> invocations
"#,
        )
        .unwrap();
        std::fs::write(
            scripts.join("build.mjs"),
            r#"set -eu
[ "$1" = "$PWD" ]
cache=floorplan/.cache/scan.json
printf 'build:start:%s\n' "$(cat "$cache")" >> invocations
touch build-started
attempt=0
while [ ! -f release-build ]; do
    [ "$attempt" -lt 200 ]
    attempt=$((attempt + 1))
    sleep 0.05
done
printf 'build:finish:%s\n' "$(cat "$cache")" >> invocations
cp "$cache" floorplan/graph.json
"#,
        )
        .unwrap();
        command
            .env("JAIT_FLOORPLAN_SKILL_DIR", skill)
            .env("JAIT_NODE_BIN", "/bin/sh");
    });
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap();
    let token = login(&client, &gateway).await;
    let project = gateway.directory.join("project-a");
    let other_project = gateway.directory.join("project-b");
    std::fs::create_dir(&project).unwrap();
    std::fs::create_dir(&other_project).unwrap();

    let endpoint = |phase: &str| format!("{}/api/floorplan/{phase}", gateway.base);
    let request = |phase, root: &Path| {
        client
            .post(endpoint(phase))
            .bearer_auth(&token)
            .json(&json!({"projectRoot": root}))
    };
    let refresh = tokio::spawn(request("refresh", &project).send());
    tokio::time::timeout(Duration::from_secs(4), async {
        while !project.join("build-started").is_file() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("refresh build never reached its checkpoint");

    let denied = client
        .post(endpoint("scan"))
        .json(&json!({"projectRoot": project}))
        .send()
        .await
        .unwrap();
    assert_eq!(denied.status(), reqwest::StatusCode::UNAUTHORIZED);

    let alias = project.join(".");
    let mut same_project_scan = tokio::spawn(request("scan", &alias).send());
    let other_scan: Value = tokio::time::timeout(
        Duration::from_secs(3),
        request("scan", &other_project).send(),
    )
    .await
    .expect("a scan for another project waited for the build")
    .unwrap()
    .error_for_status()
    .unwrap()
    .json()
    .await
    .unwrap();
    assert_eq!(other_scan["ok"], true);
    assert_eq!(
        std::fs::read_to_string(other_project.join("invocations")).unwrap(),
        "scan:1\n",
    );

    let early_scan = tokio::time::timeout(Duration::from_secs(2), &mut same_project_scan).await;
    std::fs::write(project.join("release-build"), "").unwrap();
    assert!(
        early_scan.is_err(),
        "the same-project scan finished while the build was held"
    );

    for (phase, response) in [("refresh", refresh), ("scan", same_project_scan)] {
        let result: Value = response
            .await
            .unwrap()
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(result["ok"], true, "{phase}: {result}");
    }
    assert_eq!(
        std::fs::read_to_string(project.join("invocations")).unwrap(),
        concat!(
            "scan:1\n",
            "build:start:{\"generation\":1}\n",
            "build:finish:{\"generation\":1}\n",
            "scan:2\n",
        ),
    );
    assert_eq!(
        std::fs::read_to_string(project.join("floorplan/graph.json")).unwrap(),
        r#"{"generation":1}"#,
    );
    assert_eq!(
        std::fs::read_to_string(project.join("floorplan/.cache/scan.json")).unwrap(),
        r#"{"generation":2}"#,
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

    let with_options = execute(
        "floorplan.query",
        json!({"command": "overview", "args": ["--limit", "4", "--kind", "module"]}),
    )
    .await;
    assert_eq!(with_options["ok"], true, "{with_options}");
    assert_eq!(with_options["projectRoot"], json!(project));
    assert_eq!(with_options["message"], result["message"]);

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

    let blank = execute("floorplan.status", json!({"projectRoot":"   "})).await;
    assert_eq!(blank, status);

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

fn bundled_skill_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../gateway/skills/floorplan")
        .canonicalize()
        .unwrap()
}

#[tokio::test]
async fn bundled_floorplan_status_reports_stages_and_leaves_legacy_files_in_place() {
    let gateway = Gateway::start();
    let project = gateway.directory.join("status-project");
    std::fs::create_dir(&project).unwrap();
    let script = bundled_skill_dir().join("scripts/status.mjs");
    let status = |state: &str, legacy: bool| {
        let output = Command::new("node")
            .current_dir(&project)
            .arg(&script)
            .arg("--json")
            .env_remove("NODE_OPTIONS")
            .env_remove("NODE_PATH")
            .output()
            .expect("run the bundled Floorplan status command");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let body: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(body["schema"], "floorplan/status-result@1");
        assert_eq!(body["ok"], true);
        assert_eq!(body["state"], state, "{body}");
        assert_eq!(body["legacy"], legacy, "{body}");
        body
    };
    let output = project.join("floorplan");
    status("none", false);
    assert!(!output.exists());

    std::fs::create_dir(&output).unwrap();
    std::fs::write(output.join("architecture.json"), "{}").unwrap();
    status("unbuilt", false);
    std::fs::write(output.join("plan.json"), "{}").unwrap();
    status("blueprint-started", false);
    let mut graph = json!({
        "meta": {
            "generatedAt": "2026-01-02T03:04:05.000Z",
            "counts": {"files": 1},
            "blueprint": {"source": "fixture"}
        },
        "nodes": [{"id": "fixture"}]
    });
    std::fs::write(output.join("graph.json"), graph.to_string()).unwrap();
    assert_eq!(status("blueprint", false)["files"], 1);

    graph["meta"].as_object_mut().unwrap().remove("blueprint");
    let graph_text = graph.to_string();
    std::fs::write(output.join("graph.json"), &graph_text).unwrap();
    std::fs::write(output.join("index.html"), "<!doctype html>").unwrap();
    assert_eq!(status("map", false)["nodes"], 1);
    let legacy = project.join("show-code");
    std::fs::rename(&output, &legacy).unwrap();
    let legacy_status = status("map", true);
    assert_eq!(legacy_status["builtAt"], graph["meta"]["generatedAt"]);

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let token = login(&client, &gateway).await;
    let native: Value = client
        .get(format!(
            "{}/api/floorplan?{}",
            gateway.base,
            encode(&project)
        ))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(native["hasMap"], false, "{native}");
    assert_eq!(native["mapDir"].as_str(), output.to_str());
    assert!(!output.exists());
    assert_eq!(
        std::fs::read_to_string(legacy.join("graph.json")).unwrap(),
        graph_text
    );
}

#[test]
fn bundled_floorplan_plan_writes_a_scan_and_preserves_it_on_validation_error() {
    let project = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../.jait/artifacts/disposable")
        .join(format!("floorplan-plan-{}", uuid::Uuid::new_v4()));
    let output = project.join("floorplan");
    std::fs::create_dir_all(&output).unwrap();
    let plan_path = output.join("plan.json");
    let scan_path = output.join(".cache/scan.json");
    let script = bundled_skill_dir().join("scripts/plan.mjs");
    let mut plan = json!({
        "source": "Local fixture",
        "files": [
            {"path":"web/orders.tsx","screen":"/orders","calls":[" gEt /api/orders "]},
            {"path":"api/orders.ts","services":["orders-feed"],"data":["orders-db"]}
        ],
        "endpoints": [
            {"method":"get","path":"/api/orders","file":"api/orders.ts","access":"signed-in"}
        ]
    });
    std::fs::write(&plan_path, plan.to_string()).unwrap();
    std::fs::write(
        output.join("architecture.json"),
        r#"{"nodes":[{"id":"orders-feed"},{"id":"orders-db"}]}"#,
    )
    .unwrap();
    let run_plan = || {
        Command::new("node")
            .current_dir(&project)
            .arg(&script)
            .env_remove("NODE_OPTIONS")
            .env_remove("NODE_PATH")
            .output()
            .expect("run the bundled Floorplan plan command")
    };
    let valid = run_plan();
    assert!(
        valid.status.success(),
        "{}",
        String::from_utf8_lossy(&valid.stderr)
    );
    let saved = std::fs::read(&scan_path).unwrap();
    let scan: Value = serde_json::from_slice(&saved).unwrap();
    assert_eq!(scan["blueprint"]["source"], "Local fixture");
    assert_eq!(scan["files"][0]["path"], "web/orders.tsx");
    assert_eq!(scan["files"][0]["screens"][0]["url"], "/orders");
    assert_eq!(scan["routes"][0]["method"], "GET");
    assert_eq!(scan["routes"][0]["access"], "signed-in");
    assert_eq!(scan["blueprint"]["access"]["GET /api/orders"], "signed-in");
    assert_eq!(
        scan["http"],
        json!([
            {"from":"web/orders.tsx","to":"api/orders.ts","method":"GET","path":"/api/orders","call":"/api/orders","line":0,"routeLine":0}
        ])
    );
    assert_eq!(
        scan["nodeLinks"],
        json!([
            {"from":"api/orders.ts","to":"orders-feed","kind":"http"},
            {"from":"api/orders.ts","to":"orders-db","kind":"data"}
        ])
    );

    let mut duplicate_plan = plan.clone();
    duplicate_plan["endpoints"]
        .as_array_mut()
        .unwrap()
        .push(json!({"method":"GET","path":"/api/orders","file":"api/orders.ts"}));
    std::fs::write(&plan_path, duplicate_plan.to_string()).unwrap();
    let duplicate = run_plan();
    assert_eq!(duplicate.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&duplicate.stdout)
            .contains(r#"endpoints[1] ("GET /api/orders") duplicates an earlier endpoint"#)
    );
    assert_eq!(std::fs::read(&scan_path).unwrap(), saved);

    plan["files"][1]["services"][0] = json!("missing-service");
    std::fs::write(&plan_path, plan.to_string()).unwrap();
    let invalid = run_plan();
    assert_eq!(invalid.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&invalid.stdout).contains(
        r#"files "api/orders.ts".services "missing-service" is not a node id in architecture.json"#
    ));
    assert_eq!(std::fs::read(&scan_path).unwrap(), saved);
    std::fs::remove_dir_all(&project).unwrap();
}

#[test]
fn bundled_floorplan_recent_reports_cards_and_preserves_highlights() {
    let project = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../.jait/artifacts/disposable")
        .join(format!("floorplan-recent-{}", uuid::Uuid::new_v4()));
    let map = project.join("floorplan");
    let cache = map.join(".cache");
    std::fs::create_dir_all(&cache).unwrap();
    let previous_build = "2026-04-04T00:00:00.000Z";
    let current_build = "2026-04-05T00:00:00.000Z";
    let graph = json!({
        "project": {"name": "Orders"},
        "meta": {"generatedAt": current_build, "repos": []},
        "nodes": [{"id": "orders", "label": "Order desk"}],
        "files": [
            {"p": "web/orders.tsx", "name": "Orders screen", "n": "orders"},
            {"p": "api/orders.ts", "name": "Order handler", "n": "orders"}
        ],
        "routes": [{"f": "api/orders.ts", "m": "GET", "p": "/api/orders"}]
    });
    let changes = json!({
        "since": previous_build,
        "at": current_build,
        "files": {
            "new": [],
            "edited": ["web/orders.tsx"],
            "moved": [{"from": "api/list-orders.ts", "to": "api/orders.ts"}],
            "deleted": []
        },
        "routes": {"new": ["GET /api/orders"], "moved": [], "removed": []}
    });
    let highlights = json!({"updatedAt": previous_build, "tasks": [{"title": "Earlier work"}]});
    let highlights_bytes = serde_json::to_vec_pretty(&highlights).unwrap();
    let highlights_path = map.join("recent-work.json");
    std::fs::write(map.join("graph.json"), graph.to_string()).unwrap();
    std::fs::write(cache.join("changes.json"), changes.to_string()).unwrap();
    std::fs::write(&highlights_path, &highlights_bytes).unwrap();

    let output = Command::new("node")
        .current_dir(&project)
        .arg(bundled_skill_dir().join("scripts/recent.mjs"))
        .args(["--unattended", "--json"])
        .env_remove("NODE_OPTIONS")
        .env_remove("NODE_PATH")
        .output()
        .expect("run the bundled Floorplan recent command");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let body: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(body["schema"], "floorplan/recent-result@1");
    assert_eq!(body["ok"], true);
    assert_eq!(body["project"], "Orders");
    assert_eq!(body["mapBuiltAt"], current_build);
    assert_eq!(body["since"], previous_build);
    assert_eq!(
        body["current"],
        json!({"tasks": 1, "updatedAt": previous_build})
    );
    assert_eq!(body["nothingRecent"], false);
    assert_eq!(body["repos"], json!([]));
    let recent = &body["changedSinceMap"];
    assert_eq!(
        recent["files"]["edited"],
        json!([{
            "path": "web/orders.tsx",
            "card": {"name": "Orders screen", "node": "orders", "nodeLabel": "Order desk", "endpoints": []}
        }])
    );
    assert_eq!(
        recent["files"]["moved"],
        json!([{
            "from": "api/list-orders.ts", "to": "api/orders.ts",
            "card": {"name": "Order handler", "node": "orders", "nodeLabel": "Order desk", "endpoints": ["GET /api/orders"]}
        }])
    );
    assert_eq!(recent["routes"], changes["routes"]);
    assert_eq!(std::fs::read(&highlights_path).unwrap(), highlights_bytes);
    std::fs::remove_dir_all(&project).unwrap();
}

#[test]
fn bundled_floorplan_build_migrates_opted_in_claude_guidance() {
    let project = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../.jait/artifacts/disposable")
        .join(format!("floorplan-claude-{}", uuid::Uuid::new_v4()));
    let map = project.join("floorplan");
    let scan = map.join(".cache/scan.json");
    std::fs::create_dir_all(scan.parent().unwrap()).unwrap();
    std::fs::write(project.join("main.ts"), "export const answer = 42;\n").unwrap();
    std::fs::write(
        map.join("architecture.json"),
        json!({
            "project": {"name": "Fixture", "summary": "Fixture project.", "entrypoints": ["main.ts"]},
            "nodes": [{"id": "app", "label": "App", "kind": "service", "summary": "Fixture application.", "paths": ["main.ts"]}],
        })
        .to_string(),
    )
    .unwrap();

    let skill = bundled_skill_dir();
    let command = |program: &str| {
        let mut command = Command::new(program);
        command
            .current_dir(&project)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("HOME", &project)
            .env("GIT_CONFIG_NOSYSTEM", "1");
        command
    };
    let git = command("git")
        .args(["init", "--quiet", "--template="])
        .output()
        .unwrap();
    assert!(
        git.status.success(),
        "{}",
        String::from_utf8_lossy(&git.stderr)
    );
    let output = command("node")
        .arg(skill.join("scripts/scan.mjs"))
        .args(["--unattended", "--json", "--out"])
        .arg(&scan)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let build = |args: &[&str]| {
        let output = command("node")
            .arg(skill.join("scripts/build.mjs"))
            .args(["--agent=claude", "--json"])
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let body: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(body["schema"], "floorplan/build-result@1");
        assert_eq!(body["ok"], true, "{body}");
    };

    const PERSONAL: &str = "Keep these private notes.\n";
    const START: &str = "<!-- floorplan:start -->";
    const END: &str = "<!-- floorplan:end -->";
    let local = project.join("CLAUDE.local.md");
    let legacy = project.join("CLAUDE.md");
    std::fs::write(&local, PERSONAL).unwrap();
    build(&[]);
    assert_eq!(std::fs::read_to_string(&local).unwrap(), PERSONAL);
    build(&["--unattended", "--claude-md"]);
    assert_eq!(std::fs::read_to_string(&local).unwrap(), PERSONAL);
    build(&["--claude-md"]);
    let current = std::fs::read_to_string(&local).unwrap();
    assert!(current.starts_with(PERSONAL));
    assert!(current.contains("floorplan/query.mjs"));
    assert!(
        command("git")
            .args(["check-ignore", "--quiet", "CLAUDE.local.md"])
            .status()
            .unwrap()
            .success()
    );

    std::fs::write(&local, format!("{PERSONAL}\n{START}\nOld path\n{END}\n")).unwrap();
    std::fs::write(
        &legacy,
        format!("# Project notes\n\n{START}\nOld path\n{END}\n\nKeep this too.\n"),
    )
    .unwrap();
    build(&[]);
    assert_eq!(std::fs::read_to_string(&local).unwrap(), current);
    assert_eq!(
        std::fs::read_to_string(&legacy).unwrap(),
        "# Project notes\n\nKeep this too.\n"
    );
    std::fs::remove_dir_all(&project).unwrap();
}

fn scan_bundled_fixtures(fixtures: &[(&str, &str)]) -> Value {
    let project = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../.jait/artifacts/disposable")
        .join(format!("floorplan-scan-{}", uuid::Uuid::new_v4()));
    for &(name, source) in fixtures {
        let file = project.join(name);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, source).unwrap();
    }
    let scan_path = project.join("floorplan/.cache/scan.json");
    let output = Command::new("node")
        .current_dir(&project)
        .arg(bundled_skill_dir().join("scripts/scan.mjs"))
        .args(["--unattended", "--json", "--out"])
        .arg(&scan_path)
        .env_remove("NODE_OPTIONS")
        .env_remove("NODE_PATH")
        .output()
        .expect("run the bundled Floorplan scanner");
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let scan: Value = serde_json::from_slice(&std::fs::read(&scan_path).unwrap()).unwrap();
    std::fs::remove_dir_all(&project).unwrap();
    scan
}

#[test]
fn bundled_floorplan_scan_classifies_files_and_skips_generated_directories() {
    let scan = scan_bundled_fixtures(&[
        ("src/main.ts", "export const value = 42;"),
        ("tsconfig.json", "{}"),
        (
            "assets/icon.svg",
            "<svg xmlns=\"http://www.w3.org/2000/svg\"/>",
        ),
        ("data/records.json", "[]"),
        ("bun.lock", "{}"),
        ("src/client.min.js", "const a=1;"),
        ("dist/main.js", "export const value = 42;"),
    ]);
    let files = scan["files"].as_array().unwrap();
    for (path, category, language) in [
        ("src/main.ts", "code", Some("typescript")),
        ("tsconfig.json", "config", Some("json")),
        ("assets/icon.svg", "asset", None),
        ("data/records.json", "data", None),
        ("bun.lock", "lock", None),
        ("src/client.min.js", "generated", None),
    ] {
        let file = files
            .iter()
            .find(|file| file["path"] == path)
            .unwrap_or_else(|| panic!("missing {path} in the scan"));
        assert_eq!(file["category"], category, "{path}");
        assert_eq!(file["lang"], json!(language), "{path}");
    }
    assert!(files.iter().all(|file| file["path"] != "dist/main.js"));
    assert!(
        scan["skipped"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| { entry["path"] == "dist" && entry["reason"] == "ignored directory" })
    );
}

#[test]
fn bundled_floorplan_scan_composes_router_mounts_and_links_client_calls() {
    let orders = "src/orders.ts";
    let client = "src/client.ts";
    let scan = scan_bundled_fixtures(&[
        (
            "src/server.ts",
            r#"
            import { Hono } from 'hono';
            import api from './api';
            const app = new Hono();
            app.route('/api', api);
            export default app;
        "#,
        ),
        (
            "src/api.ts",
            r#"
            import { Hono } from 'hono';
            import orders from './orders';
            const api = new Hono();
            api.route('/orders', orders);
            export default api;
        "#,
        ),
        (
            orders,
            r#"
            import { Hono } from 'hono';
            const orders = new Hono();
            orders.get('/:id', (c) => c.json({id:c.req.param('id')}));
            export default orders;
        "#,
        ),
        (
            client,
            "export async function getOrder() { return fetch('/api/orders/42'); }",
        ),
    ]);
    let path = "/api/orders/:id";
    let routes = scan["routes"].as_array().unwrap();
    assert_eq!(routes.len(), 1, "{routes:?}");
    assert_eq!(routes[0]["file"], orders);
    assert_eq!(routes[0]["method"], "GET");
    assert_eq!(routes[0]["path"], path);
    let requests = scan["http"].as_array().unwrap();
    assert_eq!(requests.len(), 1, "{requests:?}");
    assert_eq!(requests[0]["from"], client);
    assert_eq!(requests[0]["to"], orders);
    assert_eq!(requests[0]["method"], "GET");
    assert_eq!(requests[0]["path"], path);
    assert_eq!(requests[0]["call"], "/api/orders/42");
}

#[test]
fn bundled_floorplan_scan_maps_file_based_screens() {
    let next = "app/(account)/orders/[id]/page.tsx";
    let intercepted = "app/orders/@modal/(.)details/page.tsx";
    let private = "app/_draft/page.tsx";
    let svelte = "src/routes/orders/[id=integer]/+page.svelte";
    let remix = "app/routes/orders.$id.tsx";
    let page = "export default function OrderPage() { return null; }";
    let scan = scan_bundled_fixtures(&[
        (next, page),
        (intercepted, page),
        (private, page),
        (svelte, "<h1>Order</h1>"),
        (remix, page),
    ]);
    let files = scan["files"].as_array().unwrap();
    let screens = |path: &str| {
        &files
            .iter()
            .find(|file| file["path"] == path)
            .unwrap_or_else(|| panic!("missing {path} in the scan"))["screens"]
    };
    for (path, framework) in [(next, "next-app"), (svelte, "sveltekit"), (remix, "remix")] {
        assert_eq!(
            screens(path),
            &json!([{"fw":framework,"url":"/orders/:id"}])
        );
    }
    assert!(screens(intercepted).is_null());
    assert!(screens(private).is_null());
}

#[test]
fn bundled_floorplan_scan_maps_supabase_function_entries() {
    let standalone = "supabase/functions/list-items/index.ts";
    let router = "supabase/functions/invoices/index.ts";
    let shared = "supabase/functions/_shared/index.ts";
    let scan = scan_bundled_fixtures(&[
        (standalone, "Deno.serve(() => new Response('items'));"),
        (
            router,
            "import { Hono } from 'npm:hono';\nconst app = new Hono();\napp.get('/invoices/list', (context) => context.text('invoices'));",
        ),
        (
            shared,
            "export const serve = () => Deno.serve(() => new Response('shared'));",
        ),
    ]);
    let routes = scan["routes"].as_array().unwrap();
    for (file, method, path) in [
        (standalone, "ANY", "/functions/v1/list-items"),
        (router, "GET", "/functions/v1/invoices/list"),
    ] {
        assert!(
            routes.iter().any(|route| {
                route["file"] == file && route["method"] == method && route["path"] == path
            }),
            "missing {method} {path} for {file} in {routes:?}"
        );
    }
    assert!(
        scan["files"]
            .as_array()
            .unwrap()
            .iter()
            .any(|file| file["path"] == shared)
    );
    assert!(!routes.iter().any(|route| route["file"] == shared));
}

#[test]
fn bundled_floorplan_scan_maps_bun_route_tables_without_client_requests() {
    let server = "src/server.ts";
    let client = "src/client.ts";
    let scan = scan_bundled_fixtures(&[
        (
            server,
            r#"
            Bun.serve({
                routes: {
                    "/items": {
                        GET: () => new Response("items"),
                        POST: () => new Response("created"),
                    },
                    "/health": new Response("ok"),
                    "/fallback": false,
                },
            });
        "#,
        ),
        (
            client,
            r#"
            export const request = {
                method: "POST",
                path: "/client-request",
                fetch: () => fetch("/client-request"),
            };
        "#,
        ),
    ]);
    let routes = scan["routes"].as_array().unwrap();
    for (method, path) in [("GET", "/items"), ("POST", "/items"), ("ANY", "/health")] {
        assert!(
            routes.iter().any(|route| {
                route["file"] == server && route["method"] == method && route["path"] == path
            }),
            "missing {method} {path} for {server} in {routes:?}"
        );
    }
    assert!(
        scan["files"]
            .as_array()
            .unwrap()
            .iter()
            .any(|file| file["path"] == client)
    );
    assert!(!routes.iter().any(|route| route["file"] == client));
    assert!(!routes.iter().any(|route| route["path"] == "/fallback"));
}

#[test]
fn bundled_floorplan_scan_maps_serverless_http_events_to_handlers() {
    let config = "serverless.yml";
    let handlers = "src/items.ts";
    let scheduled = "src/refresh.ts";
    let scan = scan_bundled_fixtures(&[
        (
            config,
            r#"service: items
functions:
  list:
    handler: src/items.list
    events:
      - http:
          method: get
          path: items
          authorizer: signedIn
  create:
    handler: src/items.create
    events:
      - httpApi: POST /items
  refresh:
    handler: src/refresh.run
    events:
      - schedule: rate(1 hour)
"#,
        ),
        (
            handlers,
            "export function list() { return 'items'; }\nexport function create() { return 'created'; }",
        ),
        (scheduled, "export function run() { return 'refreshed'; }"),
    ]);
    let routes = scan["routes"].as_array().unwrap();
    for (method, handler, auth) in [
        ("GET", "list", json!("signedIn")),
        ("POST", "create", Value::Null),
    ] {
        let route = routes
            .iter()
            .find(|route| route["method"] == method && route["path"] == "/items")
            .unwrap_or_else(|| panic!("missing {method} /items in {routes:?}"));
        assert_eq!(route["file"], handlers);
        assert_eq!(route["handler"], handler);
        assert_eq!(route["framework"], "serverless");
        assert_eq!(route["config"], config);
        assert_eq!(route["auth"], auth);
    }
    assert!(
        scan["files"]
            .as_array()
            .unwrap()
            .iter()
            .any(|file| file["path"] == scheduled)
    );
    assert!(!routes.iter().any(|route| route["file"] == scheduled));
}

#[test]
fn bundled_floorplan_scan_links_nuxt_auto_imports() {
    let page = "app/pages/index.vue";
    let component = "app/components/base/BaseButton.vue";
    let composable = "app/composables/useItems.ts";
    let server = "server/api/items.ts";
    let scan = scan_bundled_fixtures(&[
        ("nuxt.config.ts", "export default defineNuxtConfig({})"),
        (
            page,
            "<script setup>const items = useItems()</script>\n<template><LazyBaseButton /></template>",
        ),
        (component, "<template><button /></template>"),
        (composable, "export function useItems() { return []; }"),
        (
            server,
            "export default defineEventHandler(() => useItems())",
        ),
    ]);
    let edges = scan["edges"].as_array().unwrap();
    for (target, name) in [(component, "BaseButton"), (composable, "useItems")] {
        let edge = edges
            .iter()
            .find(|edge| edge["from"] == page && edge["to"] == target)
            .unwrap_or_else(|| panic!("missing Nuxt auto-import from {page} to {target}"));
        assert_eq!(edge["names"], json!([name]));
    }
    assert!(
        scan["files"]
            .as_array()
            .unwrap()
            .iter()
            .any(|file| file["path"] == server)
    );
    assert!(
        !edges
            .iter()
            .any(|edge| edge["from"] == server && edge["to"] == composable)
    );
}

#[test]
fn bundled_floorplan_scan_resolves_tsconfig_alias_fallbacks() {
    let entry = "src/features/list.ts";
    let model = "src/lib/item.ts";
    let formatter = "src/features/format.ts";
    let scan = scan_bundled_fixtures(&[
        (
            "tsconfig.json",
            r#"{"compilerOptions":{"paths":{"@lib/*":["./missing/*","./src/lib/*"]}}}"#,
        ),
        (
            entry,
            "import { item } from '@lib/item';\nimport { format } from './format.js';\nexport const label = format(item);",
        ),
        (model, "export const item = 'widget';"),
        (formatter, "export const format = (value: string) => value;"),
    ]);
    let edges = scan["edges"].as_array().unwrap();
    for (target, name) in [(model, "item"), (formatter, "format")] {
        let edge = edges
            .iter()
            .find(|edge| edge["from"] == entry && edge["to"] == target)
            .unwrap_or_else(|| panic!("missing import from {entry} to {target}"));
        assert_eq!(edge["names"], json!([name]));
    }
}

#[test]
fn bundled_floorplan_scan_keeps_original_names_for_aliased_bindings() {
    let source = "src/item.ts";
    let reader = "src/reader.ts";
    let barrel = "src/index.ts";
    let scan = scan_bundled_fixtures(&[
        (
            source,
            "export type Item = string;\nexport function createItem(): Item { return 'widget'; }",
        ),
        (
            reader,
            "import { type Item as Listing, createItem as make } from './item';\nexport const item: Listing = make();",
        ),
        (barrel, "export { createItem as makeItem } from './item';"),
    ]);
    let edges = scan["edges"].as_array().unwrap();
    for (from, names) in [
        (reader, json!(["Item", "createItem"])),
        (barrel, json!(["createItem"])),
    ] {
        let edge = edges
            .iter()
            .find(|edge| edge["from"] == from && edge["to"] == source)
            .unwrap_or_else(|| panic!("missing import from {from} to {source}"));
        assert_eq!(edge["names"], names);
    }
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
            if rest.len() >= "</script".len()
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

    let skill_dir = bundled_skill_dir();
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
    std::fs::create_dir_all(project.join("src/reports")).unwrap();
    std::fs::write(
        project.join("src/reports/index.ts"),
        "export const report = 'monthly';\n",
    )
    .unwrap();
    std::fs::write(
        project.join("src/httpAPI.ts"),
        "export const endpoint = '/metrics';\n",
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

    let output = project.join("floorplan");
    let graph: Value =
        serde_json::from_slice(&std::fs::read(output.join("graph.json")).unwrap()).unwrap();
    let files = graph["files"].as_array().unwrap();
    for (path, label) in [
        ("src/reports/index.ts", "Reports"),
        ("src/httpAPI.ts", "HTTP API"),
    ] {
        let file = files
            .iter()
            .find(|file| file["p"] == path)
            .unwrap_or_else(|| panic!("Floorplan graph is missing {path}"));
        assert_eq!(file["name"], label);
        assert_eq!(file["auto"], true);
    }

    assert_eq!(
        std::fs::read(output.join("page-safety.mjs")).unwrap(),
        std::fs::read(skill_dir.join("assets/page-safety.mjs")).unwrap()
    );
    let built_page = std::fs::read_to_string(output.join("index.html")).unwrap();
    let policy = built_page
        .lines()
        .find(|line| line.contains("data-floorplan-policy=\"local\""))
        .expect("the Node builder writes a local viewer policy");
    assert!(policy.contains("script-src 'sha256-"));
    assert!(policy.contains("connect-src 'self'"));

    let run_query = |args: &[&str]| {
        Command::new("node")
            .current_dir(&project)
            .arg(output.join("query.mjs"))
            .args(args)
            .env_remove("NODE_OPTIONS")
            .env_remove("NODE_PATH")
            .output()
            .expect("run the generated Floorplan query command")
    };
    let found = run_query(&["find", "src", "--kind", "file", "--limit", "1"]);
    assert!(
        found.status.success(),
        "{}",
        String::from_utf8_lossy(&found.stderr)
    );
    let matches: Vec<Value> = serde_json::from_slice(&found.stdout).unwrap();
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0]["type"], "file");
    assert!(matches[0]["path"].as_str().unwrap().starts_with("src/"));

    let help = run_query(&[]);
    assert_eq!(help.status.code(), Some(0));
    assert!(help.stdout.starts_with(b"commands: overview | find"));
    let unknown = run_query(&["unknown"]);
    assert_eq!(unknown.status.code(), Some(1));
    assert_eq!(unknown.stdout, help.stdout);

    let describe = || {
        let result = Command::new("node")
            .current_dir(&project)
            .arg(skill_dir.join("scripts/describe.mjs"))
            .arg("--json")
            .env_remove("NODE_OPTIONS")
            .env_remove("NODE_PATH")
            .output()
            .expect("run the bundled Floorplan describe command");
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        serde_json::from_slice::<Value>(&result.stdout).unwrap()
    };
    let first = describe();
    assert_eq!(first["schema"], "floorplan/describe-result@1");
    assert_eq!(first["nothingToDo"], false);
    let report_path = "src/reports/index.ts";
    let (worksheet, descriptions, mut skeleton) = first["worksheets"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|sheet| {
            let descriptions = project.join(sheet["descriptions"].as_str().unwrap());
            let skeleton: Value =
                serde_json::from_slice(&std::fs::read(&descriptions).unwrap()).unwrap();
            skeleton["files"].get(report_path)?;
            let worksheet = project.join(sheet["worksheet"].as_str().unwrap());
            Some((worksheet, descriptions, skeleton))
        })
        .expect("the report file has a worksheet and description skeleton");
    assert_eq!(skeleton["files"][report_path]["description"], "");
    let authored = json!({"name": "Report index", "description": "Exports the monthly report."});
    skeleton["files"][report_path] = authored.clone();
    std::fs::write(&descriptions, serde_json::to_vec(&skeleton).unwrap()).unwrap();
    std::fs::write(&worksheet, "stale worksheet").unwrap();

    let repeated = describe();
    assert_eq!(repeated["worksheets"], first["worksheets"]);
    let worksheet_text = std::fs::read_to_string(&worksheet).unwrap();
    assert!(worksheet_text.contains(&format!("## {report_path}")));
    assert!(!worksheet_text.contains("stale worksheet"));
    let updated: Value = serde_json::from_slice(&std::fs::read(&descriptions).unwrap()).unwrap();
    assert_eq!(updated["files"][report_path], authored);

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

#[tokio::test]
async fn floorplan_status_uses_recorded_graph_build_time() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(45))
        .build()
        .unwrap();
    let token = login(&client, &gateway).await;
    let project = gateway.directory.join("status-project");
    let map = project.join("floorplan");
    std::fs::create_dir_all(&map).unwrap();
    let graph = map.join("graph.json");
    let index = map.join("index.html");
    std::fs::File::create(&index)
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1_800_000_000))
        .unwrap();
    let status_url = format!("{}/api/floorplan?{}", gateway.base, encode(&project));
    let graph_time = "2026-01-02T03:04:05.000Z";
    let legacy_time = "2026-02-02T02:02:02.000Z";
    let index_time = "2027-01-15T08:00:00.000Z";

    let denied = client.get(&status_url).send().await.unwrap();
    assert_eq!(denied.status(), 401);

    let cases = [
        (
            json!({"meta": {"generatedAt": graph_time}}),
            Some(graph_time),
            true,
        ),
        (
            json!({"generatedAt": legacy_time, "meta": {"generatedAt": graph_time}}),
            Some(legacy_time),
            true,
        ),
        (
            json!({"generatedAt": 17, "meta": {"generatedAt": graph_time}}),
            Some(graph_time),
            true,
        ),
        (json!({"meta": {"generatedAt": 17}}), Some(index_time), true),
        (json!({}), None, false),
    ];

    for (contents, expected_time, has_map) in cases {
        std::fs::write(&graph, serde_json::to_vec(&contents).unwrap()).unwrap();
        if !has_map {
            std::fs::remove_file(&index).unwrap();
        }
        let status: Value = client
            .get(&status_url)
            .bearer_auth(&token)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(status["builtAt"], json!(expected_time), "{contents}");
        assert_eq!(status["hasMap"], json!(has_map), "{contents}");
    }
}

#[tokio::test]
async fn floorplan_status_accepts_one_utf8_byte_order_mark() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(45))
        .build()
        .unwrap();
    let token = login(&client, &gateway).await;
    let project = gateway.directory.join("marked-status-project");
    let map = project.join("floorplan");
    std::fs::create_dir_all(map.join(".cache")).unwrap();
    std::fs::File::create(map.join("index.html"))
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1_800_000_000))
        .unwrap();
    let status_url = format!("{}/api/floorplan?{}", gateway.base, encode(&project));
    let graph_time = "2026-01-02T03:04:05.000Z";
    let index_time = "2027-01-15T08:00:00.000Z";
    let fixtures = [
        (
            ".cache/scan.json",
            json!({"generatedAt": graph_time, "files": [{}], "routes": [{}, {}]}),
        ),
        (
            "architecture.json",
            json!({"title": "Test architecture", "modules": [{}, {}, {}]}),
        ),
        (
            "graph.json",
            json!({"generatedAt": graph_time, "risks": [{}]}),
        ),
    ];
    let cases = [
        ("", "", true),
        ("\u{feff}", "", true),
        ("\u{feff}\u{feff}", "", false),
        ("\u{feff}", "invalid", false),
        (" \u{feff}", "", false),
    ];

    for (prefix, suffix, present) in cases {
        for (file, value) in &fixtures {
            std::fs::write(map.join(file), format!("{prefix}{value}{suffix}")).unwrap();
        }
        let status: Value = client
            .get(&status_url)
            .bearer_auth(&token)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(status["hasScan"], present, "{status}");
        assert_eq!(status["hasArchitecture"], present, "{status}");
        assert_eq!(status["hasMap"], present, "{status}");
        assert_eq!(
            status["scanAt"],
            json!(present.then_some(graph_time)),
            "{status}"
        );
        assert_eq!(
            status["title"],
            json!(present.then_some("Test architecture")),
            "{status}"
        );
        assert_eq!(
            status["builtAt"],
            if present { graph_time } else { index_time },
            "{status}"
        );
        let expected = if present { [1, 2, 3, 1] } else { [0; 4] };
        for (key, count) in ["files", "endpoints", "modules", "risks"]
            .into_iter()
            .zip(expected)
        {
            assert_eq!(status["counts"][key], count, "{status}");
        }
    }
}
