//! Black-box WebSocket tests through the composed `jait-gateway` binary for:
//! - `browser.updated`, `ui.command`, `architecture.render-result`
//! - Paired-node `terminal.op-request`, `terminal.op-response`, `terminal.output`, `terminal.exit`
//! - Paired-node `tool.op-request`, `tool.op-output`, `tool.op-response`, `tool.background-complete`
//! - Paired-node `provider.op-request`, `provider.op-response`, `provider.event`

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::Duration,
};
use tokio::net::TcpStream;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async, tungstenite::Message};

type WsStream = WebSocketStream<MaybeTlsStream<TcpStream>>;

struct Gateway {
    child: Child,
    directory: PathBuf,
    db_path: PathBuf,
    base: String,
}

impl Gateway {
    fn start() -> Self {
        let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/disposable")
            .join(format!("binary-ws-remote-ops-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        let directory = directory.canonicalize().unwrap();
        let db_path = directory.join("gateway.sqlite");
        let mut child = Command::new(env!("CARGO_BIN_EXE_jait-gateway"))
            .env_clear()
            .env("HOME", &directory)
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("JAIT_RUST_APPLICATION", "1")
            .env("JAIT_RUST_PORT", "0")
            .env("JAIT_RUST_PROJECT_ROOT", &directory)
            .env("JAIT_RUST_DB", &db_path)
            .env("JWT_SECRET", "binary-ws-remote-ops-secret")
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
            db_path,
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

async fn ws_connect(base: &str, token: Option<&str>) -> WsStream {
    let ws_base = base.replacen("http://", "ws://", 1);
    let url = match token {
        Some(t) => format!("{ws_base}/ws?token={t}"),
        None => format!("{ws_base}/ws"),
    };
    let (stream, _) = connect_async(url).await.unwrap();
    stream
}

async fn ws_send(stream: &mut WsStream, value: Value) {
    stream
        .send(Message::Text(value.to_string().into()))
        .await
        .unwrap();
}

async fn ws_recv_json(stream: &mut WsStream) -> Value {
    tokio::time::timeout(Duration::from_secs(10), async {
        while let Some(msg) = stream.next().await {
            if let Ok(Message::Text(text)) = msg {
                return serde_json::from_str::<Value>(&text).unwrap();
            }
        }
        panic!("websocket closed before message");
    })
    .await
    .expect("timed out waiting for ws json")
}

async fn ws_wait_type(stream: &mut WsStream, expected: &str) -> Value {
    let mut seen = Vec::new();
    let res = tokio::time::timeout(Duration::from_secs(5), async {
        while let Some(msg) = stream.next().await {
            if let Ok(Message::Text(text)) = msg {
                let parsed = serde_json::from_str::<Value>(&text).unwrap();
                if parsed["type"].as_str() == Some(expected) {
                    return parsed;
                }
                seen.push(parsed);
            }
        }
        panic!("websocket closed before {expected}; seen={seen:?}");
    })
    .await;
    res.unwrap_or_else(|_| panic!("timed out waiting for ws frame type {expected}; seen={seen:?}"))
}

async fn register_owner_and_foreign(
    http: &reqwest::Client,
    base: &str,
) -> (String, String, String) {
    let owner: Value = http
        .post(format!("{base}/api/auth/register"))
        .json(&json!({"username": "owner", "password": "StrongPass123!"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let owner_token = owner["access_token"].as_str().unwrap().to_owned();
    let owner_id = owner["user"]["id"].as_str().unwrap().to_owned();

    let inv: Value = http
        .post(format!("{base}/api/auth/invitations"))
        .bearer_auth(&owner_token)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let foreign: Value = http
        .post(format!("{base}/api/auth/register"))
        .json(&json!({
            "username": "foreign",
            "password": "StrongPass123!",
            "invitation": inv["invitation"]
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let foreign_token = foreign["access_token"].as_str().unwrap().to_owned();
    (owner_token, owner_id, foreign_token)
}

#[tokio::test(flavor = "multi_thread")]
async fn ws_browser_snapshot_ui_command_and_architecture_render_result_through_the_binary() {
    let gw = Gateway::start();
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap();
    let (owner_token, _owner_id, foreign_token) = register_owner_and_foreign(&http, &gw.base).await;

    let mut owner_ws = ws_connect(&gw.base, Some(&owner_token)).await;
    assert_eq!(
        ws_recv_json(&mut owner_ws).await["payload"]["authenticated"],
        true
    );
    let mut foreign_ws = ws_connect(&gw.base, Some(&foreign_token)).await;
    assert_eq!(
        ws_recv_json(&mut foreign_ws).await["payload"]["authenticated"],
        true
    );

    // 1. resource.subscribe root:/browser emits `browser.updated`.
    ws_send(
        &mut owner_ws,
        json!({"type": "resource.subscribe", "payload": {"resource": "root:/browser"}}),
    )
    .await;
    let browser_updated = ws_wait_type(&mut owner_ws, "browser.updated").await;
    assert!(browser_updated["payload"]["sessions"].is_array());

    // 2. PUT /api/architecture emits owner-scoped `ui.command`.
    let arch_project = gw.directory.join("arch-project");
    std::fs::create_dir_all(&arch_project).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&arch_project, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let res = http
        .put(format!("{}/api/architecture", gw.base))
        .bearer_auth(&owner_token)
        .json(&json!({
            "projectRoot": arch_project.to_string_lossy(),
            "diagram": "graph TD\n  A --> B"
        }))
        .send()
        .await
        .unwrap();
    let status = res.status().as_u16();
    let body_text = res.text().await.unwrap();
    assert_eq!(status, 200, "PUT /api/architecture failed: {body_text}");
    let ui_cmd = ws_wait_type(&mut owner_ws, "ui.command").await;
    assert_eq!(ui_cmd["payload"]["command"], "open-architecture");
    let req_id = ui_cmd["payload"]["args"]["requestId"]
        .as_str()
        .unwrap()
        .to_owned();

    // Foreign user must not receive owner's ui.command.
    assert!(
        tokio::time::timeout(Duration::from_millis(250), foreign_ws.next())
            .await
            .is_err(),
        "foreign client should not receive owner's ui.command"
    );

    // 3. Client sends `architecture.render-result` without error.
    ws_send(
        &mut owner_ws,
        json!({
            "type": "architecture.render-result",
            "payload": { "requestId": req_id, "ok": true }
        }),
    )
    .await;
    ws_send(
        &mut owner_ws,
        json!({"type": "resource.subscribe", "payload": {"resource": "root:/browser"}}),
    )
    .await;
    let follow_up = ws_wait_type(&mut owner_ws, "browser.updated").await;
    assert_eq!(follow_up["type"], "browser.updated");
}

#[tokio::test(flavor = "multi_thread")]
async fn ws_paired_node_terminal_tool_and_provider_ops_relay_through_the_binary() {
    let gw = Gateway::start();
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap();
    let (owner_token, owner_id, foreign_token) = register_owner_and_foreign(&http, &gw.base).await;

    // Pair `remote-node-1` owned by `owner`.
    let mut issuer = ws_connect(&gw.base, Some(&owner_token)).await;
    assert_eq!(
        ws_recv_json(&mut issuer).await["payload"]["authenticated"],
        true
    );
    ws_send(
        &mut issuer,
        json!({
            "type": "node.hello",
            "payload": {
                "id": "remote-node-1",
                "name": "Remote Node 1",
                "platform": "linux",
                "role": "remote",
                "pairCredential": true
            }
        }),
    )
    .await;
    let paired_resp = ws_wait_type(&mut issuer, "node.credential").await;
    let node_cred = paired_resp["payload"]["credential"]
        .as_str()
        .unwrap()
        .to_owned();
    drop(issuer);

    // Connect paired node with its node credential and register it live.
    let mut paired_ws = ws_connect(&gw.base, Some(&node_cred)).await;
    assert_eq!(
        ws_recv_json(&mut paired_ws).await["payload"]["authenticated"],
        true
    );
    ws_send(
        &mut paired_ws,
        json!({
            "type": "node.hello",
            "payload": {
                "id": "remote-node-1",
                "name": "Remote Node 1",
                "platform": "linux",
                "role": "remote",
                "capabilities": { "surfaces": ["terminal", "filesystem"], "providers": ["claude"] }
            }
        }),
    )
    .await;
    ws_send(
        &mut paired_ws,
        json!({
            "type": "fs.register-node",
            "payload": {
                "id": "remote-node-1",
                "name": "Remote Node 1",
                "platform": "linux",
                "providers": ["claude"],
                "confirmRegistration": true
            }
        }),
    )
    .await;
    let _ = ws_wait_type(&mut paired_ws, "node.registration").await;

    {
        let conn = rusqlite::Connection::open(&gw.db_path).unwrap();
        conn.execute(
            "INSERT INTO provider_accounts (id, user_id, provider_type, node_id, label, created_at, updated_at)
             VALUES ('remote-codex', ?1, 'codex', 'remote-node-1', 'Remote Codex', '2026-01-01', '2026-01-01')",
            [&owner_id],
        )
        .unwrap();
    }
    let update_url = format!("{}/api/providers/remote-codex/update", gw.base);
    for (token, expected) in [("", 401), (&foreign_token, 404), (&owner_token, 403)] {
        let mut request = http.post(&update_url);
        if !token.is_empty() {
            request = request.bearer_auth(token);
        }
        assert_eq!(request.send().await.unwrap().status().as_u16(), expected);
    }

    // Connect owner browser WS and grant terminal, filesystem, and agent permissions.
    let mut owner_ws = ws_connect(&gw.base, Some(&owner_token)).await;
    assert_eq!(
        ws_recv_json(&mut owner_ws).await["payload"]["authenticated"],
        true
    );
    let mut foreign_ws = ws_connect(&gw.base, Some(&foreign_token)).await;
    assert_eq!(
        ws_recv_json(&mut foreign_ws).await["payload"]["authenticated"],
        true
    );

    ws_send(
        &mut owner_ws,
        json!({
            "type": "nodes.update-permissions",
            "payload": {
                "nodeId": "remote-node-1",
                "grants": {
                    "terminal": true,
                    "filesystem": true,
                    "agent": true
                }
            }
        }),
    )
    .await;
    let _ = ws_wait_type(&mut owner_ws, "nodes.permissions").await;

    let update_request = tokio::spawn(http.post(update_url).bearer_auth(&owner_token).send());
    let update = ws_wait_type(&mut paired_ws, "provider.op-request").await;
    assert_eq!(update["payload"]["op"], "update");
    assert_eq!(update["payload"]["providerId"], "remote-codex");
    assert_eq!(update["payload"]["providerType"], "codex");
    let result = json!({
        "ok": true,
        "message": "Updated Codex to 1.2.3",
        "currentVersion": "1.2.3",
        "latestVersion": "1.2.3",
        "updateAvailable": false,
        "checkedAt": "2026-01-01T00:00:00.000Z",
    });
    ws_send(
        &mut paired_ws,
        json!({
            "type": "provider.op-response",
            "payload": {"requestId": update["payload"]["requestId"], "result": result}
        }),
    )
    .await;
    let response = update_request.await.unwrap().unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.json::<Value>().await.unwrap(), result);

    // Create an owned session for tool & thread calls.
    let session_resp: Value = http
        .post(format!("{}/api/sessions", gw.base))
        .bearer_auth(&owner_token)
        .json(&json!({"name": "Remote Ops Session"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let session_id = session_resp["id"].as_str().unwrap().to_owned();

    // 1. Remote terminal op: POST /api/terminals -> terminal.op-request -> terminal.op-response.
    let http_term = http.clone();
    let base_term = gw.base.clone();
    let tok_term = owner_token.clone();
    let term_req = tokio::spawn(async move {
        http_term
            .post(format!("{base_term}/api/terminals"))
            .bearer_auth(&tok_term)
            .json(&json!({
                "nodeId": "remote-node-1",
                "cols": 100,
                "rows": 30
            }))
            .send()
            .await
            .unwrap()
    });
    let op_req = ws_wait_type(&mut paired_ws, "terminal.op-request").await;
    assert_eq!(op_req["payload"]["op"], "create");
    let req_id = op_req["payload"]["requestId"].as_str().unwrap().to_owned();
    ws_send(
        &mut paired_ws,
        json!({
            "type": "terminal.op-response",
            "payload": {
                "requestId": req_id,
                "result": { "terminalId": "remote-term-42" }
            }
        }),
    )
    .await;
    let term_res = term_req.await.unwrap();
    assert_eq!(term_res.status().as_u16(), 201);
    let term_body: Value = term_res.json().await.unwrap();
    assert_eq!(term_body["id"], "remote-term-42");

    // 2. Paired node pushes terminal.output and terminal.exit -> owner WS receives both, foreign does not.
    ws_send(
        &mut paired_ws,
        json!({
            "type": "terminal.output",
            "payload": { "terminalId": "remote-term-42", "data": "hello-remote\r\n" }
        }),
    )
    .await;
    let term_out = ws_wait_type(&mut owner_ws, "terminal.output").await;
    assert_eq!(term_out["payload"]["terminalId"], "remote-term-42");
    assert_eq!(term_out["payload"]["data"], "hello-remote\r\n");

    ws_send(
        &mut paired_ws,
        json!({
            "type": "terminal.exit",
            "payload": { "terminalId": "remote-term-42", "exitCode": 0, "signal": null }
        }),
    )
    .await;
    let term_exit = ws_wait_type(&mut owner_ws, "terminal.exit").await;
    assert_eq!(term_exit["payload"]["terminalId"], "remote-term-42");
    assert_eq!(term_exit["payload"]["exitCode"], 0);

    // 3. Remote tool op: POST /api/tools/execute -> tool.op-request -> tool.op-output -> tool.op-response.
    let http_tool = http.clone();
    let base_tool = gw.base.clone();
    let tok_tool = owner_token.clone();
    let sid_tool = session_id.clone();
    let tool_req = tokio::spawn(async move {
        http_tool
            .post(format!("{base_tool}/api/tools/execute"))
            .bearer_auth(&tok_tool)
            .json(&json!({
                "nodeId": "remote-node-1",
                "sessionId": sid_tool,
                "tool": "terminal.run",
                "input": { "command": "echo ok" }
            }))
            .send()
            .await
            .unwrap()
    });
    let tool_op = ws_wait_type(&mut paired_ws, "tool.op-request").await;
    assert_eq!(tool_op["payload"]["tool"], "terminal.run");
    let tool_req_id = tool_op["payload"]["requestId"].as_str().unwrap().to_owned();
    ws_send(
        &mut paired_ws,
        json!({
            "type": "tool.op-output",
            "payload": { "requestId": tool_req_id, "chunk": "ok\n" }
        }),
    )
    .await;
    let tool_chunk = ws_wait_type(&mut owner_ws, "tool.output").await;
    assert_eq!(tool_chunk["payload"]["chunk"], "ok\n");
    ws_send(
        &mut paired_ws,
        json!({
            "type": "tool.op-response",
            "payload": {
                "requestId": tool_req_id,
                "result": { "exitCode": 0, "output": "ok\n" }
            }
        }),
    )
    .await;
    let tool_res = tool_req.await.unwrap();
    assert_eq!(tool_res.status().as_u16(), 200);
    let tool_body: Value = tool_res.json().await.unwrap();
    assert_eq!(tool_body["ok"], true);
    assert_eq!(tool_body["result"]["output"], "ok\n");

    // 4. Paired node pushes tool.background-complete -> owner WS receives completion.
    ws_send(
        &mut paired_ws,
        json!({
            "type": "tool.background-complete",
            "payload": {
                "backgroundId": "bg-job-9",
                "sessionId": session_id,
                "exitCode": 0,
                "output": "background done"
            }
        }),
    )
    .await;
    let bg_done = ws_wait_type(&mut owner_ws, "tool.result").await;
    assert_eq!(bg_done["payload"]["backgroundId"], "bg-job-9");
    assert_eq!(bg_done["payload"]["output"], "background done");

    // 5. Remote provider op: seed owned remote thread, POST /api/threads/:id/turns ->
    //    provider.op-request -> provider.event -> provider.op-response.
    let thread_id = "remote-thread-1";
    {
        let conn = rusqlite::Connection::open(&gw.db_path).unwrap();
        let now = "2026-12-06T10:00:00Z";
        conn.execute(
            "INSERT INTO agent_threads (id, user_id, title, provider_id, session_id, status, execution_node_id, created_at, updated_at)
             VALUES (?1, ?2, 'Remote Thread', 'claude', ?3, 'idle', 'remote-node-1', ?4, ?4)",
            rusqlite::params![thread_id, &owner_id, &session_id, now],
        )
        .unwrap();
    }
    let http_prov = http.clone();
    let base_prov = gw.base.clone();
    let tok_prov = owner_token.clone();
    let prov_req = tokio::spawn(async move {
        http_prov
            .post(format!("{base_prov}/api/threads/{thread_id}/send"))
            .bearer_auth(&tok_prov)
            .json(&json!({ "message": "hello remote provider" }))
            .send()
            .await
            .unwrap()
    });
    let prov_op = ws_wait_type(&mut paired_ws, "provider.op-request").await;
    assert_eq!(prov_op["payload"]["op"], "send-turn");
    let prov_req_id = prov_op["payload"]["requestId"].as_str().unwrap().to_owned();
    let foreign_session: Value = http
        .post(format!("{}/api/sessions", gw.base))
        .bearer_auth(&foreign_token)
        .json(&json!({"name": "Foreign Provider Session"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    ws_send(
        &mut paired_ws,
        json!({
            "type": "provider.event",
            "payload": {
                "sessionId": foreign_session["id"].as_str().unwrap(),
                "event": { "type": "token", "text": "foreign-session-injection" }
            }
        }),
    )
    .await;
    ws_send(
        &mut paired_ws,
        json!({
            "type": "provider.event",
            "payload": {
                "sessionId": session_id,
                "event": { "type": "token", "text": "remote-reply" }
            }
        }),
    )
    .await;
    let prov_evt = ws_wait_type(&mut owner_ws, "session.event").await;
    assert_eq!(prov_evt["payload"]["event"]["text"], "remote-reply");
    ws_send(
        &mut paired_ws,
        json!({
            "type": "provider.op-response",
            "payload": {
                "requestId": prov_req_id,
                "result": { "turnId": "remote-turn-1" }
            }
        }),
    )
    .await;
    let prov_res = prov_req.await.unwrap();
    assert_eq!(prov_res.status().as_u16(), 200);
    let prov_body: Value = prov_res.json().await.unwrap();
    assert_eq!(prov_body["ok"], true);
    assert_eq!(prov_body["remote"], true);
    assert_eq!(prov_body["result"]["turnId"], "remote-turn-1");

    ws_send(
        &mut owner_ws,
        json!({
            "type": "nodes.update-permissions",
            "payload": { "nodeId": "remote-node-1", "grants": { "agent": false } }
        }),
    )
    .await;
    ws_wait_type(&mut owner_ws, "nodes.permissions").await;
    ws_send(
        &mut paired_ws,
        json!({
            "type": "provider.event",
            "payload": {
                "sessionId": session_id,
                "event": { "type": "token", "text": "revoked-agent-injection" }
            }
        }),
    )
    .await;
    ws_send(
        &mut paired_ws,
        json!({
            "type": "terminal.output",
            "payload": { "terminalId": "provider-event-barrier", "data": "drained" }
        }),
    )
    .await;
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let frame = ws_recv_json(&mut owner_ws).await;
            assert_ne!(
                frame["type"], "session.event",
                "relayed revoked provider event: {frame}"
            );
            if frame["type"] == "terminal.output"
                && frame["payload"]["terminalId"] == "provider-event-barrier"
            {
                break;
            }
        }
    })
    .await
    .expect("paired-node event stream did not drain");

    // Drain any unrelated initial node events on foreign_ws and verify none of owner's private relay frames leaked.
    while let Ok(Some(Ok(Message::Text(text)))) =
        tokio::time::timeout(Duration::from_millis(200), foreign_ws.next()).await
    {
        let frame: Value = serde_json::from_str(&text).unwrap();
        let kind = frame["type"].as_str().unwrap_or("");
        assert!(
            !matches!(
                kind,
                "terminal.output"
                    | "terminal.exit"
                    | "tool.output"
                    | "tool.result"
                    | "session.event"
            ),
            "private remote node frame leaked to foreign client: {frame}"
        );
    }
}

async fn pair_cli_peer(base: &str, owner: &str, id: &str) -> (WsStream, String) {
    let mut issuer = ws_connect(base, Some(owner)).await;
    assert_eq!(
        ws_recv_json(&mut issuer).await["payload"]["authenticated"],
        true
    );
    ws_send(
        &mut issuer,
        json!({"type":"node.hello","payload":{
            "id":id,"name":id,"platform":"linux","role":"remote","pairCredential":true
        }}),
    )
    .await;
    let credential = ws_wait_type(&mut issuer, "node.credential").await["payload"]["credential"]
        .as_str()
        .unwrap()
        .to_owned();
    (connect_cli_peer(base, &credential, id).await, credential)
}

async fn connect_cli_peer(base: &str, credential: &str, id: &str) -> WsStream {
    let mut peer = ws_connect(base, Some(credential)).await;
    assert_eq!(
        ws_recv_json(&mut peer).await["payload"]["authenticated"],
        true
    );
    ws_send(
        &mut peer,
        json!({"type":"node.hello","payload":{
            "id":id,"name":id,"platform":"linux","role":"remote",
            "capabilities":{"surfaces":["filesystem"],"providers":["codex"]}
        }}),
    )
    .await;
    ws_send(
        &mut peer,
        json!({"type":"fs.register-node","payload":{
            "id":id,"name":id,"platform":"linux","providers":["codex"],"confirmRegistration":true
        }}),
    )
    .await;
    ws_wait_type(&mut peer, "node.registration").await;
    peer
}

async fn cli_grant(browser: &mut WsStream, node: &str, granted: bool) {
    ws_send(
        browser,
        json!({"type":"nodes.update-permissions","payload":{
            "nodeId":node,"grants":{"agent":granted}
        }}),
    )
    .await;
    ws_wait_type(browser, "nodes.permissions").await;
}

async fn cli_response(peer: &mut WsStream, request: &Value, result: Value) {
    ws_send(
        peer,
        json!({"type":"provider.op-response","payload":{
            "requestId":request["payload"]["requestId"],"result":result
        }}),
    )
    .await;
}

async fn cli_event(peer: &mut WsStream, adapter_id: &Value, event: Value) {
    ws_send(
        peer,
        json!({"type":"provider.event","payload":{"sessionId":adapter_id,"event":event}}),
    )
    .await;
}

// The gateway reads frames serially on this connection before acknowledging the ping.
async fn assert_peer_processed_frames(peer: &mut WsStream) {
    let barrier = b"provider-peer-barrier".as_slice();
    peer.send(Message::Ping(barrier.into())).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while let Some(frame) = peer.next().await {
            if matches!(frame.unwrap(), Message::Pong(payload) if &payload[..] == barrier) {
                return;
            }
        }
        panic!("provider peer disconnected before its pong");
    })
    .await
    .expect("provider peer did not acknowledge the ping");
}

#[tokio::test(flavor = "multi_thread")]
async fn personal_chat_streams_only_the_selected_paired_cli_peer_through_the_binary() {
    let gw = Gateway::start();
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap();
    let (owner, owner_id, foreign) = register_owner_and_foreign(&http, &gw.base).await;
    let (mut selected, credential) = pair_cli_peer(&gw.base, &owner, "chat-device").await;
    let (mut other, _) = pair_cli_peer(&gw.base, &owner, "other-chat-device").await;
    let (_foreign_peer, _) = pair_cli_peer(&gw.base, &foreign, "foreign-chat-device").await;
    let mut browser = ws_connect(&gw.base, Some(&owner)).await;
    assert_eq!(
        ws_recv_json(&mut browser).await["payload"]["authenticated"],
        true
    );
    cli_grant(&mut browser, "chat-device", true).await;
    cli_grant(&mut browser, "other-chat-device", true).await;
    {
        let conn = rusqlite::Connection::open(&gw.db_path).unwrap();
        conn.execute(
            "INSERT INTO provider_accounts (id, user_id, provider_type, node_id, label, created_at, updated_at)
             VALUES ('chat-account', ?1, 'codex', 'chat-device', 'Chat account', '2026-01-01', '2026-01-01')",
            [&owner_id],
        ).unwrap();
    }
    let create = http
        .post(format!("{}/api/sessions", gw.base))
        .bearer_auth(&owner);
    let chat = http
        .post(format!("{}/api/chat", gw.base))
        .bearer_auth(&owner);
    let session: Value = create
        .try_clone()
        .unwrap()
        .json(&json!({"name":"Remote CLI"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let session_id = &session["id"];
    let session_id = session_id.as_str().expect("created session ID");
    let select = http
        .patch(format!("{}/api/sessions/{session_id}", gw.base))
        .bearer_auth(&owner);
    let response = select
        .try_clone()
        .unwrap()
        .json(&json!({"nodeId":"foreign-chat-device"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 403);
    select
        .try_clone()
        .unwrap()
        .json(&json!({"nodeId":"other-chat-device"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let request = json!({"sessionId":session_id,"content":"hello remote","provider":"chat-account","runtimeMode":"supervised"});
    let response = chat
        .try_clone()
        .unwrap()
        .json(&request)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 409);
    assert_eq!(
        response.json::<Value>().await.unwrap()["error"],
        "PROVIDER_UNAVAILABLE"
    );
    let selection = select
        .json(&json!({"nodeId":"chat-device"}))
        .send()
        .await
        .unwrap();
    assert!(
        selection.status().is_success(),
        "{}",
        selection.text().await.unwrap()
    );
    let turn = tokio::spawn(chat.try_clone().unwrap().json(&request).send());
    let start = ws_wait_type(&mut selected, "provider.op-request").await;
    assert_eq!(start["payload"]["op"], "start-session");
    assert_eq!(start["payload"]["providerType"], "codex");
    assert_eq!(start["payload"]["providerId"], "chat-account");
    assert_eq!(start["payload"]["mode"], "supervised");
    assert_eq!(start["payload"]["workingDirectory"], ".");
    let adapter_id = &start["payload"]["sessionId"];
    assert_ne!(adapter_id.as_str(), Some(session_id));
    cli_response(
        &mut selected,
        &start,
        json!({"providerThreadId":"provider-thread"}),
    )
    .await;
    let send = ws_wait_type(&mut selected, "provider.op-request").await;
    assert_eq!(send["payload"]["op"], "send-turn");
    assert_eq!(send["payload"]["sessionId"], *adapter_id);
    assert_eq!(send["payload"]["providerThreadId"], "provider-thread");
    assert_eq!(send["payload"]["message"], "hello remote");
    cli_event(
        &mut other,
        adapter_id,
        json!({"type":"token","content":"wrong device"}),
    )
    .await;
    cli_event(
        &mut other,
        adapter_id,
        json!({"type":"provider.turn-completed"}),
    )
    .await;
    assert_peer_processed_frames(&mut other).await;
    cli_event(
        &mut selected,
        adapter_id,
        json!({"type":"token","content":"remote answer"}),
    )
    .await;
    cli_event(
        &mut selected,
        adapter_id,
        json!({"type":"provider.turn-completed"}),
    )
    .await;
    cli_response(&mut selected, &send, json!({})).await;
    let response = turn
        .await
        .unwrap()
        .unwrap()
        .error_for_status()
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(
        response.contains("remote answer") && response.contains("\"type\":\"done\""),
        "{response}"
    );
    assert!(!response.contains("wrong device"), "{response}");
    let stop = ws_wait_type(&mut selected, "provider.op-request").await;
    assert_eq!(stop["payload"]["op"], "stop-session");
    assert_eq!(stop["payload"]["sessionId"], *adapter_id);
    cli_response(&mut selected, &stop, json!({"stopped":true})).await;

    let cancel = http
        .post(format!("{}/api/sessions/{session_id}/cancel", gw.base))
        .bearer_auth(&owner)
        .json(&json!({}));
    for after_ack in [false, true] {
        let cancelled = tokio::spawn(chat.try_clone().unwrap().json(&request).send());
        let start = ws_wait_type(&mut selected, "provider.op-request").await;
        assert_eq!(start["payload"]["op"], "start-session");
        if after_ack {
            cli_response(&mut selected, &start, json!({})).await;
            let send = ws_wait_type(&mut selected, "provider.op-request").await;
            assert_eq!(send["payload"]["op"], "send-turn");
            cli_response(&mut selected, &send, json!({})).await;
            assert_peer_processed_frames(&mut selected).await;
        }

        let response = cancel.try_clone().unwrap().send().await.unwrap();
        assert_eq!(response.json::<Value>().await.unwrap()["cancelled"], true);
        let response = cancelled.await.unwrap().unwrap().text().await.unwrap();
        assert!(response.contains("\"cancelled\":true"), "{response}");
        if !after_ack {
            cli_response(&mut selected, &start, json!({})).await;
        }
        let stop = ws_wait_type(&mut selected, "provider.op-request").await;
        assert_eq!(stop["payload"]["op"], "stop-session");
        assert_eq!(stop["payload"]["sessionId"], start["payload"]["sessionId"]);
        cli_response(&mut selected, &stop, json!({"stopped":true})).await;
    }

    let replaced = tokio::spawn(chat.try_clone().unwrap().json(&request).send());
    let start = ws_wait_type(&mut selected, "provider.op-request").await;
    assert_eq!(start["payload"]["op"], "start-session");
    cli_response(&mut selected, &start, json!({})).await;
    let send = ws_wait_type(&mut selected, "provider.op-request").await;
    cli_response(&mut selected, &send, json!({})).await;
    assert_peer_processed_frames(&mut selected).await;
    let mut replacement = connect_cli_peer(&gw.base, &credential, "chat-device").await;
    cli_event(
        &mut replacement,
        &start["payload"]["sessionId"],
        json!({"type":"token","content":"after reconnect"}),
    )
    .await;
    let response = replaced.await.unwrap().unwrap().text().await.unwrap();
    assert!(response.contains("\"type\":\"error\""), "{response}");
    assert!(!response.contains("after reconnect"), "{response}");

    let blocked = tokio::spawn(chat.try_clone().unwrap().json(&request).send());
    let mut selected = replacement;
    let start = ws_wait_type(&mut selected, "provider.op-request").await;
    cli_response(
        &mut selected,
        &start,
        json!({"providerThreadId":"provider-thread-2"}),
    )
    .await;
    let send = ws_wait_type(&mut selected, "provider.op-request").await;
    assert_eq!(send["payload"]["op"], "send-turn");
    cli_response(&mut selected, &send, json!({})).await;
    assert_peer_processed_frames(&mut selected).await;
    cli_grant(&mut browser, "chat-device", false).await;
    cli_event(
        &mut selected,
        &start["payload"]["sessionId"],
        json!({"type":"token","content":"after revoke"}),
    )
    .await;
    let response = blocked.await.unwrap().unwrap().text().await.unwrap();
    assert!(response.contains("\"type\":\"error\""), "{response}");
    assert!(!response.contains("after revoke"), "{response}");
    let response = chat.json(&request).send().await.unwrap();
    assert_eq!(response.status().as_u16(), 403);
}
