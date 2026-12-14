//! Terminal requests through the real gateway executable and isolated storage.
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
            .join("../../.jait/artifacts/binary-terminal-tests")
            .join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&directory).unwrap();
        let directory = directory.canonicalize().unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_jait-gateway"))
            .env_clear()
            .env("HOME", &directory)
            .env("JAIT_RUST_APPLICATION", "1")
            .env("JAIT_RUST_PORT", "0")
            .env("JAIT_RUST_PROJECT_ROOT", &directory)
            .env("JAIT_RUST_DB", directory.join("gateway.sqlite"))
            .env("JWT_SECRET", "isolated-binary-terminal-test-secret")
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
        Self {
            child,
            directory,
            base: format!("http://{address}"),
        }
    }
}

impl Drop for Gateway {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

#[tokio::test]
async fn terminal_execute_rejects_an_overlapping_command() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let account = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username": "owner", "password": "owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let token = account["access_token"].as_str().unwrap();
    let terminal = client
        .post(format!("{}/api/terminals", gateway.base))
        .bearer_auth(token)
        .json(&json!({"projectRoot": gateway.directory, "nodeId": "gateway"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let id = terminal["id"].as_str().unwrap();
    let execute_url = format!("{}/api/terminals/{id}/execute", gateway.base);
    let execute = |command: &str| {
        client
            .post(&execute_url)
            .bearer_auth(token)
            .json(&json!({"command": command, "timeout": 15000}))
    };

    let first = tokio::spawn(
        execute(
            ": > terminal-started; while [ ! -f terminal-release ]; do sleep 0.02; done; echo first-command",
        )
        .send(),
    );
    let started = gateway.directory.join("terminal-started");
    tokio::time::timeout(Duration::from_secs(5), async {
        while !started.exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("first command did not start");
    let overlap = tokio::time::timeout(
        Duration::from_secs(5),
        execute(": > terminal-overlap; echo second-command").send(),
    )
    .await;
    std::fs::write(gateway.directory.join("terminal-release"), "").unwrap();
    assert_eq!(
        overlap
            .expect("busy response did not arrive")
            .unwrap()
            .status(),
        reqwest::StatusCode::CONFLICT
    );
    let first = first.await.unwrap().unwrap().json::<Value>().await.unwrap();
    assert_eq!(first["ok"], true, "{first}");
    assert_eq!(first["output"], "first-command", "{first}");

    let reused = execute("echo third-command")
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(reused["ok"], true, "{reused}");
    assert_eq!(reused["output"], "third-command", "{reused}");
    assert!(!gateway.directory.join("terminal-overlap").exists());
}

#[tokio::test]
async fn explicit_gateway_terminal_is_local_and_remote_ids_are_denied() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(45))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}{path}", gateway.base);
    let account = client
        .post(url("/api/auth/register"))
        .json(&json!({
            "username":"owner", "password":"owner-pass-123"
        }))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let token = account["access_token"].as_str().unwrap();
    let terminals = url("/api/terminals");
    assert_eq!(
        client
            .post(&terminals)
            .json(&json!({"nodeId":"gateway"}))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    for remote in ["missing-node", " local "] {
        let response = client
            .post(&terminals)
            .bearer_auth(token)
            .json(&json!({"nodeId":remote}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 404);
    }
    let response = client
        .post(&terminals)
        .bearer_auth(token)
        .json(&json!({"nodeId":" gateway "}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 201);
    let terminal = response.json::<Value>().await.unwrap();
    let id = terminal["id"].as_str().unwrap();
    let item = url(&format!("/api/terminals/{id}"));
    let invitation = client
        .post(url("/api/auth/invitations"))
        .bearer_auth(token)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(invitation.status(), 200);
    let invitation = invitation.json::<Value>().await.unwrap();
    let other = client
        .post(url("/api/auth/register"))
        .json(&json!({"username":"other", "password":"other-pass-123", "invitation":invitation["invitation"]}))
        .send()
        .await
        .unwrap();
    assert_eq!(other.status(), 200);
    let other = other.json::<Value>().await.unwrap();
    let other_token = other["access_token"].as_str().unwrap();
    // A terminal scoped to a real owned chat session is created for its owner...
    let session = client
        .post(url("/api/sessions"))
        .bearer_auth(token)
        .json(&json!({"name":"Terminal owner session"}))
        .send()
        .await
        .unwrap();
    assert_eq!(session.status(), 201);
    let session_id = session.json::<Value>().await.unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let owned = client
        .post(&terminals)
        .bearer_auth(token)
        .json(&json!({"sessionId": session_id}))
        .send()
        .await
        .unwrap();
    assert_eq!(owned.status(), 201);
    let owned = owned.json::<Value>().await.unwrap();
    assert_eq!(owned["sessionId"], session_id);
    assert_eq!(
        client
            .delete(url(&format!(
                "/api/terminals/{}",
                owned["id"].as_str().unwrap()
            )))
            .bearer_auth(token)
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    // ...but another user cannot create a terminal in that session, and an
    // unknown session id is a bare 404 for everyone (Node preHandler parity).
    for (auth, body) in [
        (other_token, json!({"sessionId": session_id})),
        (token, json!({"sessionId": "no-such-session"})),
    ] {
        let denied = client
            .post(&terminals)
            .bearer_auth(auth)
            .json(&body)
            .send()
            .await
            .unwrap();
        assert_eq!(denied.status(), 404);
        assert_eq!(
            denied.json::<Value>().await.unwrap(),
            json!({"error": "Session not found"})
        );
    }
    for method in [reqwest::Method::GET, reqwest::Method::DELETE] {
        let response = client
            .request(method, &item)
            .bearer_auth(other_token)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 404);
    }
    assert_eq!(
        client
            .get(&item)
            .bearer_auth(token)
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    // Executing through the real PTY returns Node's `{ ok, message, output,
    // exitCode, timedOut }` shape with the framing echo stripped: a passing
    // command reports the exact output, a failing one reports ok=false.
    let execute_url = url(&format!("/api/terminals/{id}/execute"));
    let ran = client
        .post(&execute_url)
        .bearer_auth(token)
        .json(&json!({"command": "echo hello-from-binary-test", "timeout": 15000}))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(ran["ok"], true, "{ran}");
    assert_eq!(ran["message"], "Command completed (exit code 0)");
    assert_eq!(ran["output"], "hello-from-binary-test", "{ran}");
    assert_eq!(ran["exitCode"], 0);
    assert_eq!(ran["timedOut"], false);
    let failed = client
        .post(&execute_url)
        .bearer_auth(token)
        .json(&json!({"command": "false", "timeout": 15000}))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(failed["ok"], false, "{failed}");
    assert_eq!(failed["message"], "Command failed (exit code 1)");
    assert_eq!(failed["exitCode"], 1);
    assert_eq!(failed["timedOut"], false);
    assert_eq!(
        client
            .delete(&item)
            .bearer_auth(token)
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
}
