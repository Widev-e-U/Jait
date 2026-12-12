//! Floorplan requests through the real gateway executable and isolated storage.
#![cfg(unix)]
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::Duration,
};

struct Gateway {
    child: Child,
    directory: PathBuf,
    base: String,
}

impl Gateway {
    fn start() -> Self {
        let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/binary-floorplan-tests")
            .join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&directory).unwrap();
        let directory = directory.canonicalize().unwrap();
        let (child, base) = Self::launch(&directory);
        Self {
            child,
            directory,
            base,
        }
    }

    fn launch(directory: &std::path::Path) -> (Child, String) {
        let mut child = Command::new(env!("CARGO_BIN_EXE_jait-gateway"))
            .env_clear()
            .env("HOME", directory)
            .env("JAIT_RUST_APPLICATION", "1")
            .env("JAIT_RUST_PORT", "0")
            .env("JAIT_RUST_PROJECT_ROOT", directory)
            .env("JAIT_RUST_DB", directory.join("gateway.sqlite"))
            .env("JWT_SECRET", "isolated-binary-floorplan-test-secret")
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap();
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

fn encode(project: &std::path::Path) -> String {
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
