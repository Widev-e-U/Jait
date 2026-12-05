//! Black-box HTTP + WebSocket tests for `/api/screen-share/*` through the composed `jait-gateway` binary.

use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::Duration,
};

const WAIT: Duration = Duration::from_secs(5);

struct Gateway {
    child: Child,
    directory: PathBuf,
    base: String,
}

impl Gateway {
    fn spawn() -> Self {
        let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/disposable")
            .join(format!("binary-screen-share-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        let directory = directory.canonicalize().unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_jait-gateway"))
            .env_clear()
            .env("HOME", &directory)
            .env("JAIT_RUST_APPLICATION", "1")
            .env("JAIT_RUST_PORT", "0")
            .env("JAIT_RUST_DB", directory.join("gateway.sqlite"))
            .env("JAIT_RUST_PROJECT_ROOT", &directory)
            .env("JWT_SECRET", "binary-screen-share-secret")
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

fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap()
}

async fn sign_in(
    client: &reqwest::Client,
    base: &str,
    username: &str,
    password: &str,
    invitation: Option<Value>,
) -> String {
    let mut payload = json!({ "username": username, "password": password });
    if let Some(invitation) = invitation {
        payload["invitation"] = invitation;
    }
    let response = client
        .post(format!("{base}/api/auth/register"))
        .json(&payload)
        .send()
        .await
        .unwrap();
    assert!(response.status().is_success());
    let body: Value = response.json().await.unwrap();
    body["access_token"].as_str().unwrap().to_owned()
}

async fn sign_in_invited(
    client: &reqwest::Client,
    base: &str,
    owner_token: &str,
    username: &str,
    password: &str,
) -> String {
    let invite: Value = client
        .post(format!("{base}/api/auth/invitations"))
        .bearer_auth(owner_token)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    sign_in(
        client,
        base,
        username,
        password,
        Some(invite["invitation"].clone()),
    )
    .await
}

async fn owned_chat(client: &reqwest::Client, base: &str, token: &str, root: &Path) -> String {
    let project: Value = client
        .post(format!("{base}/api/projects"))
        .bearer_auth(token)
        .json(&json!({ "title": "Share", "rootPath": root, "nodeId": "gateway" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let session: Value = client
        .post(format!("{base}/api/sessions"))
        .bearer_auth(token)
        .json(&json!({ "projectId": project["id"], "projectPath": root }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    session["id"].as_str().unwrap().to_owned()
}

struct WsClient(tokio::net::TcpStream);

impl WsClient {
    async fn connect(base: &str, token: &str) -> Self {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let host = base.trim_start_matches("http://");
        let mut stream = tokio::net::TcpStream::connect(host).await.unwrap();
        let request = format!(
            "GET /ws?token={token} HTTP/1.1\r\nHost: {host}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
        );
        stream.write_all(request.as_bytes()).await.unwrap();
        let head = tokio::time::timeout(WAIT, async {
            let mut head = Vec::new();
            while !head.ends_with(b"\r\n\r\n") {
                head.push(stream.read_u8().await.unwrap());
            }
            String::from_utf8(head).unwrap()
        })
        .await
        .unwrap();
        assert!(head.starts_with("HTTP/1.1 101"), "{head}");
        Self(stream)
    }

    async fn next(&mut self, wait: Duration) -> Option<Value> {
        use jait_gateway::ws::{OpCode, read_frame, write_client_frame};
        tokio::time::timeout(wait, async {
            loop {
                let frame = read_frame(&mut self.0, 1 << 20).await.unwrap()?;
                match frame.opcode {
                    OpCode::Text => return serde_json::from_str(frame.text()?).ok(),
                    OpCode::Ping => {
                        write_client_frame(&mut self.0, OpCode::Pong, &frame.payload, [1, 2, 3, 4])
                            .await
                            .unwrap()
                    }
                    OpCode::Pong => {}
                    _ => return None,
                }
            }
        })
        .await
        .ok()
        .flatten()
    }

    async fn until(&mut self, kind: &str, wait: Duration) -> Option<Value> {
        let deadline = tokio::time::Instant::now() + wait;
        while let Some(left) = deadline.checked_duration_since(tokio::time::Instant::now()) {
            let message = self.next(left).await?;
            if message["type"] == kind {
                return Some(message);
            }
        }
        None
    }
}

#[tokio::test]
async fn screen_share_routes_and_ws_broadcasts_work_through_the_binary() {
    let gateway = Gateway::spawn();
    let http = client();

    // Unauthenticated requests fail closed with 401.
    for (method, path) in [
        (reqwest::Method::GET, "/api/screen-share/state"),
        (reqwest::Method::GET, "/api/screen-share/devices"),
        (reqwest::Method::POST, "/api/screen-share/start"),
        (reqwest::Method::POST, "/api/screen-share/capture"),
        (reqwest::Method::POST, "/api/screen-share/record"),
    ] {
        let status = http
            .request(method, format!("{}{}", gateway.base, path))
            .send()
            .await
            .unwrap()
            .status();
        assert_eq!(status, 401, "{path} must require auth");
    }

    let owner = sign_in(
        &http,
        &gateway.base,
        "share-owner",
        "correct-horse-battery",
        None,
    )
    .await;
    let other = sign_in_invited(
        &http,
        &gateway.base,
        &owner,
        "share-other",
        "correct-horse-battery",
    )
    .await;
    let chat_id = owned_chat(&http, &gateway.base, &owner, &gateway.directory).await;

    let mut owner_ws = WsClient::connect(&gateway.base, &owner).await;
    let mut other_ws = WsClient::connect(&gateway.base, &other).await;
    // Drain initial connection frames.
    let _ = owner_ws.next(Duration::from_millis(150)).await;
    let _ = other_ws.next(Duration::from_millis(150)).await;

    // Initial state is empty.
    let state: Value = http
        .get(format!("{}/api/screen-share/state", gateway.base))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(state["devices"], json!([]));
    assert!(state["activeSession"].is_null());

    // Register host and viewer devices.
    jait_gateway::ws::write_client_frame(
        &mut owner_ws.0,
        jait_gateway::ws::OpCode::Text,
        br#"{"type":"subscribe","deviceId":"host-1"}"#,
        [1, 2, 3, 4],
    )
    .await
    .unwrap();
    owner_ws.until("session.created", WAIT).await.unwrap();

    for device in [
        json!({ "id": "host-1", "name": "Desktop Host", "platform": "desktop", "capabilities": ["share"] }),
        json!({ "id": "viewer-1", "name": "Desktop Viewer", "platform": "desktop", "capabilities": ["control"] }),
    ] {
        let res = http
            .post(format!(
                "{}/api/screen-share/devices/register",
                gateway.base
            ))
            .bearer_auth(&owner)
            .json(&device)
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), 200);
        let body: Value = res.json().await.unwrap();
        assert_eq!(body["ok"], true);
    }

    let devices: Value = http
        .get(format!("{}/api/screen-share/devices", gateway.base))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(devices["devices"].as_array().unwrap().len(), 2);

    // Start a chat-owned agent-initiated share (requires consent).
    let start_res = http
        .post(format!("{}/api/screen-share/start", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({
            "hostDeviceId": "host-1",
            "chatId": chat_id,
            "initiatedBy": "agent",
            "reason": "Inspect UI layout"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(start_res.status(), 200);
    let started: Value = start_res.json().await.unwrap();
    assert_eq!(started["ok"], true);
    let session_id = started["session"]["id"].as_str().unwrap().to_owned();
    assert_eq!(started["session"]["status"], "sharing");
    assert_eq!(started["session"]["pendingApproval"], true);

    // Owner WS receives state-update and start-request; other user receives neither.
    let mut update_seen = false;
    let mut start_seen = false;
    let deadline = tokio::time::Instant::now() + WAIT;
    while let Some(left) = deadline.checked_duration_since(tokio::time::Instant::now()) {
        let Some(frame) = owner_ws.next(left).await else {
            break;
        };
        match frame["type"].as_str() {
            Some("screen-share:state-update") if frame["payload"]["id"] == session_id => {
                update_seen = true;
            }
            Some("screen-share:start-request") => {
                assert_eq!(frame["payload"]["sessionId"], session_id);
                assert_eq!(frame["payload"]["hostDeviceId"], "host-1");
                start_seen = true;
            }
            _ => {}
        }
        if update_seen && start_seen {
            break;
        }
    }
    assert!(
        update_seen && start_seen,
        "owner must receive both share events"
    );
    assert!(
        other_ws
            .until("screen-share:state-update", Duration::from_millis(250))
            .await
            .is_none(),
        "other user must not receive owner's chat-scoped share updates"
    );

    // Cross-user chat lookup fails closed with 404; owner lookup succeeds.
    let cross_status = http
        .get(format!(
            "{}/api/screen-share/chat/{}",
            gateway.base, chat_id
        ))
        .bearer_auth(&other)
        .send()
        .await
        .unwrap()
        .status();
    assert_eq!(cross_status, 404);

    let chat_share: Value = http
        .get(format!(
            "{}/api/screen-share/chat/{}",
            gateway.base, chat_id
        ))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(chat_share["session"]["id"], session_id);

    // Approve the pending share.
    let approved: Value = http
        .post(format!("{}/api/screen-share/approve", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({ "sessionId": session_id, "approved": true }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(approved["ok"], true);
    assert_eq!(approved["session"]["pendingApproval"], false);

    // Join viewer.
    let joined: Value = http
        .post(format!("{}/api/screen-share/join", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({ "sessionId": session_id, "viewerDeviceId": "viewer-1" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(joined["ok"], true);
    assert_eq!(joined["session"]["viewers"].as_array().unwrap().len(), 1);

    // Handoff control to agent and verify WS broadcast.
    let handoff: Value = http
        .post(format!("{}/api/screen-share/handoff", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({
            "sessionId": session_id,
            "chatId": chat_id,
            "controlOwner": "agent"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(handoff["ok"], true);
    assert_eq!(handoff["session"]["controlOwner"], "agent");
    let handoff_frame = owner_ws
        .until("screen-share:control-handoff", WAIT)
        .await
        .expect("owner must receive screen-share:control-handoff");
    assert_eq!(handoff_frame["payload"]["sessionId"], session_id);
    assert_eq!(handoff_frame["payload"]["controlOwner"], "agent");

    // Transfer control to authorized viewer.
    let transferred: Value = http
        .post(format!(
            "{}/api/screen-share/transfer-control",
            gateway.base
        ))
        .bearer_auth(&owner)
        .json(&json!({ "sessionId": session_id, "controllerDeviceId": "viewer-1" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(transferred["ok"], true);
    assert_eq!(transferred["session"]["controllerDeviceId"], "viewer-1");

    // Leave viewer.
    let left: Value = http
        .post(format!("{}/api/screen-share/leave", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({ "sessionId": session_id, "viewerDeviceId": "viewer-1" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(left["ok"], true);
    assert_eq!(left["session"]["viewers"].as_array().unwrap().len(), 0);

    // Node's ScreenShareService returns host placeholders for capture/record.
    let capture = http
        .post(format!("{}/api/screen-share/capture", gateway.base))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap();
    assert_eq!(capture.status(), 200);
    let body = capture.json::<Value>().await.unwrap();
    assert_eq!(body["ok"], true);
    assert_eq!(body["capture"]["mimeType"], "image/png");
    assert_eq!(body["capture"]["data"], "screen-capture-placeholder");
    let record = http
        .post(format!("{}/api/screen-share/record", gateway.base))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap();
    assert_eq!(record.status(), 200);
    let body = record.json::<Value>().await.unwrap();
    assert_eq!(body["ok"], true);
    assert_eq!(body["recording"]["status"], "recording");
    assert!(body["recording"]["recordingId"].is_string(), "{body}");

    // Stop share.
    let stopped: Value = http
        .post(format!("{}/api/screen-share/stop", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({ "sessionId": session_id }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(stopped["ok"], true);
    assert_eq!(stopped["session"]["status"], "idle");

    let after_stop_status = http
        .get(format!(
            "{}/api/screen-share/chat/{}",
            gateway.base, chat_id
        ))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .status();
    assert_eq!(after_stop_status, 404);
}
