//! Black-box HTTP + WebSocket tests for `/api/screen-share/*` through the composed `jait-gateway` binary.

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::Duration,
};

use tokio_tungstenite::{connect_async, tungstenite::Message as WsMessage};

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
async fn screen_share_capture_and_record_return_reference_placeholders() {
    let gateway = Gateway::spawn();
    let http = client();
    let capture_url = format!("{}/api/screen-share/capture", gateway.base);
    let record_url = format!("{}/api/screen-share/record", gateway.base);
    for url in [&capture_url, &record_url] {
        let response = http.post(url).send().await.unwrap();
        assert_eq!(response.status(), reqwest::StatusCode::UNAUTHORIZED);
    }

    let token = sign_in(&http, &gateway.base, "capture-owner", "password123", None).await;
    // The TypeScript service returns placeholder metadata without starting a media session.
    let capture: Value = http
        .post(capture_url)
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let captured_at = capture["capture"]["capturedAt"].as_str().unwrap();
    chrono::DateTime::parse_from_rfc3339(captured_at).expect("capture timestamp");
    assert_eq!(
        capture,
        json!({
            "ok": true,
            "capture": {
                "mimeType": "image/png",
                "data": "screen-capture-placeholder",
                "capturedAt": captured_at,
            }
        })
    );

    let mut ids = Vec::new();
    for _ in 0..2 {
        let recording: Value = http
            .post(&record_url)
            .bearer_auth(&token)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        let id = recording["recording"]["recordingId"].as_str().unwrap();
        let uuid = uuid::Uuid::parse_str(id).expect("recording UUID");
        assert_eq!(uuid.get_version_num(), 4);
        assert_eq!(
            recording,
            json!({"ok": true, "recording": {"recordingId": id, "status": "recording"}})
        );
        ids.push(uuid);
    }
    assert_ne!(ids[0], ids[1]);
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

type NodeSocket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn ws_connect(base: &str, token: &str) -> NodeSocket {
    let ws_url = format!("{}/ws?token={token}", base.replacen("http://", "ws://", 1));
    let (stream, _) = connect_async(&ws_url).await.expect("connect ws");
    stream
}

async fn ws_read(stream: &mut NodeSocket) -> Value {
    tokio::time::timeout(Duration::from_secs(5), async {
        while let Some(Ok(msg)) = stream.next().await {
            if let WsMessage::Text(text) = msg {
                return serde_json::from_str::<Value>(&text).unwrap();
            }
        }
        panic!("ws closed unexpectedly");
    })
    .await
    .expect("ws read timeout")
}

async fn ws_send(stream: &mut NodeSocket, value: Value) {
    stream
        .send(WsMessage::Text(value.to_string().into()))
        .await
        .unwrap();
}

async fn share_response(request: reqwest::RequestBuilder, expected: u16) -> Value {
    let response = request.send().await.unwrap();
    let status = response.status();
    let body = response.text().await.unwrap();
    assert_eq!(status, expected, "{body}");
    serde_json::from_str(&body).unwrap()
}

async fn expect_node_stop(stopped: &mut tokio::sync::mpsc::UnboundedReceiver<String>, id: &str) {
    let received = tokio::time::timeout(WAIT, stopped.recv())
        .await
        .expect("node stop request");
    assert_eq!(received.as_deref(), Some(id));
}

#[tokio::test]
async fn screen_share_control_through_the_binary() {
    let gateway = Gateway::spawn();
    let http = client();
    let owner = sign_in(
        &http,
        &gateway.base,
        "control-owner",
        "control-owner-password",
        None,
    )
    .await;
    let other = sign_in_invited(
        &http,
        &gateway.base,
        &owner,
        "other-user",
        "other-user-password",
    )
    .await;

    let mut owner_ws = ws_connect(&gateway.base, &owner).await;
    assert_eq!(
        ws_read(&mut owner_ws).await["payload"]["authenticated"],
        true
    );

    let mut pairing_ws = ws_connect(&gateway.base, &owner).await;
    assert_eq!(
        ws_read(&mut pairing_ws).await["payload"]["authenticated"],
        true
    );
    let mut hello = json!({
        "type": "node.hello",
        "payload": {
            "id": "win-desk",
            "name": "Windows Desk",
            "platform": "windows",
            "role": "desktop",
            "appVersion": "1.0.0",
            "capabilities": {
                "tools": [
                    "computer.session", "computer.act", "computer.geometry",
                    "computer.share.capture", "computer.clipboard.read", "computer.clipboard.write"
                ],
                "screenShare": true
            },
            "pairCredential": true
        }
    });
    ws_send(&mut pairing_ws, hello.clone()).await;
    let paired = ws_read(&mut pairing_ws).await;
    assert_eq!(paired["type"], "node.credential", "{paired}");
    let credential = paired["payload"]["credential"].as_str().unwrap();
    assert_eq!(ws_read(&mut owner_ws).await["type"], "node.updated");
    assert_eq!(ws_read(&mut owner_ws).await["type"], "nodes.permissions");
    drop(pairing_ws);

    let mut node_ws = ws_connect(&gateway.base, credential).await;
    assert_eq!(
        ws_read(&mut node_ws).await["payload"]["authenticated"],
        true
    );
    hello["payload"]
        .as_object_mut()
        .unwrap()
        .remove("pairCredential");
    ws_send(&mut node_ws, hello.clone()).await;
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            let frame = ws_read(&mut owner_ws).await;
            if frame["type"] == "node.updated"
                && frame["payload"]["id"] == "win-desk"
                && frame["payload"]["capabilities"]["tools"]
                    .as_array()
                    .is_some_and(|tools| !tools.is_empty())
            {
                break;
            }
        }
    })
    .await
    .expect("paired node announced tool capabilities");

    // Grant `input` capability to win-desk
    ws_send(
        &mut owner_ws,
        json!({
            "type": "nodes.update-permissions",
            "payload": {
                "nodeId": "win-desk",
                "grants": { "input": true }
            }
        }),
    )
    .await;
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            if ws_read(&mut owner_ws).await["type"] == "nodes.permissions" {
                break;
            }
        }
    })
    .await
    .expect("node permissions updated");

    // Spawn paired-node tool.op-request responder
    let spawn_node = |mut node_ws: NodeSocket| {
        let (stopped_tx, stopped) = tokio::sync::mpsc::unbounded_channel();
        let task = tokio::spawn(async move {
            let mut clipboard = String::new();
            while let Some(Ok(msg)) = node_ws.next().await {
                let WsMessage::Text(text) = msg else {
                    continue;
                };
                let Ok(frame) = serde_json::from_str::<Value>(&text) else {
                    continue;
                };
                if frame["type"] != "tool.op-request" {
                    continue;
                }
                let payload = &frame["payload"];
                let request_id = payload["requestId"].as_str().unwrap_or("");
                let tool = payload["tool"].as_str().unwrap_or("");
                let args = &payload["args"];
                let result = match tool {
                    "computer.share.capture" => json!({
                        "ok": true,
                        "data": { "width": 1920, "height": 1080 }
                    }),
                    "computer.geometry" => json!({
                        "ok": true,
                        "data": {
                            "monitorCount": 1,
                            "originX": 0,
                            "originY": 0,
                            "width": 1920,
                            "height": 1080
                        }
                    }),
                    "computer.session" => {
                        if args["action"] == "stop" {
                            stopped_tx
                                .send(args["sessionId"].as_str().unwrap().to_owned())
                                .unwrap();
                        }
                        json!({ "ok": true, "data": { "active": args["action"] == "start" } })
                    }
                    "computer.act" => json!({ "ok": true }),
                    "computer.clipboard.write" => {
                        if let Some(t) = args["text"].as_str() {
                            clipboard = t.to_owned();
                        }
                        json!({ "ok": true })
                    }
                    "computer.clipboard.read" => {
                        json!({ "ok": true, "data": { "text": clipboard } })
                    }
                    _ => json!({ "ok": false, "error": format!("unexpected tool {tool}") }),
                };
                let _ = node_ws
                    .send(WsMessage::Text(
                        json!({
                            "type": "tool.op-response",
                            "payload": {
                                "requestId": request_id,
                                "result": result
                            }
                        })
                        .to_string()
                        .into(),
                    ))
                    .await;
            }
        });
        (stopped, task)
    };
    let (mut stopped, node_task) = spawn_node(node_ws);

    let chat_id = owned_chat(&http, &gateway.base, &owner, &gateway.directory).await;
    let post_share = |path: &str| http.post(format!("{}/api/screen-share/{path}", gateway.base));
    let start_share = || {
        post_share("start").bearer_auth(&owner).json(&json!({
            "hostDeviceId": "win-desk", "viewerDeviceIds": ["viewer-web"],
            "chatId": chat_id, "nodeId": "win-desk", "initiatedBy": "user"
        }))
    };

    for (id, name, platform, caps) in [
        (
            "win-desk",
            "Windows Host",
            "desktop",
            json!(["remote-input"]),
        ),
        ("viewer-web", "Web Viewer", "web", json!([])),
    ] {
        assert_eq!(
            http.post(format!(
                "{}/api/screen-share/devices/register",
                gateway.base
            ))
            .bearer_auth(&owner)
            .json(&json!({
                "id": id,
                "name": name,
                "platform": platform,
                "capabilities": caps
            }))
            .send()
            .await
            .unwrap()
            .status(),
            200
        );
    }

    let started = share_response(start_share(), 200).await;
    let mut share_id = started["session"]["id"].as_str().unwrap().to_owned();
    share_response(
        post_share("approve")
            .bearer_auth(&owner)
            .json(&json!({ "sessionId": share_id, "approved": true })),
        200,
    )
    .await;
    share_response(
        post_share("join")
            .bearer_auth(&owner)
            .json(&json!({ "sessionId": share_id, "viewerDeviceId": "viewer-web" })),
        200,
    )
    .await;
    for path in ["stop", "transfer-control"] {
        share_response(
            post_share(path)
                .bearer_auth(&other)
                .json(&json!({ "sessionId": share_id, "controllerDeviceId": "viewer-web" })),
            404,
        )
        .await;
    }

    let start_grant = |share_id: &str, request_id: &str, token: &str| {
        post_share("control/start").bearer_auth(token).json(&json!({
            "sessionId": share_id, "chatId": chat_id,
            "viewerDeviceId": "viewer-web", "requestId": request_id
        }))
    };
    let control = |op: &str, share_id: &str, control_id: &str, extra: Value| {
        let mut body = json!({
            "sessionId": share_id, "chatId": chat_id,
            "viewerDeviceId": "viewer-web", "controlId": control_id
        });
        body.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        post_share(&format!("control/{op}"))
            .bearer_auth(&owner)
            .json(&body)
    };
    share_response(start_grant(&share_id, "foreign", &other), 404).await;
    let grant = share_response(start_grant(&share_id, "owner", &owner), 200).await;
    assert_eq!(grant["ok"], true);
    assert!(grant["expiresAt"].is_string());
    let control_id = grant["controlId"].as_str().unwrap();
    let click = json!({ "input": { "action": "click", "x": 0.5, "y": 0.5, "button": "left" } });
    share_response(control("act", &share_id, control_id, click.clone()), 200).await;
    share_response(
        control(
            "clipboard-write",
            &share_id,
            control_id,
            json!({"text": "hello-clipboard"}),
        ),
        200,
    )
    .await;
    let read = share_response(
        control("clipboard-read", &share_id, control_id, json!({})),
        200,
    )
    .await;
    assert_eq!(read["text"], "hello-clipboard");
    share_response(control("stop", &share_id, control_id, json!({})), 200).await;
    expect_node_stop(&mut stopped, control_id).await;

    share_response(
        post_share("control/cancel")
            .bearer_auth(&owner)
            .json(&json!({
                "sessionId": share_id, "chatId": chat_id,
                "viewerDeviceId": "viewer-web", "requestId": "cancelled"
            })),
        200,
    )
    .await;
    share_response(start_grant(&share_id, "cancelled", &owner), 409).await;

    for path in ["leave", "handoff", "start", "stop"] {
        let grant = share_response(start_grant(&share_id, path, &owner), 200).await;
        let control_id = grant["controlId"].as_str().unwrap();
        let request = match path {
            "start" => start_share(),
            _ => post_share(path).bearer_auth(&owner).json(&json!({
                "sessionId": share_id, "viewerDeviceId": "viewer-web",
                "chatId": chat_id, "controlOwner": "agent"
            })),
        };
        let changed = share_response(request, 200).await;
        expect_node_stop(&mut stopped, control_id).await;
        share_response(control("act", &share_id, control_id, click.clone()), 409).await;
        match path {
            "leave" => {
                share_response(
                    post_share("join")
                        .bearer_auth(&owner)
                        .json(&json!({ "sessionId": share_id, "viewerDeviceId": "viewer-web" })),
                    200,
                )
                .await;
            }
            "handoff" => {
                share_response(post_share("handoff").bearer_auth(&owner)
                    .json(&json!({ "sessionId": share_id, "chatId": chat_id, "controlOwner": "user" })), 200).await;
            }
            "start" => {
                let replacement = changed["session"]["id"].as_str().unwrap();
                assert_ne!(replacement, share_id);
                share_id = replacement.to_owned();
                share_response(
                    post_share("approve")
                        .bearer_auth(&owner)
                        .json(&json!({ "sessionId": share_id, "approved": true })),
                    200,
                )
                .await;
                share_response(
                    post_share("join")
                        .bearer_auth(&owner)
                        .json(&json!({ "sessionId": share_id, "viewerDeviceId": "viewer-web" })),
                    200,
                )
                .await;
            }
            _ => assert_eq!(changed["session"]["status"], "idle"),
        }
    }
    let replacement = share_response(start_share(), 200).await;
    let share_id = replacement["session"]["id"].as_str().unwrap();
    share_response(
        post_share("approve")
            .bearer_auth(&owner)
            .json(&json!({"sessionId": share_id, "approved": true})),
        200,
    )
    .await;
    share_response(
        post_share("join")
            .bearer_auth(&owner)
            .json(&json!({"sessionId": share_id, "viewerDeviceId": "viewer-web"})),
        200,
    )
    .await;
    let grant = share_response(start_grant(share_id, "host-stop", &owner), 200).await;
    let control_id = grant["controlId"].as_str().unwrap();
    ws_send(
        &mut owner_ws,
        json!({"type": "subscribe", "deviceId": "win-desk"}),
    )
    .await;
    ws_send(
        &mut owner_ws,
        json!({
            "type": "screen-share:stop-request", "payload": {"sessionId": share_id}
        }),
    )
    .await;
    expect_node_stop(&mut stopped, control_id).await;
    share_response(control("act", share_id, control_id, click.clone()), 409).await;

    let replacement = share_response(start_share(), 200).await;
    let share_id = replacement["session"]["id"].as_str().unwrap();
    share_response(
        post_share("approve")
            .bearer_auth(&owner)
            .json(&json!({"sessionId": share_id, "approved": true})),
        200,
    )
    .await;
    share_response(
        post_share("join")
            .bearer_auth(&owner)
            .json(&json!({"sessionId": share_id, "viewerDeviceId": "viewer-web"})),
        200,
    )
    .await;
    let grant = share_response(start_grant(share_id, "disconnect", &owner), 200).await;
    let disconnected = grant["controlId"].as_str().unwrap();
    node_task.abort();
    assert!(node_task.await.unwrap_err().is_cancelled());
    tokio::time::timeout(WAIT, async {
        loop {
            let frame = ws_read(&mut owner_ws).await;
            if frame["type"] == "node.disconnected" && frame["payload"]["nodeId"] == "win-desk" {
                break;
            }
        }
    })
    .await
    .expect("node disconnected");
    let mut node_ws = ws_connect(&gateway.base, credential).await;
    assert_eq!(
        ws_read(&mut node_ws).await["payload"]["authenticated"],
        true
    );
    ws_send(&mut node_ws, hello).await;
    tokio::time::timeout(WAIT, async {
        loop {
            let frame = ws_read(&mut owner_ws).await;
            if frame["type"] == "node.updated" && frame["payload"]["id"] == "win-desk" {
                break;
            }
        }
    })
    .await
    .expect("node reconnected");
    let (_stopped, node_task) = spawn_node(node_ws);
    share_response(control("act", share_id, disconnected, click), 409).await;
    let grant = share_response(start_grant(share_id, "reconnected", &owner), 200).await;
    assert_ne!(grant["controlId"], disconnected);
    node_task.abort();
}
