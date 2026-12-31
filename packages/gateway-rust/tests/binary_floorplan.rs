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
async fn floorplan_viewer_opens_only_the_scoped_built_page() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(45))
        .build()
        .unwrap();
    let token = login(&client, &gateway).await;
    let project = gateway.directory.join("viewer-project");
    let map = project.join("floorplan");
    std::fs::create_dir_all(&map).unwrap();
    let outside = gateway.directory.join("outside-map.html");
    std::fs::write(&outside, "<html>Synthetic outside map</html>").unwrap();

    let query = encode(&project);
    let url = format!("{}/api/floorplan/page?{query}", gateway.base);
    let page = || client.get(&url).bearer_auth(&token).send();
    let index = map.join("index.html");

    assert_eq!(page().await.unwrap().status(), 404);

    std::os::unix::fs::symlink(&outside, &index).unwrap();
    let response = page().await.unwrap();
    assert_eq!(response.status(), 404);
    assert_eq!(
        response.json::<Value>().await.unwrap()["error"],
        "This project has no floor plan yet. Ask Jait to map it."
    );

    std::fs::remove_file(&index).unwrap();
    std::fs::write(&index, "<html><head></head><body>Scoped map</body></html>").unwrap();
    let response = page().await.unwrap();
    assert_eq!(response.status(), 200);
    let html = response.text().await.unwrap();
    assert!(html.contains("Scoped map"));
    assert!(html.contains("jait-floorplan-embed"));
    assert!(html.contains("/api/floorplan"));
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
    let dismissals_url = format!("{}/api/floorplan/api/health/dismissed", gateway.base);
    let populated_url = format!("{dismissals_url}?{query}");
    let empty_project = gateway.directory.join("empty-project");
    std::fs::create_dir_all(&empty_project).unwrap();
    let empty_url = format!("{dismissals_url}?{}", encode(&empty_project));
    for (url, authenticated, status, expected) in [
        (populated_url.as_str(), true, 200, Some(dismissed)),
        (
            empty_url.as_str(),
            true,
            200,
            Some(json!({"dismissed": []})),
        ),
        (
            dismissals_url.as_str(),
            true,
            400,
            Some(json!({"error": "projectRoot is required"})),
        ),
        (populated_url.as_str(), false, 401, None),
    ] {
        for method in [reqwest::Method::GET, reqwest::Method::HEAD] {
            let request = client.request(method.clone(), url);
            let request = if authenticated {
                request.bearer_auth(&token)
            } else {
                request
            };
            let response = request.send().await.unwrap();
            assert_eq!(response.status().as_u16(), status, "{method} {url}");
            assert_eq!(
                response.headers()[reqwest::header::CACHE_CONTROL],
                "private, no-store",
                "{method} {url}"
            );
            if method == reqwest::Method::HEAD {
                assert!(response.bytes().await.unwrap().is_empty(), "{url}");
            } else if let Some(expected) = &expected {
                assert_eq!(response.json::<Value>().await.unwrap(), *expected, "{url}");
            } else {
                let body: Value = response.json().await.unwrap();
                assert!(body.get("dismissed").is_none(), "{body}");
            }
        }
    }

    let cleared: Value = client
        .delete(&populated_url)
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

#[tokio::test]
async fn floorplan_export_refreshes_health_dismissals_without_private_reasons() {
    const DATA_START: &str = "<script>window.FLOORPLAN = ";
    const PRIVATE_REASON: &str = "private-cycle-129-dismissal-note";
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(45))
        .build()
        .unwrap();
    let token = login(&client, &gateway).await;
    let project = gateway.directory.join("health-project");
    let map = project.join("floorplan");
    std::fs::create_dir_all(&map).unwrap();
    let index = map.join("index.html");
    let dismissed = map.join("health-dismissed.json");
    let issues = json!([
        {"id":"moved-line", "severity":"low", "locations":[{"file":"src/a.ts", "line":99}]},
        {"id":"extra-location", "severity":"medium", "locations":[
            {"file":"src/b.ts", "line":10}, {"file":"src/b.ts", "line":50}
        ]},
        {"id":"raised-severity", "severity":"high", "locations":[{"file":"src/c.ts", "line":5}]},
        {"id":"restored", "severity":"low", "locations":[{"file":"src/d.ts", "line":4}]},
        {"id":"legacy", "severity":"low", "locations":[{"file":"src/e.ts", "line":20}]}
    ]);
    let built = json!({
        "meta": {"root": project},
        "health": {
            "issues": issues,
            "summary": {"high":1, "medium":1, "low":2},
            "dismissed": [{
                "id":"restored", "severity":"low", "locations":["src/d.ts:4"],
                "reason": PRIVATE_REASON
            }]
        }
    });
    let original_page = format!(
        "<html><head><meta charset=\"utf-8\"></head><body>{DATA_START}{built};</script></body></html>"
    );
    std::fs::write(&index, &original_page).unwrap();
    let public_dismissals = json!([
        {"id":"moved-line", "severity":"low", "locations":["src/a.ts:15"]},
        {"id":"extra-location", "severity":"medium", "locations":["src/b.ts:10"]},
        {"id":"raised-severity", "severity":"medium", "locations":["src/c.ts:5"]},
        {"id":"legacy", "locations":["src/e.ts:10", "src/removed.ts:1"]}
    ]);
    let mut current_dismissals = public_dismissals.clone();
    current_dismissals[0]["reason"] = json!(PRIVATE_REASON);
    let current_store = json!({"dismissed": current_dismissals}).to_string();
    std::fs::write(&dismissed, &current_store).unwrap();
    let export_url = format!(
        "{}/api/floorplan/api/export?{}",
        gateway.base,
        encode(&project)
    );

    let anonymous = client
        .post(&export_url)
        .json(&json!({"include":["health"]}))
        .send()
        .await
        .unwrap();
    assert_eq!(anonymous.status(), 401);

    let export_data = async |include: &[&str]| {
        let response = client
            .post(&export_url)
            .bearer_auth(&token)
            .json(&json!({"include":include}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        assert_eq!(
            response.headers()["content-disposition"],
            "attachment; filename=\"health-project-map.html\""
        );
        let html = response.text().await.unwrap();
        assert!(html.contains("data-floorplan-policy=\"export\""));
        assert!(html.contains("connect-src 'none'"));
        assert!(!html.contains(PRIVATE_REASON));
        let (_, script) = html.split_once(DATA_START).unwrap();
        let (data, _) = script.split_once(";</script>").unwrap();
        let data: Value = serde_json::from_str(data).unwrap();
        assert_eq!(data["meta"]["root"], Value::Null);
        assert_eq!(std::fs::read_to_string(&index).unwrap(), original_page);
        data
    };

    let current = export_data(&["health"]).await;
    assert_eq!(current["health"]["issues"], issues);
    assert_eq!(
        current["health"]["summary"],
        json!({"high":1, "medium":1, "low":1})
    );
    assert_eq!(current["health"]["dismissed"], public_dismissals);
    assert_eq!(std::fs::read_to_string(&dismissed).unwrap(), current_store);

    let omitted = export_data(&[]).await;
    assert!(omitted.get("health").is_none());
    assert_eq!(std::fs::read_to_string(&dismissed).unwrap(), current_store);

    let cleared_store = r#"{"dismissed":[]}"#;
    std::fs::write(&dismissed, cleared_store).unwrap();
    let cleared = export_data(&["health"]).await;
    assert_eq!(cleared["health"]["issues"], issues);
    assert_eq!(
        cleared["health"]["summary"],
        json!({"high":1, "medium":1, "low":3})
    );
    assert!(cleared["health"].get("dismissed").is_none());
    assert_eq!(std::fs::read_to_string(&dismissed).unwrap(), cleared_store);

    let outside = gateway.directory.join("outside-health-dismissed.json");
    std::fs::write(&outside, &current_store).unwrap();
    std::fs::remove_file(&dismissed).unwrap();
    std::os::unix::fs::symlink(&outside, &dismissed).unwrap();
    let linked = export_data(&["health"]).await;
    assert_eq!(linked["health"], cleared["health"]);
    assert_eq!(std::fs::read_link(&dismissed).unwrap(), outside);
    assert_eq!(std::fs::read_to_string(&outside).unwrap(), current_store);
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

    let changes_path = map.join(".cache/changes.json");
    let missing_cache = execute("floorplan.query", json!({"command": "cached-changes"})).await;
    assert_eq!(missing_cache["ok"], true, "{missing_cache}");
    assert_eq!(
        serde_json::from_str::<Value>(missing_cache["message"].as_str().unwrap()).unwrap(),
        json!({"changedSinceMap": null, "cards": {}})
    );

    let mut changes_graph = graph.clone();
    changes_graph["files"] =
        json!([{"p": "src/current.ts", "n": "gateway", "name": "Current code"}]);
    let changes_graph_path = map.join("graph.json");
    std::fs::write(&changes_graph_path, changes_graph.to_string()).unwrap();
    // An older cache can omit routes.moved even when its file changes are valid.
    let cached = json!({
        "since": "2026-01-01T00:00:00Z",
        "at": "2026-01-02T09:00:00Z",
        "files": {
            "new": ["src/app.ts"],
            "moved": [{"from": "src/old.ts", "to": "src/current.ts"}],
        },
        "routes": {"new": [], "removed": []},
    });
    let encoded = cached.to_string();
    std::fs::write(&changes_path, &encoded).unwrap();
    let changes = execute("floorplan.query", json!({"command": "cached-changes"})).await;
    assert_eq!(changes["ok"], true, "{changes}");
    assert_eq!(
        serde_json::from_str::<Value>(changes["message"].as_str().unwrap()).unwrap(),
        json!({
            "changedSinceMap": {
                "since": cached["since"],
                "at": cached["at"],
                "files": {
                    "new": ["src/app.ts"],
                    "edited": [],
                    "moved": [{"from": "src/old.ts", "to": "src/current.ts"}],
                    "deleted": [],
                },
                "routes": {"new": [], "moved": [], "removed": []},
            },
            "cards": {"src/current.ts": {"name": "Current code", "node": "gateway"}},
        })
    );
    assert_eq!(std::fs::read_to_string(&changes_path).unwrap(), encoded);
    assert_eq!(
        std::fs::read_to_string(&changes_graph_path).unwrap(),
        changes_graph.to_string()
    );

    let mut malformed = cached;
    malformed["routes"]["moved"] = json!(false);
    std::fs::write(&changes_path, malformed.to_string()).unwrap();
    let malformed = execute("floorplan.query", json!({"command": "cached-changes"})).await;
    assert_eq!(malformed["ok"], false, "{malformed}");
    assert_eq!(malformed["message"], "The cached map changes are invalid.");

    #[cfg(unix)]
    {
        let outside = gateway.directory.join("outside-map-changes.json");
        std::fs::write(&outside, &encoded).unwrap();
        std::fs::remove_file(&changes_path).unwrap();
        std::os::unix::fs::symlink(&outside, &changes_path).unwrap();
        let linked = execute("floorplan.query", json!({"command": "cached-changes"})).await;
        assert_eq!(linked["ok"], false, "{linked}");
        assert_eq!(linked["message"], "Could not read the cached map changes.");
        assert_eq!(std::fs::read_to_string(&outside).unwrap(), encoded);
    }

    let worksheet_dir = map.join(".cache/worksheets");
    let description_dir = map.join("descriptions");
    std::fs::create_dir(&worksheet_dir).unwrap();
    std::fs::create_dir(&description_dir).unwrap();
    let worksheet = worksheet_dir.join("existing.md");
    let description = description_dir.join("orders.json");
    std::fs::write(&worksheet, "existing worksheet").unwrap();
    std::fs::write(&description, r#"{"files":{"kept":{}}}"#).unwrap();

    // Same graph and options as the two network-isolated bundled reports.
    let worksheet_graph = json!({
        "meta": {"blueprint": true, "audience": "developers"},
        "nodes": [{"id": "orders", "label": "Orders"}],
        "links": [],
        "files": [
            {"p": "src/complete.ts", "n": "orders", "name": "Complete", "d": "Already described", "loc": 11},
            {"p": "src/new.ts", "n": "orders", "name": "New", "auto": true, "loc": 8},
            {"p": "src/status.ts", "n": "orders", "name": "Status", "d": "Shows status", "loc": 13},
        ],
        "routes": [
            {"f": "src/status.ts", "m": "GET", "p": "/status", "name": "Status", "d": "Shows status", "review": true},
        ],
    });
    let graph_path = map.join("graph.json");
    std::fs::write(&graph_path, worksheet_graph.to_string()).unwrap();
    let pending = execute(
        "floorplan.query",
        json!({"command": "worksheets", "args": ["--max-files", "1"]}),
    )
    .await;
    assert_eq!(pending["ok"], true, "{pending}");
    assert_eq!(
        serde_json::from_str::<Value>(pending["message"].as_str().unwrap()).unwrap(),
        json!({
            "audience": "developers",
            "totals": {"worksheets": 2, "files": 2, "routes": 1},
            "worksheets": [
                {"nodeId": "orders", "node": "Orders", "part": 1, "parts": 2, "files": 1, "routes": 0},
                {"nodeId": "orders", "node": "Orders", "part": 2, "parts": 2, "files": 1, "routes": 1},
            ],
            "omittedWorksheets": 0,
        })
    );

    let all = execute(
        "floorplan.query",
        json!({"command": "worksheets", "args": ["--all"]}),
    )
    .await;
    assert_eq!(all["ok"], true, "{all}");
    assert_eq!(
        serde_json::from_str::<Value>(all["message"].as_str().unwrap()).unwrap(),
        json!({
            "audience": "developers",
            "totals": {"worksheets": 1, "files": 3, "routes": 1},
            "worksheets": [
                {"nodeId": "orders", "node": "Orders", "part": null, "parts": 1, "files": 3, "routes": 1},
            ],
            "omittedWorksheets": 0,
        })
    );

    let invalid = execute(
        "floorplan.query",
        json!({"command": "worksheets", "args": ["--max-files", "0"]}),
    )
    .await;
    assert_eq!(invalid["ok"], false, "{invalid}");
    assert!(invalid["message"].as_str().unwrap().contains("1 to 100"));

    let mut long_label = worksheet_graph;
    long_label["nodes"][0]["label"] = json!("a".repeat(9000));
    std::fs::write(&graph_path, long_label.to_string()).unwrap();
    let bounded = execute("floorplan.query", json!({"command": "worksheets"})).await;
    assert_eq!(bounded["ok"], true, "{bounded}");
    let bounded: Value = serde_json::from_str(bounded["message"].as_str().unwrap()).unwrap();
    assert_eq!(
        bounded["totals"],
        json!({"worksheets": 1, "files": 2, "routes": 1})
    );
    assert_eq!(bounded["worksheets"], json!([]));
    assert_eq!(bounded["omittedWorksheets"], 1);

    std::fs::remove_file(&graph_path).unwrap();
    #[cfg(unix)]
    {
        let outside = gateway.directory.join("outside-worksheet-graph.json");
        std::fs::write(&outside, long_label.to_string()).unwrap();
        std::os::unix::fs::symlink(&outside, &graph_path).unwrap();
    }
    let missing = execute("floorplan.query", json!({"command": "worksheets"})).await;
    assert_eq!(missing["ok"], false, "{missing}");
    assert!(
        missing["message"]
            .as_str()
            .unwrap()
            .contains("no built map")
    );
    assert_eq!(
        std::fs::read_to_string(&worksheet).unwrap(),
        "existing worksheet"
    );
    assert_eq!(
        std::fs::read_to_string(&description).unwrap(),
        r#"{"files":{"kept":{}}}"#
    );
    assert_eq!(std::fs::read_dir(&worksheet_dir).unwrap().count(), 1);
    assert_eq!(std::fs::read_dir(&description_dir).unwrap().count(), 1);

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
            .env("JAIT_NODE_BIN", blueprint_fixture_node());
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

    let layout_source =
        std::fs::read_to_string(skill_dir.join("assets/vendor/elk.bundled.js")).unwrap();
    let layout_script = script_code(&layout_source);
    let inline_layout = format!("<script>{layout_script}</script>");
    let layout_hash = {
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        use sha2::{Digest, Sha256};

        let browser_text = layout_script.replace("\r\n", "\n").replace('\r', "\n");
        format!("'sha256-{}'", STANDARD.encode(Sha256::digest(browser_text)))
    };
    for (label, html) in [("generated", &built_page), ("served", &page)] {
        assert_eq!(
            html.matches(&inline_layout).count(),
            1,
            "{label} page must inline the complete bundled layout script once"
        );
        let csp = html
            .split_once("data-floorplan-policy=\"local\" content=\"")
            .and_then(|(_, tail)| tail.split_once('\x22'))
            .map(|(value, _)| value)
            .expect("local viewer content security policy");
        let directives: Vec<_> = csp.split("; ").collect();
        assert!(directives.contains(&"default-src 'none'"), "{label}: {csp}");
        assert!(directives.contains(&"connect-src 'self'"), "{label}: {csp}");
        let allowed_scripts = directives
            .iter()
            .find_map(|directive| directive.strip_prefix("script-src "))
            .expect("viewer script policy");
        assert!(
            allowed_scripts
                .split_ascii_whitespace()
                .any(|token| token == layout_hash),
            "{label} script policy must contain the layout hash"
        );
        assert!(
            allowed_scripts
                .split_ascii_whitespace()
                .all(|token| token.starts_with("'sha256-") && token.ends_with('\'')),
            "{label} script policy must permit scripts by hash alone"
        );
    }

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

fn blueprint_fixture_skill() -> PathBuf {
    std::env::var_os("JAIT_TEST_FLOORPLAN_SKILL_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../gateway/skills/floorplan")
        })
        .canonicalize()
        .expect("the offline fixture needs the bundled Floorplan scripts")
}

fn blueprint_fixture_node() -> PathBuf {
    std::env::var_os("JAIT_TEST_NODE_BIN")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::split_paths(&std::env::var_os("PATH")?)
                .map(|dir| dir.join("node"))
                .find(|path| path.is_file())
        })
        .expect("the offline fixture needs Node")
}

const UPDATED_BLUEPRINT_PLAN: &str = r#"{
    "source": "Updated plan",
    "files": [{"path":"api/planned.ts"}, {"path":"api/planned-detail.ts"}],
    "endpoints": [
        {"method":"GET","path":"/orders","file":"api/planned.ts"},
        {"method":"GET","path":"/orders/detail","file":"api/planned-detail.ts"}
    ]
}"#;

fn seed_blueprint(project: &Path) -> PathBuf {
    let map = project.join("floorplan");
    std::fs::create_dir_all(map.join(".cache")).unwrap();
    for (name, contents) in [
        (
            "architecture.json",
            r#"{"project":{"name":"Orders","summary":"An offline orders fixture."},"nodes":[{"id":"orders","label":"Orders","kind":"service","summary":"Orders service.","paths":["src/**","api/**"]}]}"#,
        ),
        (
            "graph.json",
            r#"{"meta":{"blueprint":{"source":"Original plan"}}}"#,
        ),
        (
            ".cache/scan.json",
            r#"{"blueprint":{"source":"Original plan"}}"#,
        ),
        ("index.html", "<html>Original plan</html>"),
    ] {
        std::fs::write(map.join(name), contents).unwrap();
    }
    map
}

#[tokio::test]
async fn floorplan_blueprint_refresh_validates_plan_before_replacing_artifacts() {
    let gateway = Gateway::start_configured(|_, command| {
        command
            .env("JAIT_FLOORPLAN_SKILL_DIR", blueprint_fixture_skill())
            .env("JAIT_NODE_BIN", blueprint_fixture_node());
    });
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let token = login(&client, &gateway).await;
    let project = gateway.directory.join("blueprint");
    let map = seed_blueprint(&project);
    let plan = map.join("plan.json");
    let artifacts = [".cache/scan.json", "graph.json", "index.html"];
    let read_artifacts = || artifacts.map(|path| std::fs::read(map.join(path)).unwrap());
    let original = read_artifacts();
    let refresh = || async {
        client
            .post(format!("{}/api/floorplan/refresh", gateway.base))
            .bearer_auth(&token)
            .json(&json!({"projectRoot": project}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()
    };

    let missing = refresh().await;
    assert_eq!(missing["ok"], false, "{missing}");
    assert_eq!(read_artifacts(), original);

    let outside = gateway.directory.join("separate-plan.json");
    std::fs::write(&outside, UPDATED_BLUEPRINT_PLAN).unwrap();
    std::os::unix::fs::symlink(&outside, &plan).unwrap();
    let inaccessible = refresh().await;
    assert_eq!(inaccessible["ok"], false, "{inaccessible}");
    assert_eq!(read_artifacts(), original);
    std::fs::remove_file(&plan).unwrap();

    for invalid in [
        "{",
        r#"{"files":[]}"#,
        r#"{"files":[{"path":"api/planned.ts","data":["unknown"]}]}"#,
    ] {
        std::fs::write(&plan, invalid).unwrap();
        let result = refresh().await;
        assert_eq!(result["ok"], false, "{invalid}: {result}");
        assert_eq!(result["status"]["hasMap"], true, "{invalid}: {result}");
        assert_eq!(read_artifacts(), original, "{invalid}");
    }

    std::fs::File::create(&plan)
        .unwrap()
        .set_len(16 * 1024 * 1024 + 1)
        .unwrap();
    let oversized = refresh().await;
    assert_eq!(oversized["ok"], false, "{oversized}");
    assert!(
        oversized["output"]
            .as_str()
            .unwrap()
            .contains("input limit")
    );
    assert_eq!(read_artifacts(), original);

    std::fs::write(&plan, format!("\u{feff}{UPDATED_BLUEPRINT_PLAN}")).unwrap();
    let result = refresh().await;
    assert_eq!(result["ok"], true, "{result}");
    assert_eq!(result["status"]["hasMap"], true, "{result}");
    assert_eq!(result["status"]["counts"]["files"], 2, "{result}");
    let [scan, graph, page] = read_artifacts();
    let scan: Value = serde_json::from_slice(&scan).unwrap();
    let graph: Value = serde_json::from_slice(&graph).unwrap();
    assert_eq!(scan["blueprint"]["source"], "Updated plan");
    assert_eq!(graph["meta"]["blueprint"]["source"], "Updated plan");
    assert!(String::from_utf8(page).unwrap().contains("Updated plan"));
    assert_eq!(
        std::fs::read_to_string(outside).unwrap(),
        UPDATED_BLUEPRINT_PLAN
    );
}

#[tokio::test]
async fn floorplan_blueprint_refresh_holds_script_lock_through_build() {
    let gateway = Gateway::start_configured(|directory, command| {
        let skill = directory.join("skill");
        let scripts = skill.join("scripts");
        std::fs::create_dir_all(&scripts).unwrap();
        std::os::unix::fs::symlink(
            blueprint_fixture_skill().join("scripts/lib"),
            scripts.join("lib"),
        )
        .unwrap();
        std::fs::write(
            scripts.join("build.mjs"),
            r#"import fs from 'node:fs/promises';
const cache = 'floorplan/.cache/scan.json';
const before = await fs.readFile(cache, 'utf8');
if (JSON.parse(before).blueprint.source !== 'Updated plan') throw Error('missing edited blueprint');
await fs.writeFile('build-started', '');
for (let count = 0; count < 150; count++) {
  if (await fs.stat('release-build').catch(() => null)) break;
  await new Promise(resolve => setTimeout(resolve, 50));
}
if (!(await fs.stat('release-build').catch(() => null))) throw Error('build was not released');
if (before !== await fs.readFile(cache, 'utf8')) throw Error('blueprint cache was replaced');
await fs.appendFile('invocations', 'build\n');
"#,
        )
        .unwrap();
        std::fs::write(
            scripts.join("scan.mjs"),
            r#"import fs from 'node:fs/promises';
await fs.writeFile('floorplan/.cache/scan.json', '{"files":[]}');
await fs.appendFile('invocations', 'scan\n');
"#,
        )
        .unwrap();
        command
            .env("JAIT_FLOORPLAN_SKILL_DIR", skill)
            .env("JAIT_NODE_BIN", blueprint_fixture_node());
    });
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap();
    let token = login(&client, &gateway).await;
    let project = gateway.directory.join("blueprint");
    let map = seed_blueprint(&project);
    std::fs::write(map.join("plan.json"), UPDATED_BLUEPRINT_PLAN).unwrap();
    let request = |phase| {
        client
            .post(format!("{}/api/floorplan/{phase}", gateway.base))
            .bearer_auth(&token)
            .json(&json!({"projectRoot": project}))
    };
    let refresh = tokio::spawn(request("refresh").send());
    tokio::time::timeout(Duration::from_secs(4), async {
        while !project.join("build-started").is_file() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the build did not reach its checkpoint");

    let mut scan = tokio::spawn(request("scan").send());
    let early_scan = tokio::time::timeout(Duration::from_secs(1), &mut scan).await;
    std::fs::write(project.join("release-build"), "").unwrap();
    assert!(early_scan.is_err(), "scan finished before blueprint build");
    for response in [refresh, scan] {
        let result: Value = response
            .await
            .unwrap()
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(result["ok"], true, "{result}");
    }
    assert_eq!(
        std::fs::read_to_string(project.join("invocations")).unwrap(),
        "build\nscan\n"
    );
}

const LEGACY_FLOORPLAN_NOTE: &str = "# Keep this note\r\n\r\n<!-- floorplan:start -->\r\nOld map pointer\r\n<!-- floorplan:end -->\r\n";
const FLOORPLAN_NOTE_PATHS: [&str; 3] = ["CLAUDE.local.md", "CLAUDE.md", ".claude/CLAUDE.md"];

fn seed_floorplan_notes(project: &Path, local_note: &str) {
    std::fs::create_dir_all(project.join(".claude")).unwrap();
    for (name, note) in FLOORPLAN_NOTE_PATHS.into_iter().zip([
        local_note,
        LEGACY_FLOORPLAN_NOTE,
        LEGACY_FLOORPLAN_NOTE,
    ]) {
        std::fs::write(project.join(name), note).unwrap();
    }
}

async fn floorplan_note_request(
    client: &reqwest::Client,
    gateway: &Gateway,
    token: &str,
    project: &Path,
    operation: &str,
    claude_md: bool,
) -> String {
    let result: Value = client
        .post(format!("{}/api/floorplan/{operation}", gateway.base))
        .bearer_auth(token)
        .json(&json!({"projectRoot":project, "claudeMd":claude_md}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(result["ok"], true, "{operation}: {result}");
    result["output"].as_str().unwrap().to_owned()
}

fn seed_floorplan_note_project(root: &Path) -> PathBuf {
    let project = root.join("note-project");
    let map = seed_blueprint(&project);
    // Start with a source-backed project and let scan create the cache.
    std::fs::remove_file(map.join("graph.json")).unwrap();
    std::fs::remove_file(map.join(".cache/scan.json")).unwrap();
    std::fs::create_dir(project.join("src")).unwrap();
    std::fs::write(project.join("src/main.ts"), "export const order = 1;\n").unwrap();
    project
}

fn assert_floorplan_map_generated(project: &Path) {
    let map = project.join("floorplan");
    let graph: Value =
        serde_json::from_slice(&std::fs::read(map.join("graph.json")).unwrap()).unwrap();
    assert!(graph["files"].is_array());
    assert!(
        std::fs::read_to_string(map.join("index.html"))
            .unwrap()
            .contains("window.FLOORPLAN")
    );
}

#[tokio::test]
async fn floorplan_build_and_refresh_respect_claude_note_opt_out() {
    let gateway = Gateway::start_configured(|_, command| {
        command
            .env("JAIT_FLOORPLAN_SKILL_DIR", blueprint_fixture_skill())
            .env("JAIT_NODE_BIN", blueprint_fixture_node())
            .env("FLOORPLAN_AGENT", "claude");
    });
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let token = login(&client, &gateway).await;
    let project = seed_floorplan_note_project(&gateway.directory);
    let read_notes = || FLOORPLAN_NOTE_PATHS.map(|path| std::fs::read(project.join(path)).unwrap());

    seed_floorplan_notes(&project, "# Local notes\r\n<!-- floorplan:off -->\r\n");
    let opted_out = read_notes();
    floorplan_note_request(&client, &gateway, &token, &project, "scan", false).await;
    for (operation, claude_md) in [("build", true), ("refresh", false)] {
        let report =
            floorplan_note_request(&client, &gateway, &token, &project, operation, claude_md).await;
        assert!(
            report.contains("CLAUDE.LOCAL.MD  skipped (opted out)"),
            "{report}"
        );
        assert_eq!(read_notes(), opted_out);
        assert_floorplan_map_generated(&project);
    }

    // A linked local note is unsafe even when its target has no opt-out.
    let local_note = project.join(FLOORPLAN_NOTE_PATHS[0]);
    std::fs::remove_file(&local_note).unwrap();
    let target = gateway.directory.join("outside-note.md");
    std::fs::write(&target, "# Outside project\n").unwrap();
    std::os::unix::fs::symlink(&target, &local_note).unwrap();
    let report = floorplan_note_request(&client, &gateway, &token, &project, "build", true).await;
    assert!(!report.contains("CLAUDE.LOCAL.MD  "), "{report}");
    assert_eq!(std::fs::read_link(&local_note).unwrap(), target);
    assert_eq!(
        std::fs::read_to_string(&target).unwrap(),
        "# Outside project\n"
    );
    assert_eq!(read_notes()[1..], opted_out[1..]);

    std::fs::remove_file(&local_note).unwrap();
    seed_floorplan_notes(&project, "# Opted in\n");
    let report = floorplan_note_request(&client, &gateway, &token, &project, "build", true).await;
    assert!(report.contains("updated CLAUDE.local.md"), "{report}");
    assert!(read_notes()[0].starts_with(b"# Opted in\n"));
    for name in &FLOORPLAN_NOTE_PATHS[1..] {
        assert_eq!(
            std::fs::read_to_string(project.join(name)).unwrap(),
            "# Keep this note\r\n"
        );
    }
    assert_floorplan_map_generated(&project);
}

#[tokio::test]
async fn floorplan_note_opt_out_preserves_other_builder_mode_reports() {
    for (agent, unattended, expected_report) in [
        ("codex", false, "AGENT  Codex:"),
        (
            "none",
            true,
            "unattended mode writes only inside the map folder",
        ),
        ("claude", false, "BLUEPRINT  planned, not built yet"),
    ] {
        let gateway = Gateway::start_configured(|_, command| {
            command
                .env("JAIT_FLOORPLAN_SKILL_DIR", blueprint_fixture_skill())
                .env("JAIT_NODE_BIN", blueprint_fixture_node())
                .env("FLOORPLAN_AGENT", agent)
                .env("FLOORPLAN_UNATTENDED", if unattended { "1" } else { "0" });
        });
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .unwrap();
        let token = login(&client, &gateway).await;
        let project = seed_floorplan_note_project(&gateway.directory);
        seed_floorplan_notes(&project, "<!-- floorplan:off -->\n");
        let read_notes =
            || FLOORPLAN_NOTE_PATHS.map(|path| std::fs::read(project.join(path)).unwrap());
        let before = read_notes();
        if agent == "claude" {
            let map = seed_blueprint(&project);
            std::fs::write(map.join("plan.json"), UPDATED_BLUEPRINT_PLAN).unwrap();
        }
        let report =
            floorplan_note_request(&client, &gateway, &token, &project, "refresh", true).await;
        assert!(report.contains(expected_report), "{report}");
        assert!(!report.contains("skipped (opted out)"), "{report}");
        assert_eq!(read_notes(), before);
        assert_floorplan_map_generated(&project);

        if !unattended {
            assert!(!report.contains("CLAUDE.LOCAL.MD  "), "{report}");
        }
    }
}

#[tokio::test]
async fn floorplan_build_and_refresh_honor_configured_agent_modes() {
    enum Scenario {
        Build,
        Refresh,
        OptOut,
        Unattended,
        Blueprint,
        DefaultClaude,
        AmbientCodex,
    }

    use Scenario::*;
    let cases = [
        (Some(" \tCoDeX "), Build, "codex", "AGENT  Codex:"),
        (Some(" NoNe\t"), Refresh, "none", "AGENT  none:"),
        (
            Some(" ClAuDe "),
            OptOut,
            "claude",
            "CLAUDE.LOCAL.MD  skipped (opted out)",
        ),
        (
            Some(" CoDeX "),
            Unattended,
            "codex",
            "unattended mode writes only inside the map folder",
        ),
        (
            Some(" ClAuDe "),
            Blueprint,
            "claude",
            "BLUEPRINT  planned, not built yet",
        ),
        (
            Some("unrecognized"),
            DefaultClaude,
            "claude",
            "updated CLAUDE.local.md",
        ),
        (Some(" \t"), AmbientCodex, "codex", "AGENT  Codex:"),
        (None, AmbientCodex, "codex", "AGENT  Codex:"),
    ];
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();

    for (configured, scenario, expected_agent, expected_report) in cases {
        let gateway = Gateway::start_configured(|_, command| {
            command
                .env("JAIT_FLOORPLAN_SKILL_DIR", blueprint_fixture_skill())
                .env("JAIT_NODE_BIN", blueprint_fixture_node());
            if let Some(agent) = configured {
                command.env("FLOORPLAN_AGENT", agent);
            }
            if matches!(scenario, Unattended) {
                command.env("FLOORPLAN_UNATTENDED", "1");
            }
            if matches!(scenario, OptOut | Blueprint | AmbientCodex) {
                command.env("CODEX_THREAD_ID", "offline-floorplan-agent-fixture");
            }
        });
        let token = login(&client, &gateway).await;
        let project = seed_floorplan_note_project(&gateway.directory);
        let map = project.join("floorplan");
        if matches!(scenario, Blueprint) {
            let map = seed_blueprint(&project);
            std::fs::write(map.join("plan.json"), UPDATED_BLUEPRINT_PLAN).unwrap();
        }
        let local_note = if matches!(scenario, OptOut) {
            "# Keep this local note\r\n<!-- floorplan:off -->\r\n"
        } else {
            "# Keep this local note\r\n"
        };
        seed_floorplan_notes(&project, local_note);
        let read_notes =
            || FLOORPLAN_NOTE_PATHS.map(|path| std::fs::read(project.join(path)).unwrap());
        let before = read_notes();
        let operation = if matches!(scenario, Build) {
            floorplan_note_request(&client, &gateway, &token, &project, "scan", false).await;
            "build"
        } else {
            "refresh"
        };
        let report =
            floorplan_note_request(&client, &gateway, &token, &project, operation, true).await;
        assert!(report.contains(expected_report), "{configured:?}: {report}");
        assert_floorplan_map_generated(&project);
        let graph: Value =
            serde_json::from_slice(&std::fs::read(map.join("graph.json")).unwrap()).unwrap();
        assert_eq!(graph["meta"]["agent"], expected_agent, "{configured:?}");
        let after = read_notes();
        if matches!(scenario, DefaultClaude) {
            assert!(after[0].starts_with(local_note.as_bytes()));
            for (previous, current) in before.iter().zip(&after) {
                assert_ne!(previous, current);
            }
        } else {
            assert_eq!(after, before, "{configured:?}");
        }
    }
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn floorplan_build_and_refresh_preserve_dotted_file_labels() {
    let gateway = Gateway::start_configured(|_, command| {
        command
            .env("JAIT_FLOORPLAN_SKILL_DIR", blueprint_fixture_skill())
            .env("JAIT_NODE_BIN", blueprint_fixture_node())
            .env("FLOORPLAN_AGENT", "none")
            .env("FLOORPLAN_UNATTENDED", "1");
    });
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let token = login(&client, &gateway).await;
    let project = gateway.directory.join("invoice-project");
    let map = project.join("floorplan");
    std::fs::create_dir_all(project.join("src")).unwrap();
    std::fs::create_dir_all(map.join("descriptions")).unwrap();
    for (path, contents) in [
        (
            "src/invoice.create.ts",
            "import { cancelInvoice } from './invoice.cancel.ts';\nexport const invoice = cancelInvoice();\n",
        ),
        (
            "src/invoice.cancel.ts",
            "export const cancelInvoice = () => 1;\n",
        ),
        ("src/invoice.preview.ts", "export const preview = 1;\n"),
        ("src/customers.ts", "export const customers = [];\n"),
    ] {
        std::fs::write(project.join(path), contents).unwrap();
    }
    let architecture_path = map.join("architecture.json");
    let descriptions_path = map.join("descriptions/billing.json");
    let architecture = serde_json::to_vec_pretty(&json!({
        "project": {"name": "Invoices", "summary": "Track customer invoices."},
        "nodes": [{
            "id": "billing", "label": "Billing", "kind": "service",
            "summary": "Bill customers.", "paths": ["src/**"],
        }],
    }))
    .unwrap();
    let descriptions = serde_json::to_vec_pretty(&json!({
        "files": {"src/invoice.preview.ts": {
            "name": "Preview invoice", "description": "Review an invoice before sending.",
        }},
    }))
    .unwrap();
    std::fs::write(&architecture_path, &architecture).unwrap();
    std::fs::write(&descriptions_path, &descriptions).unwrap();

    let scan_path = map.join(".cache/scan.json");
    let missing: Value = client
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
    assert_eq!(missing["ok"], false, "{missing}");
    let missing_scan = format!("No scan at {}.", scan_path.display());
    assert!(
        missing["output"]
            .as_str()
            .unwrap()
            .contains(missing_scan.as_str()),
        "{missing}"
    );
    assert!(!scan_path.exists());
    assert!(!map.join("graph.json").exists());

    floorplan_note_request(&client, &gateway, &token, &project, "scan", false).await;
    let original_scan = std::fs::read(&scan_path).unwrap();
    let query = encode(&project);
    for operation in ["build", "refresh"] {
        let mut expected = vec![
            ("src/customers.ts", "Customers"),
            ("src/invoice.cancel.ts", "Invoice cancel"),
            ("src/invoice.create.ts", "Invoice create"),
            ("src/invoice.preview.ts", "Preview invoice"),
        ];
        if operation == "refresh" {
            std::fs::write(
                project.join("src/invoice.send.ts"),
                "export const send = () => true;\n",
            )
            .unwrap();
            expected.push(("src/invoice.send.ts", "Invoice send"));
        }
        floorplan_note_request(&client, &gateway, &token, &project, operation, false).await;

        let current_scan = std::fs::read(&scan_path).unwrap();
        if operation == "build" {
            assert_eq!(current_scan, original_scan);
        }
        let scan: Value = serde_json::from_slice(&current_scan).unwrap();
        let scanned_files = scan["files"].as_array().unwrap();
        let graph: Value =
            serde_json::from_slice(&std::fs::read(map.join("graph.json")).unwrap()).unwrap();
        let files = graph["files"].as_array().unwrap();
        assert_eq!(files.len(), expected.len(), "{operation}");
        for (path, label) in expected {
            let scanned = scanned_files
                .iter()
                .find(|file| file["path"] == path)
                .unwrap_or_else(|| panic!("{operation}: scan is missing {path}"));
            assert!(scanned.get("name").is_none(), "{operation}: {scanned}");
            let file = files
                .iter()
                .find(|file| file["p"] == path)
                .unwrap_or_else(|| panic!("{operation}: graph is missing {path}"));
            assert_eq!(file["name"], label, "{operation}: {file}");
            assert_eq!(file["n"], "billing", "{operation}: {file}");
        }
        assert!(
            graph["links"].as_array().unwrap().iter().any(|link| {
                link["a"] == "f:src/invoice.create.ts"
                    && link["b"] == "f:src/invoice.cancel.ts"
                    && link["k"] == "import"
                    && link["names"] == json!(["cancelInvoice"])
            }),
            "{operation}: {}",
            graph["links"]
        );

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
        let (_, payload) = page.split_once("<script>window.FLOORPLAN = ").unwrap();
        let (payload, _) = payload.split_once(";</script>").unwrap();
        let rendered: Value = serde_json::from_str(payload).unwrap();
        assert_eq!(rendered["files"], graph["files"], "{operation}");
        assert_eq!(rendered["links"], graph["links"], "{operation}");
        assert_eq!(std::fs::read(&architecture_path).unwrap(), architecture);
        assert_eq!(std::fs::read(&descriptions_path).unwrap(), descriptions);
    }
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn floorplan_build_and_refresh_preserve_nested_index_screens() {
    let gateway = Gateway::start_configured(|_, command| {
        command
            .env("JAIT_FLOORPLAN_SKILL_DIR", blueprint_fixture_skill())
            .env("JAIT_NODE_BIN", blueprint_fixture_node())
            .env("FLOORPLAN_AGENT", "none")
            .env("FLOORPLAN_UNATTENDED", "1");
    });
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let token = login(&client, &gateway).await;
    let project = gateway.directory.join("next-pages-project");
    let map = project.join("floorplan");
    let write_page = |path| {
        let file = project.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(
            file,
            "import Head from 'next/head';\nexport default function Page() { return Head ? null : null; }\n",
        )
        .unwrap();
    };
    let mut cases = vec![
        ("pages/index.tsx", "/", "/", "next-pages"),
        ("pages/index/index.tsx", "/", "/index", "next-pages"),
        ("pages/settings.tsx", "/settings", "/settings", "next-pages"),
        (
            "pages/index/settings.tsx",
            "/settings",
            "/index/settings",
            "next-pages",
        ),
        (
            "pages/account/index.tsx",
            "/account",
            "/account",
            "next-pages",
        ),
        ("pages/index/alone.tsx", "/alone", "/alone", "next-pages"),
        ("app/portal/page.tsx", "/portal", "/portal", "next-app"),
    ];
    for (path, _, _, _) in &cases {
        write_page(*path);
    }
    std::fs::write(
        project.join("package.json"),
        r#"{"dependencies":{"next":"15.0.0"}}"#,
    )
    .unwrap();
    let api_path = "pages/api/index/index.ts";
    std::fs::create_dir_all(project.join("pages/api/index")).unwrap();
    std::fs::write(
        project.join(api_path),
        "export default function status(_req, res) { res.json({ ok: true }); }\n",
    )
    .unwrap();
    std::fs::create_dir_all(map.join("descriptions")).unwrap();
    let architecture = br#"{"project":{"name":"Site","summary":"Account pages."},"nodes":[{"id":"site","label":"Site","kind":"ui","summary":"Pages for the app.","paths":["pages/**","app/**"]}]}"#;
    let descriptions = br#"{"files":{"pages/account/index.tsx":{"name":"Account overview","description":"Manage your account."}}}"#;
    let architecture_path = map.join("architecture.json");
    let descriptions_path = map.join("descriptions/site.json");
    std::fs::write(&architecture_path, architecture).unwrap();
    std::fs::write(&descriptions_path, descriptions).unwrap();

    floorplan_note_request(&client, &gateway, &token, &project, "scan", false).await;
    let scan_path = map.join(".cache/scan.json");
    let original_scan = std::fs::read(&scan_path).unwrap();
    let query = encode(&project);
    for operation in ["build", "refresh"] {
        if operation == "refresh" {
            write_page("pages/index/account.tsx");
            cases.push((
                "pages/index/account.tsx",
                "/account",
                "/index/account",
                "next-pages",
            ));
        }
        floorplan_note_request(&client, &gateway, &token, &project, operation, false).await;
        let canonical_scan = std::fs::read(&scan_path).unwrap();
        if operation == "build" {
            assert_eq!(canonical_scan, original_scan);
        }
        let scan: Value = serde_json::from_slice(&canonical_scan).unwrap();
        let scanned_files = scan["files"].as_array().unwrap();
        let graph: Value =
            serde_json::from_slice(&std::fs::read(map.join("graph.json")).unwrap()).unwrap();
        let screens = graph["screens"].as_array().unwrap();
        assert_eq!(screens.len(), cases.len(), "{operation}: {screens:?}");
        for &(path, original_url, url, framework) in &cases {
            let scanned = scanned_files
                .iter()
                .find(|file| file["path"] == path)
                .unwrap_or_else(|| panic!("{operation}: scan is missing {path}"));
            assert_eq!(
                scanned["screens"],
                json!([{"fw": framework, "url": original_url}])
            );
            let screen = screens
                .iter()
                .find(|screen| screen["file"] == path)
                .unwrap_or_else(|| panic!("{operation}: graph is missing {path}"));
            assert_eq!(screen["url"], url, "{operation}: {path}");
            assert_eq!(
                screen["id"],
                format!("screen:site:{url}"),
                "{operation}: {path}"
            );
            assert_eq!(screen["app"], "site", "{operation}: {path}");
            assert_eq!(screen["fw"], framework, "{operation}: {path}");
            if path == "pages/account/index.tsx" {
                assert_eq!(screen["name"], "Account overview");
            }
        }
        let routes = graph["routes"].as_array().unwrap();
        assert_eq!(routes.len(), 1, "{operation}: {routes:?}");
        assert_eq!(routes[0]["p"], "/api/index");
        assert_eq!(routes[0]["m"], "ANY");
        assert_eq!(routes[0]["f"], api_path);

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
        let (_, payload) = page.split_once("<script>window.FLOORPLAN = ").unwrap();
        let (payload, _) = payload.split_once(";</script>").unwrap();
        let rendered: Value = serde_json::from_str(payload).unwrap();
        assert_eq!(rendered["screens"], graph["screens"], "{operation}");
        assert_eq!(rendered["routes"], graph["routes"], "{operation}");
        assert_eq!(std::fs::read(&architecture_path).unwrap(), architecture);
        assert_eq!(std::fs::read(&descriptions_path).unwrap(), descriptions);
    }
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn floorplan_build_and_refresh_scope_confirmed_supabase_routes() {
    let gateway = Gateway::start_configured(|_, command| {
        command
            .env("JAIT_FLOORPLAN_SKILL_DIR", blueprint_fixture_skill())
            .env("JAIT_NODE_BIN", blueprint_fixture_node())
            .env("FLOORPLAN_AGENT", "none")
            .env("FLOORPLAN_UNATTENDED", "1");
    });
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let token = login(&client, &gateway).await;
    let project = gateway.directory.join("supabase-mount-project");
    let map = project.join("floorplan");
    let router = "supabase/functions/notify/index.ts";
    let imported = "supabase/functions/notify/preview.ts";
    let direct = "supabase/functions/heartbeat/index.ts";
    let sibling = "supabase/functions/notify-preview/index.ts";
    let unconfirmed = "supabase/functions/silent/index.ts";
    let unconfirmed_peer = "supabase/functions/silent/peer.ts";
    let service = "services/health.ts";
    let caller = "site/actions.ts";
    let sources = [
        (
            router,
            r#"import { Hono } from 'hono';
import './preview';
const app = new Hono();
app.get('/notify', (c) => c.text('notify'));
app.get('/notify/detail', (c) => c.text('detail'));
app.get('/detached', (c) => c.text('detached'));
app.get('/notify-preview', (c) => c.text('another mount'));
app.get('/functions/v1/notify-preview', (c) => c.text('another mounted prefix'));
Deno.serve(app.fetch);
"#,
        ),
        (
            imported,
            r#"import { Hono } from 'hono';
const app = new Hono();
app.get('/imported-control', (c) => c.text('imported'));
"#,
        ),
        (direct, "Deno.serve(() => new Response('heartbeat'));"),
        (sibling, "Deno.serve(() => new Response('preview'));"),
        (
            unconfirmed,
            r#"import { Hono } from 'hono';
import './peer';
const app = new Hono();
app.get('/unconfirmed', (c) => c.text('unconfirmed'));
Deno.serve(app.fetch);
"#,
        ),
        (
            unconfirmed_peer,
            r#"import { Hono } from 'hono';
const app = new Hono();
app.get('/silent/peer', (c) => c.text('peer'));
"#,
        ),
        (
            service,
            r#"import express from 'express';
const app = express();
app.get('/healthz', (_req, res) => res.send('ready'));
app.listen(3000);
"#,
        ),
        (
            caller,
            r#"export async function paths() {
    await fetch('/functions/v1/notify');
    await fetch('/detached');
    await fetch('/notify-preview');
    await fetch('/healthz');
    await fetch('/imported-control');
}
"#,
        ),
        (
            "package.json",
            r#"{"dependencies":{"hono":"4.0.0","express":"5.0.0"}}"#,
        ),
    ];
    let write = |path, text: &str| {
        let file = project.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    };
    for (path, text) in sources {
        write(path, text);
    }
    let architecture = r#"{"project":{"name":"Edge functions","summary":"Function map."},"nodes":[{"id":"edge","label":"Edge","kind":"service","summary":"Function endpoints.","paths":["supabase/functions/**"]},{"id":"service","label":"Service","kind":"service","summary":"Local endpoints.","paths":["services/**"]},{"id":"site","label":"Site","kind":"ui","summary":"Call sites.","paths":["site/**"]}]}"#;
    write("floorplan/architecture.json", architecture);
    floorplan_note_request(&client, &gateway, &token, &project, "scan", false).await;
    let scan_path = map.join(".cache/scan.json");
    let original_scan = std::fs::read(&scan_path).unwrap();

    let mut kept = vec![
        (router, "GET", "/functions/v1/notify"),
        (router, "GET", "/functions/v1/notify/detail"),
        (imported, "GET", "/imported-control"),
        (direct, "ANY", "/functions/v1/heartbeat"),
        (sibling, "ANY", "/functions/v1/notify-preview"),
        (unconfirmed, "GET", "/unconfirmed"),
        (unconfirmed_peer, "GET", "/functions/v1/silent/peer"),
        (service, "GET", "/healthz"),
    ];
    let omitted = [
        (router, "GET", "/detached"),
        (router, "GET", "/notify-preview"),
        (router, "GET", "/functions/v1/notify-preview"),
    ];
    let mut calls = vec![
        (router, "GET", "/functions/v1/notify", 2),
        (service, "GET", "/healthz", 5),
        (imported, "GET", "/imported-control", 6),
    ];
    let fresh = "app.get('/notify/fresh', (c) => c.text('fresh'));\n";
    let refreshed_router = format!("{}{}", sources[0].1, fresh);
    let refreshed_caller = sources[7].1.replace(
        "    await fetch('/imported-control');",
        "    await fetch('/imported-control');\n    await fetch('/functions/v1/notify/fresh');",
    );

    for operation in ["build", "refresh"] {
        if operation == "refresh" {
            write(router, &refreshed_router);
            write(caller, &refreshed_caller);
            kept.push((router, "GET", "/functions/v1/notify/fresh"));
            calls.push((router, "GET", "/functions/v1/notify/fresh", 7));
        }
        floorplan_note_request(&client, &gateway, &token, &project, operation, false).await;
        let canonical_scan = std::fs::read(&scan_path).unwrap();
        if operation == "build" {
            assert_eq!(canonical_scan, original_scan);
        }
        let scan: Value = serde_json::from_slice(&canonical_scan).unwrap();
        let scanned_routes = scan["routes"].as_array().unwrap();
        assert_eq!(scanned_routes.len(), kept.len() + omitted.len());
        for &(file, method, path) in kept.iter().chain(&omitted) {
            assert!(
                scanned_routes.iter().any(|route| {
                    route["file"] == file && route["method"] == method && route["path"] == path
                }),
                "{operation}: canonical scan lost {file} {method} {path}"
            );
        }
        let scanned_calls = scan["http"].as_array().unwrap();
        for (path, line) in [("/detached", 3), ("/notify-preview", 4)] {
            assert!(scanned_calls.iter().any(|call| {
                call["from"] == caller
                    && call["to"] == router
                    && call["path"] == path
                    && call["line"] == line
            }));
        }

        let graph: Value =
            serde_json::from_slice(&std::fs::read(map.join("graph.json")).unwrap()).unwrap();
        let routes = graph["routes"].as_array().unwrap();
        assert_eq!(routes.len(), kept.len(), "{operation}: {routes:?}");
        for &(file, method, path) in &kept {
            assert!(
                routes.iter().any(|route| {
                    route["f"] == file && route["m"] == method && route["p"] == path
                }),
                "{operation}: graph lost {file} {method} {path}"
            );
        }
        let caller_id = format!("f:{caller}");
        let links = graph["links"].as_array().unwrap();
        let mut actual_calls = Vec::new();
        for link in links
            .iter()
            .filter(|link| link["a"] == caller_id && link["k"] == "http")
        {
            assert_eq!(link["inferred"], true);
            let graph_calls = link["calls"].as_array().unwrap();
            assert_eq!(link["w"], graph_calls.len());
            assert_eq!(link["labels"].as_array().unwrap().len(), graph_calls.len());
            for call in graph_calls {
                let route = &routes[call[0].as_u64().unwrap() as usize];
                assert_eq!(link["b"], format!("f:{}", route["f"].as_str().unwrap()));
                actual_calls.push((
                    route["f"].as_str().unwrap(),
                    route["m"].as_str().unwrap(),
                    route["p"].as_str().unwrap(),
                    call[1].as_u64().unwrap(),
                ));
            }
        }
        actual_calls.sort_unstable();
        calls.sort_unstable();
        assert_eq!(actual_calls, calls, "{operation}: inferred route links");
        assert_eq!(
            std::fs::read_to_string(map.join("architecture.json")).unwrap(),
            architecture
        );
        for (path, original) in sources {
            let current = match (operation, path) {
                ("refresh", path) if path == router => &refreshed_router,
                ("refresh", path) if path == caller => &refreshed_caller,
                _ => original,
            };
            assert_eq!(
                std::fs::read_to_string(project.join(path)).unwrap(),
                current,
                "{operation}: source changed at {path}"
            );
        }
    }
}

#[tokio::test]
async fn floorplan_build_and_refresh_scope_inline_bun_route_tables() {
    let gateway = Gateway::start_configured(|_, command| {
        command
            .env("JAIT_FLOORPLAN_SKILL_DIR", blueprint_fixture_skill())
            .env("JAIT_NODE_BIN", blueprint_fixture_node())
            .env("FLOORPLAN_AGENT", "none")
            .env("FLOORPLAN_UNATTENDED", "1");
    });
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let token = login(&client, &gateway).await;
    let project = gateway.directory.join("bun-route-table-project");
    let map = project.join("floorplan");
    let scan_path = map.join(".cache/scan.json");
    let server = "src/server.ts";
    let dynamic = "src/dynamic.ts";
    let caller = "site/actions.ts";
    let server_code = r#"const handle = () => new Response('ok');
const preview = { routes: { '/preview-only': { GET: handle } } };
Bun.serve({ routes: { '/api/live': { GET: handle }, '/static': new Response('ok'), '/fallback': false } });
Bun.serve({ fetch: handle, development: { routes: { '/nested-preview': { GET: handle } } } });
app.get('/explicit', handle);
"#;
    let dynamic_code = r#"const handle = () => new Response('ok');
const config = { routes: { '/dynamic': { GET: handle } } };
Bun.serve(config);
"#;
    let caller_code = r#"export async function paths() {
    await fetch('/api/live');
    await fetch('/preview-only');
    await fetch('/nested-preview');
    await fetch('/explicit');
    await fetch('/dynamic');
}
"#;
    let write = |path, text: &str| {
        let file = project.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    };
    let architecture = r#"{"project":{"name":"Bun routes","summary":"Inline routes."},"nodes":[{"id":"api","label":"API","kind":"service","summary":"Bun endpoints.","paths":["src/**"]},{"id":"site","label":"Site","kind":"ui","summary":"Call sites.","paths":["site/**"]}]}"#;
    write("floorplan/architecture.json", architecture);
    write(server, server_code);
    write(dynamic, dynamic_code);
    write(caller, caller_code);
    floorplan_note_request(&client, &gateway, &token, &project, "scan", false).await;
    let original_scan = std::fs::read(&scan_path).unwrap();

    let check =
        |operation: &str, visible: &[(&str, &str, &str)], emitted_calls: &[(&str, &str, u64)]| {
            let graph: Value =
                serde_json::from_slice(&std::fs::read(map.join("graph.json")).unwrap()).unwrap();
            let routes = graph["routes"].as_array().unwrap();
            assert_eq!(routes.len(), visible.len(), "{operation}: route count");
            let actual: std::collections::BTreeSet<_> = routes
                .iter()
                .map(|route| {
                    (
                        route["f"].as_str().unwrap(),
                        route["m"].as_str().unwrap(),
                        route["p"].as_str().unwrap(),
                    )
                })
                .collect();
            assert_eq!(
                actual,
                visible
                    .iter()
                    .copied()
                    .collect::<std::collections::BTreeSet<_>>(),
                "{operation}: graph routes"
            );

            let caller_id = format!("f:{caller}");
            let mut calls = Vec::new();
            for link in graph["links"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|link| link["a"] == caller_id && link["k"] == "http")
            {
                assert_eq!(link["inferred"], true);
                for call in link["calls"].as_array().unwrap() {
                    let route = &routes[call[0].as_u64().unwrap() as usize];
                    let file = route["f"].as_str().unwrap();
                    assert_eq!(link["b"], format!("f:{file}"));
                    calls.push((
                        file,
                        route["p"].as_str().unwrap(),
                        call[1].as_u64().unwrap(),
                    ));
                }
            }
            calls.sort_unstable();
            let mut emitted_calls = emitted_calls.to_vec();
            emitted_calls.sort_unstable();
            assert_eq!(calls, emitted_calls, "{operation}: graph call lines");
        };

    let mut kept = vec![
        (server, "GET", "/api/live"),
        (server, "ANY", "/static"),
        (server, "GET", "/explicit"),
        (dynamic, "GET", "/dynamic"),
    ];
    let omitted = [
        (server, "GET", "/preview-only"),
        (server, "GET", "/nested-preview"),
    ];
    let mut calls = vec![
        (server, "/api/live", 2),
        (server, "/explicit", 5),
        (dynamic, "/dynamic", 6),
    ];

    floorplan_note_request(&client, &gateway, &token, &project, "build", false).await;
    check("build", &kept, &calls);
    assert_eq!(std::fs::read(&scan_path).unwrap(), original_scan);

    let changed = server_code.replace("'/api/live'", "'/api/next'");
    assert_eq!(changed.len(), server_code.len());
    write(server, &changed);
    floorplan_note_request(&client, &gateway, &token, &project, "build", false).await;
    let mut stale_routes = kept.clone();
    stale_routes.extend(omitted);
    let mut stale_calls = calls.clone();
    stale_calls.extend([(server, "/preview-only", 3), (server, "/nested-preview", 4)]);
    check("build with changed source", &stale_routes, &stale_calls);
    assert_eq!(std::fs::read(&scan_path).unwrap(), original_scan);

    let updated_caller = caller_code.replace("'/api/live'", "'/api/next'");
    write(caller, &updated_caller);
    floorplan_note_request(&client, &gateway, &token, &project, "refresh", false).await;
    kept[0].2 = "/api/next";
    calls[0].1 = "/api/next";
    check("refresh", &kept, &calls);

    let refreshed_scan = std::fs::read(&scan_path).unwrap();
    for bytes in [&original_scan, &refreshed_scan] {
        let scan: Value = serde_json::from_slice(bytes).unwrap();
        let scanned_routes = scan["routes"].as_array().unwrap();
        for (file, method, path) in omitted {
            assert!(scanned_routes.iter().any(|route| route["file"] == file
                && route["method"] == method
                && route["path"] == path));
        }
    }
    for (path, contents) in [
        (server, changed.as_str()),
        (caller, updated_caller.as_str()),
        (dynamic, dynamic_code),
        ("floorplan/architecture.json", architecture),
    ] {
        assert_eq!(
            std::fs::read_to_string(project.join(path)).unwrap(),
            contents
        );
    }
}

#[tokio::test]
async fn floorplan_build_and_refresh_recheck_csharp_comment_guards() {
    let gateway = Gateway::start_configured(|_, command| {
        command
            .env("JAIT_FLOORPLAN_SKILL_DIR", blueprint_fixture_skill())
            .env("JAIT_NODE_BIN", blueprint_fixture_node())
            .env("FLOORPLAN_AGENT", "none")
            .env("FLOORPLAN_UNATTENDED", "1");
    });
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let token = login(&client, &gateway).await;
    let project = gateway.directory.join("csharp-comment-guard-project");
    let map = project.join("floorplan");
    std::fs::create_dir_all(&map).unwrap();
    let scan_path = map.join(".cache/scan.json");
    let source_path = project.join("Program.cs");
    let source = r#"var app = WebApplication.CreateBuilder(args).Build();
app.MapGet("/commented", SharedHandlers.List); // TenantAuth.Check();
app.MapGet("/typed", SharedHandlers.List).RequireAuthorization();
app.MapGet("/plain", SharedHandlers.List);
app.MapPost("/status", SharedHandlers.List);
app.Run();
"#;
    let architecture = r#"{"project":{"name":"Access checks","summary":"A small service."},"nodes":[{"id":"api","label":"Service","kind":"service","summary":"Answers requests.","paths":["Program.cs"]}]}"#;
    std::fs::write(&source_path, source).unwrap();
    std::fs::write(map.join("architecture.json"), architecture).unwrap();

    let check_graph = |operation: &str, expected_locations: &[u64]| {
        let graph: Value =
            serde_json::from_slice(&std::fs::read(map.join("graph.json")).unwrap()).unwrap();
        let routes: Vec<_> = graph["routes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                (
                    r["m"].as_str().unwrap(),
                    r["p"].as_str().unwrap(),
                    r["l"].as_u64().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            routes,
            [
                ("GET", "/commented", 2),
                ("GET", "/typed", 3),
                ("GET", "/plain", 4),
                ("POST", "/status", 5),
            ],
            "{operation}: route identities",
        );
        let finding = graph["health"]["issues"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["id"] == "open-endpoints:Program.cs")
            .expect("the plain endpoint always needs review");
        let mut lines: Vec<_> = finding["locations"]
            .as_array()
            .unwrap()
            .iter()
            .map(|location| {
                assert_eq!(location["file"], "Program.cs");
                location["line"].as_u64().unwrap()
            })
            .collect();
        lines.sort_unstable();
        assert_eq!(lines, expected_locations, "{operation}: reported endpoints");
    };
    let check_saved_scan =
        |bytes: &[u8]| {
            let scan: Value = serde_json::from_slice(bytes).unwrap();
            let program = scan["files"]
                .as_array()
                .unwrap()
                .iter()
                .find(|file| file["path"] == "Program.cs")
                .unwrap();
            let findings = program["issues"].as_array().unwrap();
            assert!(findings.iter().any(|issue| issue["k"] == "route"
                && issue["line"] == 2
                && issue["via"] == "inline"));
            assert!(findings.iter().any(|issue| issue["k"] == "route"
                && issue["line"] == 3
                && issue["via"] == "attribute"));
        };

    floorplan_note_request(&client, &gateway, &token, &project, "scan", false).await;
    let original_scan = std::fs::read(&scan_path).unwrap();
    check_saved_scan(&original_scan);
    floorplan_note_request(&client, &gateway, &token, &project, "build", false).await;
    check_graph("build", &[2, 4]);
    assert_eq!(std::fs::read(&scan_path).unwrap(), original_scan);

    let changed = source.replace("TenantAuth.Check()", "TenantAuth.Audit()");
    assert_eq!(changed.len(), source.len());
    std::fs::write(&source_path, changed).unwrap();
    floorplan_note_request(&client, &gateway, &token, &project, "build", false).await;
    check_graph("build after a same-size source edit", &[4]);
    assert_eq!(std::fs::read(&scan_path).unwrap(), original_scan);

    std::fs::write(&source_path, source).unwrap();
    floorplan_note_request(&client, &gateway, &token, &project, "refresh", false).await;
    check_graph("refresh", &[2, 4]);
    check_saved_scan(&std::fs::read(&scan_path).unwrap());
    assert_eq!(std::fs::read_to_string(source_path).unwrap(), source);
    assert_eq!(
        std::fs::read_to_string(map.join("architecture.json")).unwrap(),
        architecture
    );
}

#[tokio::test]
async fn floorplan_build_and_refresh_scope_literal_fetch_bodies() {
    let gateway = Gateway::start_configured(|_, command| {
        command
            .env("JAIT_FLOORPLAN_SKILL_DIR", blueprint_fixture_skill())
            .env("JAIT_NODE_BIN", blueprint_fixture_node())
            .env("FLOORPLAN_AGENT", "none")
            .env("FLOORPLAN_UNATTENDED", "1");
    });
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let token = login(&client, &gateway).await;
    let project = gateway.directory.join("fetch-body-project");
    let map = project.join("floorplan");
    let scan_path = map.join(".cache/scan.json");
    let server = "services/routes.ts";
    let caller = "site/actions.ts";
    let same_line = "site/same-line.ts";
    let later = "site/later.ts";
    let architecture = "floorplan/architecture.json";
    let routes_source = r#"import express from 'express';
const app = express();
const handler = (_req, res) => res.send('ready');
app.post('/items', handler);
app.post('/preview', handler);
app.post('/also-real', handler);
app.post('/pending', handler);
app.listen(3000);
"#;
    let caller_source = r#"export async function paths() {
  await fetch('/items', { method: 'POST', body: '/preview' });
  await fetch('/also-real', { method: 'POST' });
}
"#;
    let same_line_source = r#"export async function paths() {
  await fetch('/items', { method: 'POST', body: '/preview' }); await fetch('/preview', { method: 'POST' });
}
"#;
    let later_source = r#"export async function paths() {
  await fetch('/items', { method: 'POST', body: '/preview' });
  await fetch('/preview', { method: 'POST' });
}
"#;
    let authored = r#"{"project":{"name":"Request inputs","summary":"Receives item updates."},"nodes":[{"id":"service","label":"Service","kind":"service","summary":"Receives requests.","paths":["services/**"]},{"id":"site","label":"Site","kind":"ui","summary":"Sends updates.","paths":["site/**"]}]}"#;
    let write = |path, text: &str| {
        let file = project.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    };
    for (path, text) in [
        (server, routes_source),
        (caller, caller_source),
        (same_line, same_line_source),
        (later, later_source),
        (architecture, authored),
    ] {
        write(path, text);
    }

    let check_graph = |operation: &str, body_link: Option<&str>| {
        let graph: Value =
            serde_json::from_slice(&std::fs::read(map.join("graph.json")).unwrap()).unwrap();
        let routes = graph["routes"].as_array().unwrap();
        let mut route_paths: Vec<_> = routes
            .iter()
            .map(|route| {
                assert_eq!(route["f"], server, "{operation}: route location");
                assert_eq!(route["m"], "POST", "{operation}: route method");
                route["p"].as_str().unwrap()
            })
            .collect();
        route_paths.sort_unstable();
        assert_eq!(
            route_paths,
            ["/also-real", "/items", "/pending", "/preview"],
            "{operation}: route paths"
        );

        let links = graph["links"].as_array().unwrap();
        let target = format!("f:{server}");
        let mut caller_paths = vec!["/also-real", "/items"];
        caller_paths.extend(body_link);
        caller_paths.sort_unstable();
        for (from, expected) in [
            (caller, caller_paths.as_slice()),
            (same_line, &["/items", "/preview"]),
            (later, &["/items", "/preview"]),
        ] {
            let from_id = format!("f:{from}");
            let link = links
                .iter()
                .find(|link| link["k"] == "http" && link["a"] == from_id && link["b"] == target)
                .unwrap_or_else(|| panic!("{operation}: no HTTP link from {from}"));
            let mut paths: Vec<_> = link["calls"]
                .as_array()
                .unwrap()
                .iter()
                .map(|call| {
                    routes[call[0].as_u64().unwrap() as usize]["p"]
                        .as_str()
                        .unwrap()
                })
                .collect();
            paths.sort_unstable();
            assert_eq!(paths, expected, "{operation}: HTTP calls from {from}");
        }
    };
    let check_saved_scan = |bytes: &[u8], body: &str, route_line: u64| {
        let scan: Value = serde_json::from_slice(bytes).unwrap();
        let calls = scan["http"].as_array().unwrap();
        assert!(calls.iter().any(|call| {
            call["from"] == caller
                && call["to"] == server
                && call["method"] == "POST"
                && call["call"] == body
                && call["path"] == body
                && call["line"] == 2
                && call["routeLine"] == route_line
        }));
    };

    floorplan_note_request(&client, &gateway, &token, &project, "scan", false).await;
    let original_scan = std::fs::read(&scan_path).unwrap();
    check_saved_scan(&original_scan, "/preview", 5);

    floorplan_note_request(&client, &gateway, &token, &project, "build", false).await;
    check_graph("build", None);
    assert_eq!(std::fs::read(&scan_path).unwrap(), original_scan);

    let updated_caller = caller_source.replace("/preview", "/pending");
    assert_eq!(updated_caller.len(), caller_source.len());
    write(caller, &updated_caller);
    floorplan_note_request(&client, &gateway, &token, &project, "build", false).await;
    check_graph("build after a same-size source edit", Some("/preview"));
    assert_eq!(std::fs::read(&scan_path).unwrap(), original_scan);

    floorplan_note_request(&client, &gateway, &token, &project, "refresh", false).await;
    check_graph("refresh", None);
    check_saved_scan(&std::fs::read(&scan_path).unwrap(), "/pending", 7);
    for (path, text) in [
        (server, routes_source),
        (caller, updated_caller.as_str()),
        (same_line, same_line_source),
        (later, later_source),
        (architecture, authored),
    ] {
        assert_eq!(std::fs::read_to_string(project.join(path)).unwrap(), text);
    }
}

#[tokio::test]
async fn floorplan_build_and_refresh_scope_direct_serverless_handlers() {
    let gateway = Gateway::start_configured(|_, command| {
        command
            .env("JAIT_FLOORPLAN_SKILL_DIR", blueprint_fixture_skill())
            .env("JAIT_NODE_BIN", blueprint_fixture_node())
            .env("FLOORPLAN_AGENT", "none")
            .env("FLOORPLAN_UNATTENDED", "1");
    });
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let token = login(&client, &gateway).await;
    let project = gateway.directory.join("serverless-export-project");
    let map = project.join("floorplan");
    let scan_path = map.join(".cache/scan.json");
    let config = r#"service: orders
functions:
  current:
    handler: src/handlers.current
    events:
      - httpApi: GET /current
  old:
    handler: src/handlers.removed
    events:
      - httpApi: GET /retired
  alias:
    handler: src/barrel.live
    events:
      - httpApi: GET /via-alias
  alternateOne:
    handler: src/handlers.removed
    events:
      - httpApi: GET /duplicate
  uncertainFile:
    handler: src/uncertain.retired
    events:
      - httpApi: GET /alternative
  alternateTwo:
    handler: src/handlers.current
    events:
      - httpApi: GET /duplicate
"#;
    let source = r#"function current() { return {statusCode: 200}; }
function removed() { return {statusCode: 404}; }
function aliased() { return {statusCode: 200}; }
export { current, aliased as live };
"#;
    let actions = r#"export async function paths() {
  await fetch('/current');
  await fetch('/retired');
  await fetch('/via-alias');
  await fetch('/duplicate');
  await fetch('/alternative');
}
"#;
    let architecture = r#"{"project":{"name":"Serverless routes","summary":"Handler exports."},"nodes":[{"id":"api","label":"Handlers","kind":"service","summary":"Handlers.","paths":["src/**"]},{"id":"site","label":"Pages","kind":"ui","summary":"Calls.","paths":["site/**"]}]}"#;
    let write = |path, text: &str| {
        let file = project.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    };
    for (path, text) in [
        ("serverless.yml", config),
        ("src/handlers.ts", source),
        (
            "src/uncertain.ts",
            "function retired() {}\nexport function other() {}\n",
        ),
        ("src/uncertain.js", "export function retired() {}\n"),
        ("src/barrel.ts", "export { live } from './handlers';\n"),
        ("site/actions.ts", actions),
        ("floorplan/architecture.json", architecture),
    ] {
        write(path, text);
    }

    let check_graph = |operation: &str, retired: bool| {
        let graph: Value =
            serde_json::from_slice(&std::fs::read(map.join("graph.json")).unwrap()).unwrap();
        let routes = graph["routes"].as_array().unwrap();
        let mut expected = vec!["/alternative", "/current", "/duplicate", "/via-alias"];
        if retired {
            expected.insert(3, "/retired");
        }
        let mut route_paths = routes
            .iter()
            .map(|route| {
                let path = route["p"].as_str().unwrap();
                let file = if path == "/alternative" {
                    "src/uncertain.ts"
                } else {
                    "src/handlers.ts"
                };
                assert_eq!(route["f"], file, "{operation}");
                path
            })
            .collect::<Vec<_>>();
        route_paths.sort_unstable();
        assert_eq!(route_paths, expected, "{operation}: routes");
        let mut calls = graph["links"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|link| link["a"] == "f:site/actions.ts" && link["k"] == "http")
            .flat_map(|link| link["calls"].as_array().unwrap())
            .map(|call| {
                routes[call[0].as_u64().unwrap() as usize]["p"]
                    .as_str()
                    .unwrap()
            })
            .collect::<Vec<_>>();
        calls.sort_unstable();
        assert_eq!(calls, expected, "{operation}: inferred links");
    };

    floorplan_note_request(&client, &gateway, &token, &project, "scan", false).await;
    let original_scan = std::fs::read(&scan_path).unwrap();
    let mut legacy_scan: Value = serde_json::from_slice(&original_scan).unwrap();
    let mut proven = legacy_scan["routes"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .filter_map(|row| {
            row.as_object_mut()?.remove("directOrigin")?;
            row.get("path")?.as_str().map(str::to_owned)
        })
        .collect::<Vec<_>>();
    proven.sort_unstable();
    assert_eq!(proven, ["/current", "/retired"]);

    floorplan_note_request(&client, &gateway, &token, &project, "build", false).await;
    check_graph("build", false);
    assert_eq!(std::fs::read(&scan_path).unwrap(), original_scan);

    let legacy_bytes = serde_json::to_vec(&legacy_scan).unwrap();
    std::fs::write(&scan_path, &legacy_bytes).unwrap();
    floorplan_note_request(&client, &gateway, &token, &project, "build", false).await;
    check_graph("build with an older cache", true);
    assert_eq!(std::fs::read(&scan_path).unwrap(), legacy_bytes);
    std::fs::write(&scan_path, &original_scan).unwrap();

    let changed_config = config.replacen("src/handlers.removed", "src/handlers.current", 1);
    assert_eq!(changed_config.len(), config.len());
    write("serverless.yml", &changed_config);
    floorplan_note_request(&client, &gateway, &token, &project, "build", false).await;
    check_graph("build with changed configuration", true);
    assert_eq!(std::fs::read(&scan_path).unwrap(), original_scan);
    write("serverless.yml", config);

    let changed_source = source.replace("export { current,", "export { removed,");
    assert_eq!(changed_source.len(), source.len());
    write("src/handlers.ts", &changed_source);
    floorplan_note_request(&client, &gateway, &token, &project, "build", false).await;
    check_graph("build with changed handler source", true);
    assert_eq!(std::fs::read(&scan_path).unwrap(), original_scan);
    write("src/handlers.ts", source);

    floorplan_note_request(&client, &gateway, &token, &project, "refresh", false).await;
    check_graph("refresh", false);
    assert_eq!(
        std::fs::read_to_string(project.join("serverless.yml")).unwrap(),
        config
    );
    assert_eq!(
        std::fs::read_to_string(project.join("src/handlers.ts")).unwrap(),
        source
    );
    assert_eq!(
        std::fs::read_to_string(map.join("architecture.json")).unwrap(),
        architecture
    );
}

#[tokio::test]
async fn floorplan_build_and_refresh_scope_nuxt_literal_links() {
    let gateway = Gateway::start_configured(|_, command| {
        command
            .env("JAIT_FLOORPLAN_SKILL_DIR", blueprint_fixture_skill())
            .env("JAIT_NODE_BIN", blueprint_fixture_node())
            .env("FLOORPLAN_AGENT", "none")
            .env("FLOORPLAN_UNATTENDED", "1");
    });
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let token = login(&client, &gateway).await;
    let project = gateway.directory.join("nuxt-auto-import-project");
    let map = project.join("floorplan");
    let scan_path = map.join(".cache/scan.json");
    let architecture = r#"{"project":{"name":"Nuxt auto-imports","summary":"Conventional composable references."},"nodes":[{"id":"api","label":"Composables","kind":"service","summary":"Project data.","paths":["composables/**"]},{"id":"site","label":"Pages","kind":"ui","summary":"Page examples.","paths":["pages/**"]}]}"#;
    let literal = "export const help = \"useProjects()\";\n";
    let target = "composables/useProjects.ts";
    let sources = [
        ("nuxt.config.ts", "export default defineNuxtConfig({});\n"),
        (target, "export function useProjects() { return []; }\n"),
        ("pages/literal.ts", literal),
        (
            "pages/call.ts",
            "export const help = \"useProjects()\";\nexport const data = useProjects();\n",
        ),
        (
            "pages/explicit.ts",
            "import { useProjects } from '../composables/useProjects';\nexport const help = \"useProjects()\";\nexport const load = useProjects;\n",
        ),
        (
            "pages/merged.ts",
            "import '../composables/useProjects';\nexport const help = \"useProjects()\";\n",
        ),
        (
            "pages/template.ts",
            "export const help = `useProjects()`;\n",
        ),
        ("pages/control.ts", "export const help = \"projects\";\n"),
        ("floorplan/architecture.json", architecture),
    ];
    let write = |path, text: &str| {
        let file = project.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    };
    for (path, text) in sources {
        write(path, text);
    }

    let expected_links = |literal_weight| {
        [
            ("pages/call.ts", Some(1)),
            ("pages/explicit.ts", Some(1)),
            ("pages/merged.ts", Some(2)),
            ("pages/template.ts", Some(1)),
            ("pages/control.ts", None),
            ("pages/literal.ts", literal_weight),
        ]
    };
    let check_scan = |bytes: &[u8]| {
        let scan: Value = serde_json::from_slice(bytes).unwrap();
        let edges = scan["edges"].as_array().unwrap();
        for (path, expected) in expected_links(Some(1)) {
            let mut matching = edges
                .iter()
                .filter(|edge| edge["from"] == path && edge["to"] == target);
            let weight = matching.next().map(|edge| {
                assert_eq!(edge["names"], json!(["useProjects"]), "saved scan: {path}");
                edge["count"].as_u64().unwrap_or(1)
            });
            assert_eq!(weight, expected, "saved scan: {path}");
            assert!(matching.next().is_none(), "duplicated scan edge: {path}");
        }
    };
    let check_graph = |operation: &str, literal_weight| {
        let graph: Value =
            serde_json::from_slice(&std::fs::read(map.join("graph.json")).unwrap()).unwrap();
        let links = graph["links"].as_array().unwrap();
        let to = format!("f:{target}");
        for (path, expected) in expected_links(literal_weight) {
            let from = format!("f:{path}");
            let mut matching = links.iter().filter(|link| {
                link["a"] == from.as_str() && link["b"] == to.as_str() && link["k"] == "import"
            });
            let weight = matching.next().map(|link| {
                assert_eq!(link["names"], json!(["useProjects"]), "{operation}: {path}");
                link["w"].as_u64().unwrap()
            });
            assert_eq!(weight, expected, "{operation}: {path}");
            assert!(
                matching.next().is_none(),
                "{operation}: duplicated link from {path}"
            );
        }
    };

    floorplan_note_request(&client, &gateway, &token, &project, "scan", false).await;
    let original_scan = std::fs::read(&scan_path).unwrap();
    check_scan(&original_scan);
    floorplan_note_request(&client, &gateway, &token, &project, "build", false).await;
    check_graph("build", None);
    assert_eq!(std::fs::read(&scan_path).unwrap(), original_scan);

    let updated = literal.replace("help", "demo");
    assert_eq!(updated.len(), literal.len());
    write("pages/literal.ts", &updated);
    floorplan_note_request(&client, &gateway, &token, &project, "build", false).await;
    check_graph("build after a same-size edit", Some(1));
    assert_eq!(std::fs::read(&scan_path).unwrap(), original_scan);

    floorplan_note_request(&client, &gateway, &token, &project, "refresh", false).await;
    check_graph("refresh", None);
    check_scan(&std::fs::read(&scan_path).unwrap());
    for (path, text) in sources {
        assert_eq!(
            std::fs::read_to_string(project.join(path)).unwrap(),
            if path == "pages/literal.ts" {
                &updated
            } else {
                text
            },
            "{path}"
        );
    }
}

#[tokio::test]
async fn floorplan_build_and_refresh_resolve_typed_module_imports() {
    let gateway = Gateway::start_configured(|_, command| {
        command
            .env("JAIT_FLOORPLAN_SKILL_DIR", blueprint_fixture_skill())
            .env("JAIT_NODE_BIN", blueprint_fixture_node())
            .env("FLOORPLAN_AGENT", "none")
            .env("FLOORPLAN_UNATTENDED", "1");
    });
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let token = login(&client, &gateway).await;
    let project = gateway.directory.join("typed-module-project");
    let map = project.join("floorplan");
    let scan_path = map.join(".cache/scan.json");
    let architecture = r#"{"project":{"name":"Typed module imports","summary":"A module resolution fixture."},"nodes":[{"id":"modules","label":"Modules","kind":"service","summary":"Application modules.","paths":["src/**"]}]}"#;
    let typed_esm = "export const value = 'esm';\n";
    let edited_esm = "export const value = 'new';\n";
    assert_eq!(typed_esm.len(), edited_esm.len());
    let write = |path, text: &str| {
        let path = project.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    let authored = [
        ("src/reports.ts", "export const value = 'generic';\n"),
        ("src/reports.mts", typed_esm),
        ("src/reports.cts", "export const value = 'cjs';\n"),
        ("src/runtime.mjs", "export const value = 'runtime';\n"),
        ("src/runtime.mts", "export const value = 'typed';\n"),
        ("src/generic-only.ts", "export const value = 'generic';\n"),
        ("floorplan/architecture.json", architecture),
    ];
    for (path, text) in authored {
        write(path, text);
    }
    let imports = [
        ("src/esm.mts", "./reports.mjs", "src/reports.ts"),
        ("src/common.cts", "./reports.cjs", "src/reports.ts"),
        ("src/plain.ts", "./reports.js", "src/reports.ts"),
        ("src/exact.mts", "./runtime.mjs", "src/runtime.mjs"),
        (
            "src/missing.mts",
            "./generic-only.mjs",
            "src/generic-only.ts",
        ),
        ("src/merged.mts", "./reports.mjs", "src/reports.ts"),
    ];
    let import_source = |path, specifier| {
        let extra = if path == "src/merged.mts" {
            "import './reports.js';\n"
        } else {
            ""
        };
        format!("import {{ value }} from '{specifier}';\n{extra}export const used = value;\n")
    };
    for (path, specifier, _) in imports {
        write(path, &import_source(path, specifier));
    }

    let check_scan = |bytes: &[u8]| {
        let scan: Value = serde_json::from_slice(bytes).unwrap();
        let edges = scan["edges"].as_array().unwrap();
        for (path, _, before) in imports {
            let matching: Vec<_> = edges.iter().filter(|edge| edge["from"] == path).collect();
            assert_eq!(matching.len(), 1, "saved scan: {path}");
            assert_eq!(matching[0]["to"], before, "saved scan: {path}");
            assert_eq!(matching[0]["names"], json!(["value"]), "saved scan: {path}");
        }
    };
    let check_graph = |operation: &str, esm_target| {
        let graph: Value =
            serde_json::from_slice(&std::fs::read(map.join("graph.json")).unwrap()).unwrap();
        let links = graph["links"].as_array().unwrap();
        for (path, _, bundled_target) in imports {
            let target = match path {
                "src/esm.mts" => esm_target,
                "src/common.cts" => "src/reports.cts",
                _ => bundled_target,
            };
            let from = format!("f:{path}");
            let matching: Vec<_> = links
                .iter()
                .filter(|link| link["a"] == from.as_str() && link["k"] == "import")
                .collect();
            assert_eq!(matching.len(), 1, "{operation}: {path}");
            assert_eq!(
                matching[0]["b"],
                format!("f:{target}"),
                "{operation}: {path}"
            );
            assert_eq!(
                matching[0]["names"],
                json!(["value"]),
                "{operation}: {path}"
            );
            assert_eq!(
                matching[0]["w"],
                if path == "src/merged.mts" { 2 } else { 1 },
                "{operation}: {path}"
            );
        }
    };

    floorplan_note_request(&client, &gateway, &token, &project, "scan", false).await;
    let original_scan = std::fs::read(&scan_path).unwrap();
    check_scan(&original_scan);
    floorplan_note_request(&client, &gateway, &token, &project, "build", false).await;
    check_graph("build", "src/reports.mts");
    assert_eq!(std::fs::read(&scan_path).unwrap(), original_scan);

    write("src/reports.mts", edited_esm);
    floorplan_note_request(&client, &gateway, &token, &project, "build", false).await;
    check_graph("build after a same-size target edit", "src/reports.ts");
    assert_eq!(std::fs::read(&scan_path).unwrap(), original_scan);

    floorplan_note_request(&client, &gateway, &token, &project, "refresh", false).await;
    check_graph("refresh", "src/reports.mts");
    check_scan(&std::fs::read(&scan_path).unwrap());
    for (path, text) in authored {
        let expected = if path == "src/reports.mts" {
            edited_esm
        } else {
            text
        };
        assert_eq!(
            std::fs::read_to_string(project.join(path)).unwrap(),
            expected,
            "{path}"
        );
    }
    for (path, specifier, _) in imports {
        assert_eq!(
            std::fs::read_to_string(project.join(path)).unwrap(),
            import_source(path, specifier),
            "{path}"
        );
    }
}

#[tokio::test]
async fn floorplan_build_and_refresh_link_explicit_express_all_calls() {
    let gateway = Gateway::start_configured(|_, command| {
        command
            .env("JAIT_FLOORPLAN_SKILL_DIR", blueprint_fixture_skill())
            .env("JAIT_NODE_BIN", blueprint_fixture_node())
            .env("FLOORPLAN_AGENT", "none")
            .env("FLOORPLAN_UNATTENDED", "1");
    });
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let token = login(&client, &gateway).await;
    let project = gateway.directory.join("express-all-project");
    let map = project.join("floorplan");
    let scan_path = map.join(".cache/scan.json");
    let server = r#"import express from "express";
const app = express();
app.all("/api/catalog", (_req, res) => res.send("catalog"));
app.get("/api/status", (_req, res) => res.send("ready"));
app.get("/api/readonly", (_req, res) => res.send("readonly"));
app.all("/api/default", (_req, res) => res.send("default"));
app.all("/api/competing", (_req, res) => res.send("primary"));
"#;
    let caller = r#"export async function refresh() {
  await fetch("/api/catalog", { method: "PUT" });
  await fetch("/api/status");
  await fetch("/api/readonly", { method: "PUT" });
  await fetch("/api/default");
  await fetch("/api/competing", { method: "PUT" });
}
"#;
    let competing = r#"import express from "express";
const app = express();
app.all("/api/competing", (_req, res) => res.send("secondary"));
"#;
    let architecture = r#"{"project":{"name":"Storefront","summary":"A catalog client and service."},"nodes":[{"id":"client","label":"Catalog client","kind":"ui","summary":"Requests catalog data.","paths":["src/client.ts"]},{"id":"server","label":"Catalog service","kind":"service","summary":"Serves catalog data.","paths":["src/server.ts","src/competing.ts"]}]}"#;
    let write = |path, text: &str| {
        let path = project.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write("src/server.ts", server);
    write("src/client.ts", caller);
    write("src/competing.ts", competing);
    write("floorplan/architecture.json", architecture);

    let check_scan = |bytes: &[u8]| {
        let scan: Value = serde_json::from_slice(bytes).unwrap();
        let http = scan["http"].as_array().unwrap();
        assert_eq!(http.len(), 2, "{http:?}");
        assert!(http.iter().any(|row| row["path"] == "/api/status"));
        assert!(http.iter().any(|row| row["path"] == "/api/default"));
        assert!(scan["routes"].as_array().unwrap().iter().any(|row| {
            row["path"] == "/api/catalog" && row["method"] == "ALL" && row["line"] == 3
        }));
    };
    let check_graph = |operation: &str, restored| {
        let graph: Value =
            serde_json::from_slice(&std::fs::read(map.join("graph.json")).unwrap()).unwrap();
        let http = graph["links"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["k"] == "http");
        let links = http.collect::<Vec<_>>();
        assert_eq!(links.len(), 1, "{operation}: {links:?}");
        let link = links[0];
        assert_eq!(link["a"], "f:src/client.ts", "{operation}");
        assert_eq!(link["b"], "f:src/server.ts", "{operation}");
        let labels = link["labels"].as_array().unwrap();
        assert_eq!(
            labels.len(),
            if restored { 3 } else { 2 },
            "{operation}: {labels:?}"
        );
        assert!(labels.contains(&json!("GET /api/status")), "{operation}");
        assert!(labels.contains(&json!("ALL /api/default")), "{operation}");
        assert_eq!(
            labels.contains(&json!("ALL /api/catalog")),
            restored,
            "{operation}"
        );
        let catalog = graph["routes"]
            .as_array()
            .unwrap()
            .iter()
            .position(|row| {
                row["f"] == "src/server.ts" && row["m"] == "ALL" && row["p"] == "/api/catalog"
            })
            .unwrap();
        assert_eq!(
            link["calls"]
                .as_array()
                .unwrap()
                .contains(&json!([catalog, 2])),
            restored,
            "{operation}"
        );
    };

    floorplan_note_request(&client, &gateway, &token, &project, "scan", false).await;
    let original_scan = std::fs::read(&scan_path).unwrap();
    check_scan(&original_scan);
    floorplan_note_request(&client, &gateway, &token, &project, "build", false).await;
    check_graph("build", true);
    assert_eq!(std::fs::read(&scan_path).unwrap(), original_scan);

    let edited = server.replace("res.send(\"catalog\")", "res.send(\"updated\")");
    assert_eq!(edited.len(), server.len());
    assert_ne!(edited, server);
    write("src/server.ts", &edited);
    floorplan_note_request(&client, &gateway, &token, &project, "build", false).await;
    check_graph("build with a stale destination", false);
    assert_eq!(std::fs::read(&scan_path).unwrap(), original_scan);

    floorplan_note_request(&client, &gateway, &token, &project, "refresh", false).await;
    check_graph("refresh", true);
    check_scan(&std::fs::read(&scan_path).unwrap());
    assert_eq!(
        std::fs::read_to_string(project.join("src/server.ts")).unwrap(),
        edited
    );
    for (path, text) in [
        ("src/client.ts", caller),
        ("src/competing.ts", competing),
        ("floorplan/architecture.json", architecture),
    ] {
        assert_eq!(
            std::fs::read_to_string(project.join(path)).unwrap(),
            text,
            "{path}"
        );
    }
}
