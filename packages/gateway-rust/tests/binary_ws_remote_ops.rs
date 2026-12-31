//! Black-box WebSocket tests through the composed `jait-gateway` binary for:
//! - `browser.updated`, `ui.command`, `architecture.render-result`
//! - Paired-node `terminal.op-request`, `terminal.op-response`, `terminal.output`, `terminal.exit`
//! - Paired-node `tool.op-request`, `tool.op-output`, `tool.op-response`, `tool.background-complete`
//! - Paired-node `provider.op-request`, `provider.op-response`, `provider.event`

use futures_util::{SinkExt, StreamExt};
use rusqlite::OptionalExtension;
#[path = "support/gateway.rs"]
mod gateway_process;
use serde_json::{Value, json};
use std::{path::PathBuf, process::Child, time::Duration};
use tokio::net::TcpStream;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async, tungstenite::Message};

type WsStream = WebSocketStream<MaybeTlsStream<TcpStream>>;

struct Gateway {
    child: Child,
    directory: PathBuf,
    db_path: PathBuf,
    base: String,
    update_registry: Option<String>,
}

impl Gateway {
    fn start() -> Self {
        Self::start_with_update_registry(None)
    }

    fn start_with_update_registry(update_registry: Option<String>) -> Self {
        let directory = gateway_process::directory("ws-remote-ops");
        let db_path = directory.join("gateway.sqlite");
        let (child, base) = Self::spawn(&directory, update_registry.as_deref());
        Self {
            child,
            directory,
            db_path,
            base,
            update_registry,
        }
    }

    fn restart(&mut self) {
        self.child.kill().unwrap();
        self.child.wait().unwrap();
        (self.child, self.base) = Self::spawn(&self.directory, self.update_registry.as_deref());
    }

    fn spawn(directory: &std::path::Path, update_registry: Option<&str>) -> (Child, String) {
        gateway_process::launch(directory, "binary-ws-remote-ops-secret", |command| {
            command.env("JAIT_PUBLIC_URL", "https://gateway.example");
            if let Some(registry) = update_registry {
                // Exercise updates with only the local mock registry and fixture CLIs.
                command
                    .env_remove("JAIT_DISABLE_PROVIDER_UPDATE_CHECKS")
                    .env("JAIT_RUST_PROVIDER_REGISTRY_TEST_ORIGIN", registry)
                    .env("PATH", directory);
            } else {
                command.env("PATH", std::env::var_os("PATH").unwrap_or_default());
            }
        })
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

    // 2. The retired architecture route is no longer mounted, so no `ui.command`
    //    is emitted. Parity: the reference replaced the architecture page with
    //    floor plans and deleted routes/architecture.ts.
    let res = http
        .put(format!("{}/api/architecture", gw.base))
        .bearer_auth(&owner_token)
        .json(&json!({"projectRoot": "/tmp", "diagram": "graph TD\n  A --> B"}))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 404);

    // 3. Client sends `architecture.render-result` without error. The reference
    //    keeps this handler and its pending-render waiter even though nothing
    //    issues `open-architecture` any more.
    ws_send(
        &mut owner_ws,
        json!({
            "type": "architecture.render-result",
            "payload": { "requestId": "retired-render", "ok": true }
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

async fn connect_registered_node(base: &str, node_cred: &str) -> WsStream {
    connect_node_with_providers(base, node_cred, &["claude"]).await
}

async fn connect_node_with_providers(base: &str, node_cred: &str, providers: &[&str]) -> WsStream {
    connect_named_node_with_providers(base, node_cred, "remote-node-1", "Remote Node 1", providers)
        .await
}

async fn connect_named_node_with_providers(
    base: &str,
    node_cred: &str,
    node_id: &str,
    node_name: &str,
    providers: &[&str],
) -> WsStream {
    let mut paired_ws = ws_connect(base, Some(node_cred)).await;
    assert_eq!(
        ws_recv_json(&mut paired_ws).await["payload"]["authenticated"],
        true
    );
    ws_send(
        &mut paired_ws,
        json!({
            "type": "node.hello",
            "payload": {
                "id": node_id,
                "name": node_name,
                "platform": "linux",
                "role": "remote",
                "capabilities": { "surfaces": ["terminal", "filesystem"], "providers": providers }
            }
        }),
    )
    .await;
    ws_send(
        &mut paired_ws,
        json!({
            "type": "fs.register-node",
            "payload": {
                "id": node_id,
                "name": node_name,
                "platform": "linux",
                "providers": providers,
                "confirmRegistration": true
            }
        }),
    )
    .await;
    let _ = ws_wait_type(&mut paired_ws, "node.registration").await;
    paired_ws
}

async fn issue_node_credential(base: &str, owner_token: &str) -> String {
    issue_named_node_credential(base, owner_token, "remote-node-1", "Remote Node 1").await
}

async fn issue_named_node_credential(
    base: &str,
    owner_token: &str,
    node_id: &str,
    node_name: &str,
) -> String {
    let mut issuer = ws_connect(base, Some(owner_token)).await;
    assert_eq!(
        ws_recv_json(&mut issuer).await["payload"]["authenticated"],
        true
    );
    ws_send(
        &mut issuer,
        json!({
            "type": "node.hello",
            "payload": {
                "id": node_id,
                "name": node_name,
                "platform": "linux",
                "role": "remote",
                "pairCredential": true
            }
        }),
    )
    .await;
    let paired_resp = ws_wait_type(&mut issuer, "node.credential").await;
    paired_resp["payload"]["credential"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[tokio::test]
async fn remote_thread_start_respects_owned_repository_and_requires_provider_startup() {
    let gw = Gateway::start();
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let (owner_token, owner_id, foreign_token) = register_owner_and_foreign(&http, &gw.base).await;
    {
        let conn = rusqlite::Connection::open(&gw.db_path).unwrap();
        let foreign_id: String = conn
            .query_row("SELECT id FROM users WHERE username='foreign'", [], |row| {
                row.get(0)
            })
            .unwrap();
        let local = std::env::current_dir()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        for (id, owner, root, device) in [
            ("owner-repo", &owner_id, local.as_str(), "remote-node-1"),
            ("windows-repo", &owner_id, r"C:\Work\Repo", "remote-node-1"),
            ("foreign-repo", &foreign_id, "/foreign-repo", "foreign-node"),
        ] {
            conn.execute(
                "INSERT INTO automation_repositories
                 (id, user_id, device_id, name, local_path, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?1, ?4, 'now', 'now')",
                rusqlite::params![id, owner, device, root],
            )
            .unwrap();
        }
        let descendant = format!("{local}/src");
        for (id, directory, node, provider_session, status) in [
            ("owned-remote-repo", local.as_str(), None, None, "idle"),
            (
                "owned-remote-child",
                descendant.as_str(),
                None,
                None,
                "idle",
            ),
            (
                "owned-remote-windows",
                "c:/work/repo/SRC",
                None,
                None,
                "idle",
            ),
            // Fresh starts create private execution sessions. Interrupted
            // threads let us compare device selection before a local session
            // is required, without starting a provider on this machine.
            ("inside", "c:/work/repo/src", None, None, "interrupted"),
            ("sibling", "c:/work/repo-sibling", None, None, "interrupted"),
            (
                "foreign-path",
                "/foreign-repo/worktree",
                None,
                None,
                "interrupted",
            ),
            (
                "bound-remote",
                "/other",
                Some("remote-node-1"),
                Some("old-session"),
                "interrupted",
            ),
        ] {
            conn.execute(
                "INSERT INTO agent_threads
                 (id, user_id, title, provider_id, provider_session_id, status,
                  working_directory, execution_node_id, created_at, updated_at)
                 VALUES (?1, ?2, 'Remote Startup', 'claude', ?3, ?4, ?5, ?6, 'now', 'now')",
                rusqlite::params![id, owner_id, provider_session, status, directory, node],
            )
            .unwrap();
        }
    }
    let offline = (503, "REMOTE_NODE_UNAVAILABLE");
    let unbound = (409, "Thread has no execution session");
    for (path, token, (status, error)) in [
        ("owned-remote-repo/start", &owner_token, offline),
        ("owned-remote-child/start", &owner_token, offline),
        ("owned-remote-windows/send", &owner_token, offline),
        ("bound-remote/resume", &owner_token, offline),
        ("inside/start", &owner_token, offline),
        ("sibling/start", &owner_token, unbound),
        ("foreign-path/start", &owner_token, unbound),
        (
            "owned-remote-repo/start",
            &foreign_token,
            (404, "Thread not found"),
        ),
    ] {
        let result = http
            .post(format!("{}/api/threads/{path}", gw.base))
            .bearer_auth(token)
            .json(&json!({"message":"Start work"}))
            .send()
            .await
            .unwrap();
        assert_eq!(result.status().as_u16(), status, "{path}");
        assert_eq!(
            result.json::<Value>().await.unwrap()["error"],
            error,
            "{path}"
        );
    }

    let node_cred = issue_node_credential(&gw.base, &owner_token).await;
    let mut paired_ws = connect_registered_node(&gw.base, &node_cred).await;
    for path in [
        "/api/threads/bound-remote/start",
        "/api/threads/bound-remote/resume",
    ] {
        let request = http
            .post(format!("{}{path}", gw.base))
            .bearer_auth(&owner_token)
            .json(&json!({"message":"Start work"}));
        let result = tokio::select! {
            biased;
            operation = ws_wait_type(&mut paired_ws, "provider.op-request") => {
                panic!("{path} dispatched {} using the saved provider binding", operation["payload"]["op"]);
            }
            result = request.send() => result.unwrap(),
        };
        assert_eq!(result.status().as_u16(), 503, "{path}");
        assert_eq!(
            result.json::<Value>().await.unwrap()["error"],
            "REMOTE_NODE_UNAVAILABLE"
        );
    }
}

async fn remote_account_reply(paired: &mut WsStream, op: &str, result: Value) -> Value {
    let frame = ws_wait_type(paired, "provider.op-request").await;
    let payload = &frame["payload"];
    assert_eq!(payload["op"], op);
    assert_eq!(payload["providerId"], "remote-codex");
    assert_eq!(payload["providerType"], "codex");
    ws_send(paired,json!({"type":"provider.op-response","payload":{"requestId":payload["requestId"],"result":result}})).await;
    payload.clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn ws_paired_provider_account_and_model_ops_do_not_require_agent_grant() {
    let gw = Gateway::start();
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap();
    let (owner_token, owner_id, _foreign_token) = register_owner_and_foreign(&http, &gw.base).await;
    let node_cred = issue_node_credential(&gw.base, &owner_token).await;
    let mut paired_ws = connect_node_with_providers(&gw.base, &node_cred, &["codex"]).await;

    {
        let conn = rusqlite::Connection::open(&gw.db_path).unwrap();
        conn.execute(
            "INSERT INTO provider_accounts (id, user_id, provider_type, node_id, label, created_at, updated_at)
             VALUES ('remote-codex', ?1, 'codex', 'remote-node-1', 'Remote Codex', '2026-01-01', '2026-01-01')",
            [&owner_id],
        )
        .unwrap();
    }

    let listing = tokio::spawn(
        http.get(format!("{}/api/providers", gw.base))
            .bearer_auth(&owner_token)
            .send(),
    );
    let status = ws_wait_type(&mut paired_ws, "provider.op-request").await;
    assert_eq!(status["payload"]["op"], "auth-status");
    assert_eq!(status["payload"]["providerId"], "remote-codex");
    ws_send(
        &mut paired_ws,
        json!({"type":"provider.op-response","payload":{
            "requestId":status["payload"]["requestId"],
            "result":{"authenticated":true,"detail":"Ready"}
        }}),
    )
    .await;
    let body = listing
        .await
        .unwrap()
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let rows = body["providers"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["id"] == "remote-codex")
        .collect::<Vec<_>>();
    assert_eq!(rows.len(), 1, "{body}");
    assert_eq!(rows[0]["available"], true);

    let models = tokio::spawn(
        http.get(format!(
            "{}/api/providers/remote-codex/models?nodeId=gateway",
            gw.base
        ))
        .bearer_auth(&owner_token)
        .send(),
    );
    let request = ws_wait_type(&mut paired_ws, "provider.op-request").await;
    assert_eq!(request["payload"]["op"], "list-models");
    ws_send(
        &mut paired_ws,
        json!({"type":"provider.op-response","payload":{
            "requestId":request["payload"]["requestId"],
            "result":{"data":[{"id":"m","displayName":"Model"}]}
        }}),
    )
    .await;
    let body = models
        .await
        .unwrap()
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(body, json!({"models":[{"id":"m","name":"Model"}]}));
}

#[tokio::test(flavor = "multi_thread")]
async fn paired_provider_listing_keeps_explicit_update_when_status_reply_is_late() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let registry = tokio::spawn(async move {
        let app = axum::Router::new().fallback(|| async { axum::http::StatusCode::NOT_FOUND });
        axum::serve(listener, app).await.unwrap();
    });
    let gw = Gateway::start_with_update_registry(Some(origin));
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap();
    let (token, owner_id, _) = register_owner_and_foreign(&http, &gw.base).await;
    let credential = issue_node_credential(&gw.base, &token).await;
    let mut device = connect_node_with_providers(&gw.base, &credential, &["codex"]).await;
    rusqlite::Connection::open(&gw.db_path)
        .unwrap()
        .execute(
            "INSERT INTO provider_accounts (id, user_id, provider_type, node_id, label, created_at, updated_at)
             VALUES ('remote-codex', ?1, 'codex', 'remote-node-1', 'Remote Codex', '2026-01-01', '2026-01-01')",
            [&owner_id],
        )
        .unwrap();

    let mut owner = ws_connect(&gw.base, Some(&token)).await;
    assert_eq!(
        ws_recv_json(&mut owner).await["payload"]["authenticated"],
        true
    );
    ws_send(
        &mut owner,
        json!({"type":"nodes.update-permissions","payload":{
            "nodeId":"remote-node-1", "grants":{"agent":true}
        }}),
    )
    .await;
    ws_wait_type(&mut owner, "nodes.permissions").await;

    let list = || {
        tokio::spawn(
            http.get(format!("{}/api/providers", gw.base))
                .bearer_auth(&token)
                .send(),
        )
    };
    let initial = list();
    remote_account_reply(&mut device, "auth-status", json!({"authenticated":true})).await;
    let refresh = ws_wait_type(&mut device, "provider.op-request").await;
    assert_eq!(refresh["payload"]["op"], "update-status");
    assert_eq!(refresh["payload"]["providerId"], "remote-codex");
    assert_eq!(refresh["payload"]["providerType"], "codex");
    let initial = initial
        .await
        .unwrap()
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let remote_row = initial["providers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == "remote-codex")
        .unwrap();
    assert!(remote_row.get("update").is_none());

    let while_pending = list();
    remote_account_reply(&mut device, "auth-status", json!({"authenticated":true})).await;
    while_pending
        .await
        .unwrap()
        .unwrap()
        .error_for_status()
        .unwrap();

    let update = tokio::spawn(
        http.post(format!("{}/api/providers/remote-codex/update", gw.base))
            .bearer_auth(&token)
            .send(),
    );
    let newer = json!({
        "currentVersion":"1.3.0", "latestVersion":"1.3.0", "updateAvailable":false, "checkedAt":"2026-12-21T12:01:00Z"
    });
    let mut result = newer.clone();
    result["ok"] = json!(true);
    result["message"] = json!("codex updated to 1.3.0");
    remote_account_reply(&mut device, "update", result.clone()).await;
    let update = update
        .await
        .unwrap()
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(update, result);

    ws_send(&mut device, json!({"type":"provider.op-response","payload":{
        "requestId":refresh["payload"]["requestId"],
        "result":{"currentVersion":"1.2.0","latestVersion":"1.3.0","updateAvailable":true,"checkedAt":"2026-12-21T12:00:00Z"}
    }})).await;
    let later = list();
    remote_account_reply(&mut device, "auth-status", json!({"authenticated":true})).await;
    let later = later
        .await
        .unwrap()
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let flat = later["providers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == "remote-codex")
        .unwrap();
    let grouped = later["remoteProviders"][0]["providerStatuses"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == "remote-codex")
        .unwrap();
    assert_eq!(flat["update"], newer);
    assert_eq!(grouped["update"], newer);
    registry.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn provider_listing_probes_paired_devices_concurrently_and_preserves_order() {
    let gw = Gateway::start();
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap();
    let (owner_token, owner_id, _) = register_owner_and_foreign(&http, &gw.base).await;
    let first_cred = issue_node_credential(&gw.base, &owner_token).await;
    let mut first = connect_node_with_providers(&gw.base, &first_cred, &["codex"]).await;
    let second_cred =
        issue_named_node_credential(&gw.base, &owner_token, "remote-node-2", "Remote Node 2").await;
    let mut second = connect_named_node_with_providers(
        &gw.base,
        &second_cred,
        "remote-node-2",
        "Remote Node 2",
        &["codex"],
    )
    .await;

    {
        let conn = rusqlite::Connection::open(&gw.db_path).unwrap();
        for (id, node) in [
            ("account-1", "remote-node-1"),
            ("account-2", "remote-node-2"),
        ] {
            conn.execute(
                "INSERT INTO provider_accounts (id, user_id, provider_type, node_id, label, created_at, updated_at)
                 VALUES (?1, ?2, 'codex', ?3, ?1, '2026-01-01', '2026-01-01')",
                [id, owner_id.as_str(), node],
            )
            .unwrap();
        }
    }

    let listing = tokio::spawn(
        http.get(format!("{}/api/providers", gw.base))
            .bearer_auth(&owner_token)
            .send(),
    );
    // Both requests must reach their device before either device sends a reply.
    let (first_probe, second_probe) = tokio::join!(
        ws_wait_type(&mut first, "provider.op-request"),
        ws_wait_type(&mut second, "provider.op-request"),
    );
    for (probe, account) in [(&first_probe, "account-1"), (&second_probe, "account-2")] {
        assert_eq!(probe["payload"]["op"], "auth-status");
        assert_eq!(probe["payload"]["providerId"], account);
    }
    for (device, probe, authenticated) in [
        (&mut second, &second_probe, false),
        (&mut first, &first_probe, true),
    ] {
        ws_send(
            device,
            json!({"type":"provider.op-response","payload":{
                "requestId":probe["payload"]["requestId"],"result":{"authenticated":authenticated}
            }}),
        )
        .await;
    }

    let body = listing
        .await
        .unwrap()
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let groups = body["remoteProviders"].as_array().unwrap();
    assert_eq!(groups.len(), 2, "{body}");
    for (group, (node, account, authenticated)) in groups.iter().zip([
        ("remote-node-1", "account-1", true),
        ("remote-node-2", "account-2", false),
    ]) {
        assert_eq!(group["nodeId"], node);
        let statuses = group["providerStatuses"].as_array().unwrap();
        assert_eq!(statuses.len(), 1, "{body}");
        assert_eq!(statuses[0]["id"], account);
        assert_eq!(statuses[0]["authenticated"], authenticated);
    }
    let paired_ids: Vec<_> = body["providers"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["nodeId"] == "remote-node-1" || row["nodeId"] == "remote-node-2")
        .map(|row| row["id"].as_str().unwrap())
        .collect();
    assert_eq!(paired_ids, ["account-1", "account-2"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn provider_listing_omits_a_paired_account_deleted_during_status_checks() {
    let gw = Gateway::start();
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap();
    let (owner_token, owner_id, _) = register_owner_and_foreign(&http, &gw.base).await;
    let node_cred = issue_node_credential(&gw.base, &owner_token).await;
    let mut paired_ws = connect_node_with_providers(&gw.base, &node_cred, &["codex"]).await;

    {
        let conn = rusqlite::Connection::open(&gw.db_path).unwrap();
        for id in ["remote-removed", "remote-kept"] {
            conn.execute(
                "INSERT INTO provider_accounts (id, user_id, provider_type, node_id, label, created_at, updated_at)
                 VALUES (?1, ?2, 'codex', 'remote-node-1', ?1, '2026-01-01', '2026-01-01')",
                [id, owner_id.as_str()],
            )
            .unwrap();
        }
    }

    let listing = tokio::spawn(
        http.get(format!("{}/api/providers", gw.base))
            .bearer_auth(&owner_token)
            .send(),
    );
    let mut probes = std::collections::HashMap::new();
    for _ in 0..2 {
        let frame = ws_wait_type(&mut paired_ws, "provider.op-request").await;
        let payload = &frame["payload"];
        assert_eq!(payload["op"], "auth-status");
        let id = payload["providerId"].as_str().unwrap().to_owned();
        probes.insert(id, payload["requestId"].clone());
    }
    assert!(probes.contains_key("remote-removed"));
    assert!(probes.contains_key("remote-kept"));

    http.delete(format!("{}/api/provider-accounts/remote-removed", gw.base))
        .bearer_auth(&owner_token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    for id in ["remote-removed", "remote-kept"] {
        ws_send(
            &mut paired_ws,
            json!({"type":"provider.op-response","payload":{
                "requestId":probes[id],"result":{"authenticated":true,"detail":"Ready"}
            }}),
        )
        .await;
    }

    let body = listing
        .await
        .unwrap()
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    for field in ["accounts", "providers"] {
        let rows = body[field].as_array().unwrap();
        assert!(rows.iter().any(|row| row["id"] == "remote-kept"), "{body}");
        assert!(
            rows.iter().all(|row| row["id"] != "remote-removed"),
            "{body}"
        );
    }
    let group = &body["remoteProviders"][0];
    assert_eq!(group["nodeId"], "remote-node-1");
    assert_eq!(group["providers"], json!(["jait", "remote-kept"]));
    let statuses = group["providerStatuses"].as_array().unwrap();
    assert_eq!(statuses.len(), 1, "{body}");
    assert_eq!(statuses[0]["id"], "remote-kept");
    assert_eq!(statuses[0]["authenticated"], true);
}

#[tokio::test(flavor = "multi_thread")]
async fn paired_terminal_redaction_filters_live_output_and_replay_through_the_binary() {
    let gw = Gateway::start();
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let (owner, _, _) = register_owner_and_foreign(&http, &gw.base).await;
    let credential = issue_node_credential(&gw.base, &owner).await;
    let mut device = connect_node_with_providers(&gw.base, &credential, &[]).await;
    let mut subscriber = ws_connect(&gw.base, Some(&owner)).await;
    assert_eq!(
        ws_recv_json(&mut subscriber).await["payload"]["authenticated"],
        true
    );
    ws_send(
        &mut subscriber,
        json!({"type":"nodes.update-permissions","payload":{
            "nodeId":"remote-node-1","grants":{"terminal":true}
        }}),
    )
    .await;
    ws_wait_type(&mut subscriber, "nodes.permissions").await;

    let start = tokio::spawn(
        http.post(format!("{}/api/terminals", gw.base))
            .bearer_auth(&owner)
            .json(&json!({"nodeId":"remote-node-1"}))
            .send(),
    );
    let request = ws_wait_type(&mut device, "terminal.op-request").await;
    assert_eq!(request["payload"]["op"], "start");
    let id = request["payload"]["terminalId"].as_str().unwrap();
    let output =
        |data: &str| json!({"type":"terminal.output","payload":{"terminalId":id,"data":data}});
    let prompt = "\x1b]633;B\x07";
    ws_send(&mut device, output(prompt)).await;
    ws_send(
        &mut device,
        json!({"type":"terminal.op-response","payload":{
            "requestId":request["payload"]["requestId"],
            "result":{"ok":true,"pid":40,"shell":"/bin/bash","reused":false}
        }}),
    )
    .await;
    assert!(start.await.unwrap().unwrap().status().is_success());
    let subscribe = json!({"type":"terminal.subscribe","terminalId":id});
    ws_send(&mut subscriber, subscribe.clone()).await;
    assert_eq!(
        ws_wait_type(&mut subscriber, "surface.connected").await["payload"]["subscribed"],
        true
    );
    assert_eq!(
        ws_wait_type(&mut subscriber, "surface.connected").await["payload"]["data"],
        prompt
    );

    for chunk in [
        "Token: gh",
        "s_fixture.sample.",
        "********",
        "\r\nready\r\n",
    ] {
        ws_send(&mut device, output(chunk)).await;
    }
    for expected in ["Token: ", "[redacted GitHub App token]", "\r\nready\r\n"] {
        let safe = ws_wait_type(&mut subscriber, "terminal.output").await;
        assert_eq!(safe["payload"]["terminalId"], id);
        assert_eq!(safe["payload"]["data"], expected);
    }
    ws_send(&mut subscriber, subscribe).await;
    let subscribed = ws_wait_type(&mut subscriber, "surface.connected").await;
    assert_eq!(subscribed["payload"]["subscribed"], true);
    let replay = ws_wait_type(&mut subscriber, "surface.connected").await;
    assert_eq!(replay["payload"]["replay"], true);
    assert_eq!(
        replay["payload"]["data"],
        format!("{prompt}Token: [redacted GitHub App token]\r\nready\r\n"),
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn ws_paired_node_terminal_tool_and_provider_ops_relay_through_the_binary() {
    let mut gw = Gateway::start();
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap();
    let (owner_token, owner_id, foreign_token) = register_owner_and_foreign(&http, &gw.base).await;

    let node_cred = issue_node_credential(&gw.base, &owner_token).await;
    let mut paired_ws = connect_node_with_providers(&gw.base, &node_cred, &["codex"]).await;

    {
        let conn = rusqlite::Connection::open(&gw.db_path).unwrap();
        conn.execute(
            "INSERT INTO provider_accounts (id, user_id, provider_type, node_id, label, created_at, updated_at)
             VALUES ('remote-codex', ?1, 'codex', 'remote-node-1', 'Remote Codex', '2026-01-01', '2026-01-01')",
            [&owner_id],
        )
        .unwrap();
    }
    let models_url = format!(
        "{}/api/providers/remote-codex/models?nodeId=gateway",
        gw.base
    );
    let foreign_models = http
        .get(&models_url)
        .bearer_auth(&foreign_token)
        .send()
        .await
        .unwrap();
    assert_eq!(foreign_models.status().as_u16(), 404);

    // Listing and auth-status operations do not execute the CLI agent, so the
    // owner may use them before any agent grant, matching isAgentProviderOp in
    // the TypeScript gateway.
    let models = tokio::spawn(http.get(&models_url).bearer_auth(&owner_token).send());
    remote_account_reply(
        &mut paired_ws,
        "list-models",
        json!({"data":[{"id":"m","displayName":"Model"}]}),
    )
    .await;
    let body = models
        .await
        .unwrap()
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(body, json!({"models":[{"id":"m","name":"Model"}]}));

    let auth_url = format!("{}/api/providers/remote-codex/auth", gw.base);
    for path in ["status", "login", "login/input", "logout"] {
        let url = format!("{auth_url}/{path}");
        let request = if path == "status" {
            http.get(url)
        } else {
            http.post(url).json(&json!({"code":"placeholder"}))
        };
        assert_eq!(
            request
                .bearer_auth(&foreign_token)
                .send()
                .await
                .unwrap()
                .status()
                .as_u16(),
            404,
            "{path}"
        );
    }
    let owner_status = tokio::spawn(
        http.get(format!("{auth_url}/status?nodeId=gateway"))
            .bearer_auth(&owner_token)
            .send(),
    );
    remote_account_reply(
        &mut paired_ws,
        "auth-status",
        json!({"authenticated":false}),
    )
    .await;
    let owner_status = owner_status
        .await
        .unwrap()
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(owner_status["authenticated"], false);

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

    let listing = tokio::spawn(
        http.get(format!("{}/api/providers", gw.base))
            .bearer_auth(&owner_token)
            .send(),
    );
    let status = ws_wait_type(&mut paired_ws, "provider.op-request").await;
    assert_eq!(status["payload"]["op"], "auth-status");
    assert_eq!(status["payload"]["providerId"], "remote-codex");
    ws_send(&mut paired_ws, json!({"type":"provider.op-response", "payload":{
        "requestId":status["payload"]["requestId"], "result":{"authenticated":true,"detail":"Ready"}}})).await;
    let body = listing
        .await
        .unwrap()
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let rows = body["providers"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["id"] == "remote-codex")
        .collect::<Vec<_>>();
    assert_eq!(rows.len(), 1, "{body}");
    assert_eq!(rows[0]["nodeId"], "remote-node-1");
    assert_eq!(rows[0]["available"], true);
    assert_eq!(
        body["remoteProviders"][0]["providers"],
        json!(["jait", "remote-codex"])
    );
    let listing = http
        .get(format!("{}/api/providers", gw.base))
        .bearer_auth(&foreign_token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(listing["remoteProviders"], json!([]));
    assert!(!listing.to_string().contains("remote-codex"));
    let models = tokio::spawn(http.get(&models_url).bearer_auth(&owner_token).send());
    let request = ws_wait_type(&mut paired_ws, "provider.op-request").await;
    assert_eq!(request["payload"]["op"], "list-models");
    assert_eq!(request["payload"]["providerId"], "remote-codex");
    assert_eq!(request["payload"]["providerType"], "codex");
    ws_send(&mut paired_ws,json!({"type":"provider.op-response","payload":{
        "requestId":request["payload"]["requestId"],"result":{"data":[{"id":"m","displayName":"Model"},{"id":"n","hidden":true}]}}})).await;
    let body = models
        .await
        .unwrap()
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(body, json!({"models":[{"id":"m","name":"Model"}]}));

    let auth = |path: &str| {
        let url = format!("{auth_url}/{path}?nodeId=gateway");
        if path == "status" {
            http.get(url)
        } else {
            http.post(url)
        }
        .bearer_auth(&owner_token)
    };
    let bad_code = auth("login/input")
        .json(&json!({"code":"  "}))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_code.status(), 400);
    let status = tokio::spawn(auth("status").send());
    remote_account_reply(
        &mut paired_ws,
        "auth-status",
        json!({"authenticated":false,"username":"saved", "accessToken":"ignored"}),
    )
    .await;
    let status = status
        .await
        .unwrap()
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(status["authenticated"], false);
    assert_eq!(status["username"], "saved");
    assert!(status.get("accessToken").is_none());
    let login = tokio::spawn(auth("login").send());
    remote_account_reply(&mut paired_ws,"start-login",json!({"ok":true,"status":"started","providerId":"spoof","userCode":"DEVICE-TEST","verificationUri":"https://example.test/verify","requiresCodeInput":true,"rawOutput":"ignored"})).await;
    let body = login
        .await
        .unwrap()
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(body["providerId"], "remote-codex");
    assert_eq!(body["userCode"], "DEVICE-TEST");
    assert!(body.get("rawOutput").is_none());
    remote_account_reply(&mut paired_ws, "auth-status", json!({"authenticated":true})).await;
    let changed = ws_wait_type(&mut owner_ws, "provider.auth.changed").await;
    assert_eq!(changed["payload"]["providerId"], "remote-codex");
    let code = tokio::spawn(
        auth("login/input")
            .json(&json!({"code":"  test-input  "}))
            .send(),
    );
    let payload = remote_account_reply(
        &mut paired_ws,
        "login-input",
        json!({"ok": true, "echo":"test-input"}),
    )
    .await;
    assert_eq!(payload["input"], "test-input");
    assert_eq!(
        code.await.unwrap().unwrap().json::<Value>().await.unwrap(),
        json!({"ok":true})
    );
    let logout = tokio::spawn(auth("logout").send());
    remote_account_reply(
        &mut paired_ws,
        "logout",
        json!({"ok":true,"status":"completed"}),
    )
    .await;
    assert_eq!(logout.await.unwrap().unwrap().status(), 200);

    // The device cannot return a stale result after the account was moved.
    let stale = tokio::spawn(http.get(&models_url).bearer_auth(&owner_token).send());
    let req = ws_wait_type(&mut paired_ws, "provider.op-request").await;
    assert_eq!(req["payload"]["op"], "list-models");
    let move_account = |node: &str| {
        let db = rusqlite::Connection::open(&gw.db_path).unwrap();
        assert_eq!(
            db.execute(
                "UPDATE provider_accounts SET node_id=?1 WHERE id='remote-codex'",
                [node]
            )
            .unwrap(),
            1
        );
    };
    move_account("other-device");
    ws_send(
        &mut paired_ws,
        json!({"type":"provider.op-response", "payload":{
        "requestId":req["payload"]["requestId"],"result":[{"id":"stale-device-model"}]}}),
    )
    .await;
    let stale = stale.await.unwrap().unwrap();
    assert!(!stale.status().is_success());
    assert!(!stale.text().await.unwrap().contains("stale-device-model"));
    move_account("remote-node-1");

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
    let payload = &op_req["payload"];
    assert_eq!(payload["op"], "start");
    assert_eq!(payload["sessionId"], "default");
    assert!(payload["projectRoot"].is_string());
    assert_eq!(payload["cols"], 100);
    let id = payload["terminalId"].as_str().unwrap();
    assert!(id.starts_with("term-"));
    let endpoint = format!("{}/api/terminals/{id}", gw.base);
    let reply = |op: &Value, result: Value| json!({"type":"terminal.op-response","payload":{"requestId":op["payload"]["requestId"],"result":result}});
    let output = |id: &str, data: &str| json!({"type":"terminal.output","payload":{"terminalId":id,"data":data}});
    // A real device can send its initial prompt before it acknowledges start.
    let prompt = "\x1b]633;B\x07";
    ws_send(&mut paired_ws, output(id, prompt)).await;
    assert_eq!(
        http.get(&endpoint)
            .bearer_auth(&owner_token)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    ws_send(
        &mut paired_ws,
        reply(
            &op_req,
            json!({"ok":true,"pid":40,"shell":"/bin/bash","reused":false}),
        ),
    )
    .await;
    let term_res = term_req.await.unwrap();
    assert_eq!(term_res.status(), 201);
    let body: Value = term_res.json().await.unwrap();
    assert_eq!(body["id"], id);
    assert_eq!(body["metadata"]["remote"], true);
    assert_eq!(body["metadata"]["nodeId"], "remote-node-1");
    assert_eq!(body["metadata"]["pid"], 40);
    let view: Value = http
        .get(&endpoint)
        .bearer_auth(&owner_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(view, body);
    assert_eq!(
        http.get(&endpoint)
            .bearer_auth(&foreign_token)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(
        http.post(format!("{endpoint}/write"))
            .bearer_auth(&foreign_token)
            .json(&json!({"data":"denied"}))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    let listed: Value = http
        .get(format!("{}/api/terminals", gw.base))
        .bearer_auth(&owner_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(listed["terminals"], json!([body]));

    ws_send(
        &mut owner_ws,
        json!({"type":"terminal.subscribe","terminalId":id}),
    )
    .await;
    assert_eq!(
        ws_wait_type(&mut owner_ws, "surface.connected").await["payload"]["subscribed"],
        true
    );
    let replay = ws_wait_type(&mut owner_ws, "surface.connected").await;
    assert_eq!(replay["payload"]["replay"], true);
    assert_eq!(replay["payload"]["data"], prompt);
    // No surface exists for the unsolicited ID. It must not be relayed.
    ws_send(&mut paired_ws, output("unregistered", "must be dropped")).await;
    ws_send(&mut paired_ws, output(id, "hello-remote\r\n")).await;
    let term_out = ws_wait_type(&mut owner_ws, "terminal.output").await;
    assert_eq!(term_out["payload"]["terminalId"], id);
    assert_eq!(term_out["payload"]["data"], "hello-remote\r\n");

    for (path, op, input) in [
        ("write", "input", json!({"data":"abc"})),
        ("resize", "resize", json!({"cols":132,"rows":56})),
    ] {
        let request = tokio::spawn(
            http.post(format!("{endpoint}/{path}"))
                .bearer_auth(&owner_token)
                .json(&input)
                .send(),
        );
        let forwarded = ws_wait_type(&mut paired_ws, "terminal.op-request").await;
        assert_eq!(forwarded["payload"]["terminalId"], id);
        assert_eq!(forwarded["payload"]["op"], op);
        for (key, value) in input.as_object().unwrap() {
            assert_eq!(&forwarded["payload"][key], value);
        }
        ws_send(&mut paired_ws, reply(&forwarded, json!({"ok":true}))).await;
        assert_eq!(request.await.unwrap().unwrap().status(), 200);
    }
    for text in ["first", "second"] {
        ws_send(
            &mut owner_ws,
            json!({"type":"terminal.input","terminalId":id,"data":text}),
        )
        .await;
    }
    for text in ["first", "second"] {
        let request = ws_wait_type(&mut paired_ws, "terminal.op-request").await;
        assert_eq!(request["payload"]["data"], text);
        ws_send(&mut paired_ws, reply(&request, json!({"ok":true}))).await;
    }
    let execute = tokio::spawn(
        http.post(format!("{endpoint}/execute"))
            .bearer_auth(&owner_token)
            .json(&json!({"command":"printf sample","timeout":5000}))
            .send(),
    );
    let command = ws_wait_type(&mut paired_ws, "terminal.op-request").await;
    assert_eq!(command["payload"]["op"], "input");
    let wire = command["payload"]["data"].as_str().unwrap();
    assert!(wire.contains("printf sample"));
    let marker = wire
        .strip_prefix("__jait_m='")
        .unwrap()
        .split_once("';")
        .unwrap()
        .0
        .replace("''", "");
    assert!(marker.starts_with("__JAIT_EXIT__"));
    ws_send(&mut paired_ws, reply(&command, json!({"ok":true}))).await;
    ws_send(&mut paired_ws, output(id, &format!("sample\r\n{marker}1"))).await;
    ws_send(&mut paired_ws, output(id, "27\r\n")).await;
    let outcome: Value = execute.await.unwrap().unwrap().json().await.unwrap();
    assert_eq!(outcome["exitCode"], 127, "{outcome}");
    assert_eq!(outcome["output"], "sample");
    assert_eq!(outcome["timedOut"], false);
    ws_send(
        &mut paired_ws,
        json!({"type":"terminal.exit","payload":{"terminalId":id,"exitCode":0,"signal":null}}),
    )
    .await;
    let term_exit = ws_wait_type(&mut owner_ws, "terminal.exit").await;
    assert_eq!(term_exit["payload"]["terminalId"], id);
    assert_eq!(term_exit["payload"]["exitCode"], 0);
    let ended: Value = http
        .get(&endpoint)
        .bearer_auth(&owner_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(ended["state"], "stopped");
    assert_eq!(ended["metadata"]["cols"], 132);
    assert!(ended["metadata"]["pid"].is_null());
    assert_eq!(
        http.delete(&endpoint)
            .bearer_auth(&owner_token)
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(
        http.get(&endpoint)
            .bearer_auth(&owner_token)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );

    // A connected paired device does not imply browser RPC support.
    // The acknowledged terminal request below is also a positive control on this socket.
    for tool in ["browser.open", "browser.close"] {
        let response = http
            .post(format!("{}/api/tools/execute", gw.base))
            .bearer_auth(&owner_token)
            .json(&json!({
                "nodeId": "remote-node-1",
                "sessionId": session_id,
                "tool": tool,
                "input": {}
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 400, "{tool}");
        let body = response.json::<Value>().await.unwrap();
        assert_eq!(body["error"], "VALIDATION_ERROR", "{tool}");
        assert_eq!(
            body["details"], "This tool cannot run on another device",
            "{tool}"
        );
    }

    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::MetadataExt;

        let root = gw.directory.join("restricted-device-source");
        std::fs::create_dir(&root).unwrap();
        let file = root.join("notes.txt");
        std::fs::write(&file, "fixture").unwrap();
        let metadata = file.metadata().unwrap();
        let db = rusqlite::Connection::open(&gw.db_path).unwrap();
        db.execute(
            "INSERT INTO projects (id,user_id,title,root_path,created_at,last_active_at,status)
             VALUES ('source-fixture',?1,'Fixture',?2,'old','old','active')",
            rusqlite::params![owner_id, root.to_str().unwrap()],
        )
        .unwrap();
        let terminal = || {
            http.post(format!("{}/api/tools/execute", gw.base))
                .bearer_auth(&owner_token)
                .json(&json!({"nodeId":"remote-node-1","sessionId":session_id,
                    "tool":"terminal.run","input":{"command":"echo fixture"}}))
        };
        let request = tokio::spawn(terminal().send());
        let frame = ws_wait_type(&mut paired_ws, "tool.op-request").await;
        assert_eq!(frame["payload"]["tool"], "terminal.run");
        db.execute(
            "INSERT INTO project_source_restrictions
             (user_id,project_id,source_path,is_directory,device,inode)
             VALUES (?1,'source-fixture',?2,0,?3,?4)",
            rusqlite::params![
                owner_id,
                file.to_str().unwrap(),
                metadata.dev() as i64,
                metadata.ino() as i64
            ],
        )
        .unwrap();
        ws_send(
            &mut paired_ws,
            json!({"type":"tool.op-response","payload":{
                "requestId":frame["payload"]["requestId"],
                "result":{"exitCode":0,"output":"fixture output after restriction"}
            }}),
        )
        .await;
        let response = request.await.unwrap().unwrap();
        assert_eq!(response.status(), 403);
        let result: Value = response.json().await.unwrap();
        assert_eq!(result["error"], "SOURCE_RESTRICTED", "{result}");
        assert!(result.get("result").is_none());
        let response = tokio::select! {
            biased;
            frame = ws_wait_type(&mut paired_ws, "tool.op-request") => panic!("restricted terminal request reached the device: {}", frame["type"]),
            reply = terminal().send() => reply.unwrap(),
        };
        assert_eq!(response.status(), 403);
        assert_eq!(
            response.json::<Value>().await.unwrap()["error"],
            "SOURCE_RESTRICTED"
        );
        db.execute(
            "DELETE FROM project_source_restrictions WHERE project_id='source-fixture'",
            [],
        )
        .unwrap();
    }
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

    // 4. Completion must correspond to this socket's accepted reservation.
    let pending = http
        .post(format!("{}/api/tools/execute", gw.base))
        .bearer_auth(&owner_token)
        .json(
            &json!({"nodeId":"remote-node-1","sessionId":session_id,"tool":"execute",
            "input":{"command":"echo background","isBackground":true}}),
        );
    let starter = tokio::spawn(async move { pending.send().await.unwrap() });
    let dispatch = ws_wait_type(&mut paired_ws, "tool.op-request").await;
    let job = dispatch["payload"]["backgroundId"].as_str().unwrap();
    let request_id = &dispatch["payload"]["requestId"];
    ws_send(
        &mut paired_ws,
        json!({"type":"tool.op-response","payload":{"requestId":request_id,
        "result":{"ok":true,"message":"Started","data":{"watched":true}}}}),
    )
    .await;
    let response: Value = starter
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(response["data"]["backgroundId"], job);
    for payload in [
        json!({"backgroundId":uuid::Uuid::new_v4().to_string(),"output":"unsolicited"}),
        json!({"backgroundId":job,"sessionId":"another","output":"wrong session"}),
        json!({"backgroundId":job,"exitCode":0,"output":"background done"}),
    ] {
        ws_send(
            &mut paired_ws,
            json!({"type":"tool.background-complete","payload":payload}),
        )
        .await;
    }
    let bg_done = ws_wait_type(&mut owner_ws, "tool.result").await;
    assert_eq!(bg_done["payload"]["backgroundId"], job);
    assert_eq!(bg_done["payload"]["output"], "background done");

    let remote_threads = [
        ("legacy-remote-thread", None),
        ("remote-thread-for-send", Some("send-provider-session")),
    ];
    for (thread_id, provider_session) in remote_threads {
        {
            let conn = rusqlite::Connection::open(&gw.db_path).unwrap();
            let now = "2026-12-06T10:00:00Z";
            conn.execute(
                "INSERT INTO agent_threads (id, user_id, title, provider_id, session_id, provider_session_id,
                    status, execution_node_id, created_at, updated_at)
                 VALUES (?1, ?2, 'Remote Thread', 'claude', ?3, ?4, 'idle', 'remote-node-1', ?5, ?5)",
                rusqlite::params![thread_id, &owner_id, &session_id, provider_session, now],
            )
            .unwrap();
        }
        // Paired threads must accept model selection changes and providers advertised
        // by the owner's paired node, persisting both without moving the thread off-node.
        let model_patch = http
            .patch(format!("{}/api/threads/{thread_id}", gw.base))
            .bearer_auth(&owner_token)
            .json(&json!({"model": "paired-model-selected"}))
            .send()
            .await
            .unwrap();
        assert_eq!(
            model_patch.status().as_u16(),
            200,
            "{thread_id} model PATCH"
        );

        let foreign_patch = http
            .patch(format!("{}/api/threads/{thread_id}", gw.base))
            .bearer_auth(&foreign_token)
            .json(&json!({"model": "foreign-model"}))
            .send()
            .await
            .unwrap();
        assert_eq!(
            foreign_patch.status().as_u16(),
            404,
            "{thread_id} foreign PATCH"
        );

        let unavailable_patch = http
            .patch(format!("{}/api/threads/{thread_id}", gw.base))
            .bearer_auth(&owner_token)
            .json(&json!({"providerId": "not-on-paired-node"}))
            .send()
            .await
            .unwrap();
        assert_eq!(unavailable_patch.status().as_u16(), 400);
        assert_eq!(
            unavailable_patch.json::<Value>().await.unwrap(),
            json!({"error": "Provider 'not-on-paired-node' is not available for this user"})
        );

        let provider_patch = http
            .patch(format!("{}/api/threads/{thread_id}", gw.base))
            .bearer_auth(&owner_token)
            .json(&json!({"providerId": "codex"}))
            .send()
            .await
            .unwrap();
        assert_eq!(
            provider_patch.status().as_u16(),
            200,
            "{thread_id} provider PATCH"
        );

        let selected: (String, Option<String>, String) = rusqlite::Connection::open(&gw.db_path)
            .unwrap()
            .query_row(
                "SELECT provider_id, model, execution_node_id FROM agent_threads WHERE id = ?1",
                [thread_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(
            selected,
            (
                "codex".to_owned(),
                Some("paired-model-selected".to_owned()),
                "remote-node-1".to_owned()
            ),
            "{thread_id} persisted paired selection"
        );
        let send_url = format!("{}/api/threads/{thread_id}/send", gw.base);
        let foreign = http
            .post(&send_url)
            .bearer_auth(&foreign_token)
            .json(&json!({"message": "Foreign turn"}))
            .send()
            .await
            .unwrap();
        assert_eq!(foreign.status().as_u16(), 404);

        let Some(remote_session) = provider_session else {
            for (status, action, code, error) in [
                (
                    "idle",
                    "send",
                    409,
                    json!({"error":"Thread has no active session — use /start instead"}),
                ),
                (
                    "completed",
                    "send",
                    503,
                    json!({"error":"REMOTE_NODE_UNAVAILABLE"}),
                ),
                (
                    "running",
                    "steer",
                    409,
                    json!({"error":"CONFLICT","details":"No running thread session to steer"}),
                ),
            ] {
                rusqlite::Connection::open(&gw.db_path)
                    .unwrap()
                    .execute(
                        "UPDATE agent_threads SET status = ?1 WHERE id = ?2",
                        rusqlite::params![status, thread_id],
                    )
                    .unwrap();
                let request = http
                    .post(format!("{}/api/threads/{thread_id}/{action}", gw.base))
                    .bearer_auth(&owner_token)
                    .json(&json!({"message":"Do not use the chat ID as a provider session"}));
                let response = tokio::select! {
                    biased;
                    operation = ws_wait_type(&mut paired_ws, "provider.op-request") => {
                        panic!("Unbound thread dispatched a provider operation: {}", operation["payload"]["op"]);
                    }
                    response = request.send() => response.unwrap(),
                };
                assert_eq!(response.status().as_u16(), code, "{status} {action}");
                assert_eq!(response.json::<Value>().await.unwrap(), error);
            }
            continue;
        };
        let image = "data:image/png;base64,AA==";
        let request = http
            .post(&send_url)
            .bearer_auth(&owner_token)
            .json(&json!({"message": "hello remote provider", "attachments": [image]}));
        let mut pending = tokio::spawn(async move { request.send().await.unwrap() });
        let operation = tokio::select! {
            operation = ws_wait_type(&mut paired_ws, "provider.op-request") => operation,
            response = &mut pending => {
                let response = response.unwrap();
                let status = response.status();
                panic!("{thread_id} returned {status} before dispatch: {}", response.text().await.unwrap());
            }
        };
        let payload = &operation["payload"];
        assert_eq!(payload["op"], "send-turn");
        assert_eq!(payload["sessionId"], remote_session);
        assert_eq!(payload["providerThreadId"], remote_session);
        assert_eq!(payload["attachments"], json!([image]));
        let activity = ws_wait_type(&mut owner_ws, "thread.activity").await;
        assert_eq!(activity["payload"]["threadId"], thread_id);
        assert_eq!(activity["payload"]["activity"]["payload"]["role"], "user");
        assert_eq!(
            activity["payload"]["activity"]["payload"]["fullContent"],
            "hello remote provider"
        );
        let status = ws_wait_type(&mut owner_ws, "thread.status").await;
        assert_eq!(status["payload"]["threadId"], thread_id);
        assert_eq!(status["payload"]["status"], "running");
        let duplicate = http
            .post(&send_url)
            .bearer_auth(&owner_token)
            .json(&json!({"message":"Do not start a second turn"}))
            .send()
            .await
            .unwrap();
        assert_eq!(duplicate.status().as_u16(), 409);
        let steer = http
            .post(format!("{}/api/threads/{thread_id}/steer", gw.base))
            .bearer_auth(&owner_token)
            .json(&json!({"message":"Steer the active paired turn"}));
        let queued = tokio::select! {
            biased;
            operation = ws_wait_type(&mut paired_ws, "provider.op-request") => {
                panic!("Steering dispatched an overlapping provider operation: {}", operation["payload"]["op"]);
            }
            response = steer.send() => response.unwrap(),
        };
        assert_eq!(queued.status().as_u16(), 200);
        assert_eq!(
            queued.json::<Value>().await.unwrap(),
            json!({"ok":true,"steered":true,"status":"queued"})
        );
        let conn = rusqlite::Connection::open(&gw.db_path).unwrap();
        let persisted: (String, i64) = conn
            .query_row(
                "SELECT status, (SELECT count(*) FROM agent_thread_activities WHERE thread_id = ?1)
               FROM agent_threads WHERE id = ?1",
                [thread_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(persisted, ("running".to_owned(), 1));
        ws_send(
            &mut paired_ws,
            json!({
                "type": "provider.event",
                "payload": {
                    "sessionId": remote_session,
                    "event": { "type": "token", "content": "remote-reply" }
                }
            }),
        )
        .await;
        let event = ws_wait_type(&mut owner_ws, "session.event").await;
        assert_eq!(event["payload"]["sessionId"], remote_session);
        assert_eq!(event["payload"]["event"]["content"], "remote-reply");
        let checkpoint: (String, String) = conn
            .query_row(
                "SELECT id, payload FROM agent_thread_activities WHERE thread_id = ?1
             AND json_extract(payload, '$.partial') = 1",
                [thread_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&checkpoint.1).unwrap(),
            json!({
                "role":"assistant", "content":"remote-reply", "partial":true,
            })
        );
        ws_send(
            &mut paired_ws,
            json!({
                "type": "provider.op-response",
                "payload": {
                    "requestId": payload["requestId"],
                    "result": { "turnId": "remote-turn-1", "completed": true }
                }
            }),
        )
        .await;
        let steered = tokio::select! {
            biased;
            operation = ws_wait_type(&mut paired_ws, "provider.op-request") => operation,
            result = &mut pending => {
                let result = result.unwrap();
                let status = result.status();
                panic!("{thread_id} settled before draining the queued steer: {status}");
            }
        };
        assert_eq!(steered["payload"]["op"], "send-turn");
        assert_eq!(steered["payload"]["sessionId"], remote_session);
        assert_eq!(steered["payload"]["providerThreadId"], remote_session);
        assert_eq!(
            steered["payload"]["message"],
            json!("Steer the active paired turn")
        );
        let reply = ws_wait_type(&mut owner_ws, "thread.activity").await;
        assert_eq!(reply["payload"]["threadId"], thread_id);
        assert_eq!(reply["payload"]["activity"]["id"], checkpoint.0);
        assert_eq!(reply["payload"]["activity"]["payload"]["partial"], false);
        assert_eq!(reply["payload"]["event"]["content"], "remote-reply");
        let saved_reply: String = conn
            .query_row(
                "SELECT payload FROM agent_thread_activities WHERE thread_id = ?1 AND id = ?2",
                rusqlite::params![thread_id, checkpoint.0],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&saved_reply).unwrap(),
            reply["payload"]["activity"]["payload"]
        );
        let queued_activity = ws_wait_type(&mut owner_ws, "thread.activity").await;
        assert_eq!(queued_activity["payload"]["threadId"], thread_id);
        assert_eq!(
            queued_activity["payload"]["activity"]["payload"]["role"],
            "user"
        );
        assert_eq!(
            queued_activity["payload"]["activity"]["payload"]["fullContent"],
            "Steer the active paired turn"
        );
        let queued_status = ws_wait_type(&mut owner_ws, "thread.status").await;
        assert_eq!(queued_status["payload"]["threadId"], thread_id);
        assert_eq!(queued_status["payload"]["status"], "running");
        assert!(
            !pending.is_finished(),
            "the original turn must remain pending while the steered turn runs"
        );
        ws_send(
            &mut paired_ws,
            json!({
                "type": "provider.event",
                "payload": {
                    "sessionId": remote_session,
                    "event": { "type": "token", "content": "steered-reply" }
                }
            }),
        )
        .await;
        let event = ws_wait_type(&mut owner_ws, "session.event").await;
        assert_eq!(event["payload"]["sessionId"], remote_session);
        assert_eq!(event["payload"]["event"]["content"], "steered-reply");
        let steered_checkpoint_id: String = conn
            .query_row(
                "SELECT id FROM agent_thread_activities WHERE thread_id = ?1
                 AND json_extract(payload, '$.partial') = 1",
                [thread_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_ne!(steered_checkpoint_id, checkpoint.0);
        ws_send(
            &mut paired_ws,
            json!({
                "type": "provider.op-response",
                "payload": {
                    "requestId": steered["payload"]["requestId"],
                    "result": { "turnId": "remote-turn-2", "completed": true }
                }
            }),
        )
        .await;
        let result = pending.await.unwrap();
        assert_eq!(result.status().as_u16(), 200);
        let body: Value = result.json().await.unwrap();
        assert_eq!(body["ok"], true);
        assert_eq!(body["remote"], true);
        assert_eq!(body["sessionId"], remote_session);
        assert_eq!(body["result"]["turnId"], "remote-turn-2");
        assert_eq!(body["result"]["completed"], true);
        let activity = ws_wait_type(&mut owner_ws, "thread.activity").await;
        assert_eq!(activity["payload"]["activity"]["id"], steered_checkpoint_id);
        assert_eq!(activity["payload"]["activity"]["payload"]["partial"], false);
        assert_eq!(activity["payload"]["event"]["content"], "steered-reply");
        let activity = ws_wait_type(&mut owner_ws, "thread.activity").await;
        assert_eq!(activity["payload"]["event"]["type"], "turn.completed");
        assert_eq!(activity["payload"]["threadId"], thread_id);
        let status = ws_wait_type(&mut owner_ws, "thread.status").await;
        assert_eq!(status["payload"]["status"], "completed");
        assert_eq!(
            status["payload"]["thread"]["providerSessionId"],
            remote_session
        );
        let persisted: (String, String, i64) = conn
            .query_row(
                "SELECT status, provider_session_id,
                    (SELECT count(*) FROM agent_thread_activities
                      WHERE thread_id = ?1 AND summary = 'Turn completed — ready for input')
                 FROM agent_threads WHERE id = ?1",
                [thread_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(
            persisted,
            ("completed".to_owned(), remote_session.to_owned(), 1)
        );
        for (provider_error, replaced) in [
            (Some("Execution blocked: review required"), false),
            (Some("Provider failed"), true),
            (None, true),
            (Some("Provider failed"), false),
        ] {
            {
                let conn = rusqlite::Connection::open(&gw.db_path).unwrap();
                conn.execute(
                    "UPDATE agent_threads SET status = 'completed', provider_session_id = ?2 WHERE id = ?1",
                    rusqlite::params![thread_id, remote_session],
                )
                .unwrap();
            }
            let request = http
                .post(&send_url)
                .bearer_auth(&owner_token)
                .json(&json!({"message": "Record this even if the provider refuses"}));
            let mut pending = tokio::spawn(async move { request.send().await.unwrap() });
            let request = tokio::select! {
                request = ws_wait_type(&mut paired_ws, "provider.op-request") => request,
                response = &mut pending => {
                    let response = response.unwrap();
                    let status = response.status();
                    panic!("Follow-up for {thread_id} returned {status} before dispatch: {}", response.text().await.unwrap());
                }
            };
            assert_eq!(request["payload"]["sessionId"], remote_session);
            let _ = ws_wait_type(&mut owner_ws, "thread.activity").await;
            let _ = ws_wait_type(&mut owner_ws, "thread.status").await;
            if replaced {
                let conn = rusqlite::Connection::open(&gw.db_path).unwrap();
                conn.execute(
                    "UPDATE agent_threads SET provider_session_id = 'replacement' WHERE id = ?1",
                    [thread_id],
                )
                .unwrap();
            }
            let mut reply = json!({"requestId": request["payload"]["requestId"]});
            if let Some(error) = provider_error {
                reply["error"] = json!(error);
            } else {
                reply["result"] = json!({"completed":true});
            }
            ws_send(
                &mut paired_ws,
                json!({"type":"provider.op-response","payload":reply}),
            )
            .await;
            let response = pending.await.unwrap();
            let code = response.status().as_u16();
            let response = response.json::<Value>().await.unwrap();
            if let Some(error) = provider_error {
                assert_eq!(code, 502);
                assert_eq!(response["error"], error);
            } else {
                assert_eq!(code, 200);
                assert_eq!(response["result"]["completed"], true);
            }
            if replaced {
                let conn = rusqlite::Connection::open(&gw.db_path).unwrap();
                let active: (String, String) = conn
                    .query_row(
                        "SELECT status, provider_session_id FROM agent_threads WHERE id = ?1",
                        [thread_id],
                        |row| Ok((row.get(0)?, row.get(1)?)),
                    )
                    .unwrap();
                assert_eq!(active, ("running".to_owned(), "replacement".to_owned()));
                continue;
            }
            let status = ws_wait_type(&mut owner_ws, "thread.status").await;
            let (expected, session) = if provider_error.unwrap().starts_with("Execution blocked:") {
                ("blocked", json!(remote_session))
            } else {
                ("error", Value::Null)
            };
            assert_eq!(status["payload"]["status"], expected);
            assert_eq!(status["payload"]["thread"]["providerSessionId"], session);
        }
    }

    // A provider event can only write to its current owner and execution node's binding.
    let owner_activity_thread = "remote-activity-thread";
    {
        let conn = rusqlite::Connection::open(&gw.db_path).unwrap();
        let other_owner: String = conn
            .query_row("SELECT id FROM users WHERE id <> ?1", [&owner_id], |row| {
                row.get(0)
            })
            .unwrap();
        for (id, owner, node) in [
            (owner_activity_thread, &owner_id, "remote-node-1"),
            ("remote-activity-other-owner", &other_owner, "remote-node-1"),
            ("remote-activity-other-node", &owner_id, "another-node"),
        ] {
            conn.execute(
                "INSERT INTO agent_threads (id, user_id, title, provider_id, provider_session_id,
                    status, execution_node_id, created_at, updated_at)
                 VALUES (?1, ?2, 'Remote Activity', 'codex', 'activity-session',
                    'running', ?3, '2026-12-06T10:00:00Z', '2026-12-06T10:00:00Z')",
                rusqlite::params![id, owner, node],
            )
            .unwrap();
        }
    }
    let remote_message = |session: &str, content: &str| {
        let notification = json!({
            "method": "item/completed",
            "params": {"item": {"type": "agentMessage", "text": content}}
        });
        json!({"type": "provider.event", "payload": {
            "sessionId": session,
            "event": {"type": "provider.line", "line": notification.to_string()}
        }})
    };
    let remote_token = |content: &str| {
        let notification = json!({
            "method": "item/agentMessage/delta", "params": {"delta": content},
        });
        json!({"type":"provider.event", "payload": {
            "sessionId":"activity-session",
            "event":{"type":"provider.line", "line":notification.to_string()},
        }})
    };
    ws_send(&mut paired_ws, remote_token("Remote")).await;
    let _ = ws_wait_type(&mut owner_ws, "session.event").await;
    let checkpoint_id: String = rusqlite::Connection::open(&gw.db_path).unwrap().query_row(
        "SELECT id FROM agent_thread_activities WHERE thread_id = ?1
         AND json_extract(payload, '$.partial') = 1 AND json_extract(payload, '$.content') = 'Remote'",
        [owner_activity_thread], |row| row.get(0),
    ).unwrap();
    let turn_started = json!({"method": "turn/started", "params": {}});
    ws_send(
        &mut paired_ws,
        json!({"type":"provider.event", "payload": {
            "sessionId":"activity-session",
            "event":{"type":"provider.line", "line":turn_started.to_string()},
        }}),
    )
    .await;
    let _ = ws_wait_type(&mut owner_ws, "session.event").await;
    let partial: bool = rusqlite::Connection::open(&gw.db_path)
        .unwrap()
        .query_row(
            "SELECT json_extract(payload, '$.partial') FROM agent_thread_activities WHERE id = ?1",
            [&checkpoint_id],
            |row| row.get(0),
        )
        .unwrap();
    assert!(
        partial,
        "turn.started finalized an active assistant checkpoint"
    );
    ws_send(&mut paired_ws, remote_token(" reply")).await;
    let _ = ws_wait_type(&mut owner_ws, "session.event").await;
    ws_send(
        &mut paired_ws,
        remote_message("activity-session", "Remote reply"),
    )
    .await;
    let event = ws_wait_type(&mut owner_ws, "thread.activity").await;
    assert_eq!(event["sessionId"], "");
    assert_eq!(event["payload"]["threadId"], owner_activity_thread);
    assert_eq!(event["payload"]["activity"]["id"], checkpoint_id);
    assert_eq!(
        event["payload"]["activity"]["payload"],
        json!({"role":"assistant", "content":"Remote reply", "partial":false}),
    );
    let _ = ws_wait_type(&mut owner_ws, "session.event").await;

    ws_send(&mut paired_ws, remote_token("  ")).await;
    let _ = ws_wait_type(&mut owner_ws, "session.event").await;
    ws_send(
        &mut paired_ws,
        json!({"type": "provider.event", "payload": {
            "sessionId": "activity-session",
            "event": {"type": "tool.result", "tool": "read", "ok": true, "message": "Read done"}
        }}),
    )
    .await;
    let event = ws_wait_type(&mut owner_ws, "thread.activity").await;
    assert_eq!(event["sessionId"], "");
    assert_eq!(event["payload"]["activity"]["kind"], "tool.result");
    let _ = ws_wait_type(&mut owner_ws, "session.event").await;

    let todo_items = json!([{"id":1,"title":"Confirm paired activity","status":"completed"}]);
    let mut extended_items = todo_items.clone();
    extended_items[0]["extra"] = json!("internal detail");
    for (ok, items, expect_todo) in [
        (true, extended_items, true),
        (false, todo_items.clone(), false),
        (
            true,
            json!([{"id":1,"title":"Invalid","status":"unknown"}]),
            false,
        ),
    ] {
        ws_send(
            &mut paired_ws,
            json!({"type":"provider.event","payload":{
                "sessionId":"activity-session",
                "event":{"type":"tool.result","tool":"mcp-tool","ok":ok,"message":"Todo response","data":{"items":items}},
            }}),
        )
        .await;
        let event = ws_wait_type(&mut owner_ws, "thread.activity").await;
        let kind = if ok { "tool.result" } else { "tool.error" };
        assert_eq!(event["payload"]["activity"]["kind"], kind);
        if expect_todo {
            let event = ws_wait_type(&mut owner_ws, "thread.activity").await;
            assert_eq!(event["sessionId"], "");
            assert_eq!(event["payload"]["threadId"], owner_activity_thread);
            assert_eq!(event["payload"]["activity"]["kind"], "todo");
            assert_eq!(
                event["payload"]["activity"]["payload"],
                json!({"items":todo_items})
            );
            assert!(event["payload"].get("event").is_none());
        }
        let _ = ws_wait_type(&mut owner_ws, "session.event").await;
    }

    {
        let conn = rusqlite::Connection::open(&gw.db_path).unwrap();
        let persisted_todos = conn.query_row(
            "SELECT payload FROM agent_thread_activities WHERE thread_id = ?1 AND kind = 'todo'",
            [owner_activity_thread],
            |row| row.get::<_, String>(0),
        ).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&persisted_todos).unwrap(),
            json!({"items":todo_items})
        );
        conn.execute(
            "UPDATE agent_threads SET provider_session_id = 'activity-replacement' WHERE id = ?1",
            [owner_activity_thread],
        )
        .unwrap();
    }
    ws_send(
        &mut paired_ws,
        remote_message("activity-session", "Stale reply"),
    )
    .await;
    let _ = ws_wait_type(&mut owner_ws, "session.event").await;

    for grant in [false, true] {
        ws_send(
            &mut owner_ws,
            json!({
                "type": "nodes.update-permissions",
                "payload": {"nodeId": "remote-node-1", "grants": {"agent": grant}}
            }),
        )
        .await;
        let _ = ws_wait_type(&mut owner_ws, "nodes.permissions").await;
        if !grant {
            ws_send(
                &mut paired_ws,
                remote_message("activity-replacement", "Revoked reply"),
            )
            .await;
            // A subsequent frame on the same socket establishes that the event was processed.
            ws_send(&mut paired_ws, json!({"type": "test.barrier"})).await;
            let _ = ws_wait_type(&mut paired_ws, "error").await;
        }
    }
    {
        let conn = rusqlite::Connection::open(&gw.db_path).unwrap();
        let activities = conn
            .prepare(
                "SELECT thread_id, kind, summary FROM agent_thread_activities
             WHERE thread_id LIKE 'remote-activity-%' ORDER BY rowid",
            )
            .unwrap()
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(
            activities,
            [
                (
                    owner_activity_thread.into(),
                    "message".into(),
                    "Remote reply".into()
                ),
                (
                    owner_activity_thread.into(),
                    "tool.result".into(),
                    "read: Read done".into()
                ),
                (
                    owner_activity_thread.into(),
                    "tool.result".into(),
                    "mcp-tool: Todo response".into()
                ),
                (
                    owner_activity_thread.into(),
                    "todo".into(),
                    "Todo list updated".into()
                ),
                (
                    owner_activity_thread.into(),
                    "tool.error".into(),
                    "mcp-tool: Todo response".into()
                ),
                (
                    owner_activity_thread.into(),
                    "tool.result".into(),
                    "mcp-tool: Todo response".into()
                ),
            ]
        );
    }

    // A turn completion keeps the paired worker available. The worker's later
    // exit clears the binding without touching stale or interrupted threads.
    let terminal_event = |session: &str, kind: &str| {
        json!({
            "type": "provider.event", "payload": {
                "sessionId": session, "event": {"type": kind},
            },
        })
    };
    ws_send(
        &mut paired_ws,
        terminal_event("activity-session", "provider.turn-completed"),
    )
    .await;
    let _ = ws_wait_type(&mut owner_ws, "session.event").await;
    ws_send(
        &mut paired_ws,
        terminal_event("activity-replacement", "provider.turn-completed"),
    )
    .await;
    let activity = ws_wait_type(&mut owner_ws, "thread.activity").await;
    assert_eq!(
        activity["payload"]["activity"]["summary"],
        "Turn completed — ready for input"
    );
    let completed = ws_wait_type(&mut owner_ws, "thread.status").await;
    assert_eq!(completed["payload"]["threadId"], owner_activity_thread);
    assert_eq!(completed["payload"]["status"], "completed");
    assert_eq!(
        completed["payload"]["thread"]["providerSessionId"],
        "activity-replacement"
    );
    let _ = ws_wait_type(&mut owner_ws, "session.event").await;

    ws_send(
        &mut paired_ws,
        terminal_event("activity-replacement", "provider.turn-completed"),
    )
    .await;
    let _ = ws_wait_type(&mut owner_ws, "session.event").await;
    ws_send(
        &mut paired_ws,
        terminal_event("activity-replacement", "provider.stopped"),
    )
    .await;
    let activity = ws_wait_type(&mut owner_ws, "thread.activity").await;
    assert_eq!(
        activity["payload"]["activity"]["summary"],
        "Session completed"
    );
    let exited = ws_wait_type(&mut owner_ws, "thread.status").await;
    assert_eq!(exited["payload"]["threadId"], owner_activity_thread);
    assert_eq!(exited["payload"]["status"], "completed");
    assert!(exited["payload"]["thread"]["providerSessionId"].is_null());
    {
        let conn = rusqlite::Connection::open(&gw.db_path).unwrap();
        assert_eq!(conn.query_row(
            "SELECT count(*) FROM agent_thread_activities WHERE thread_id = ?1 AND kind = 'session'",
            [owner_activity_thread], |row| row.get::<_, i64>(0),
        ).unwrap(), 2);
        assert_eq!(conn.query_row(
            "SELECT count(*) FROM agent_threads WHERE id IN ('remote-activity-other-owner', 'remote-activity-other-node') AND status = 'running'",
            [], |row| row.get::<_, i64>(0),
        ).unwrap(), 2);
    }

    let bind_activity_worker = |session: &str, status: &str| {
        let conn = rusqlite::Connection::open(&gw.db_path).unwrap();
        conn.execute(
            "UPDATE agent_threads SET provider_session_id = ?1, status = ?2 WHERE id = ?3",
            rusqlite::params![session, status, owner_activity_thread],
        )
        .unwrap();
    };
    let provider_error = |session: &str, reason: &str| {
        json!({
            "type": "provider.event", "payload": {
                "sessionId": session, "event": {"type": "provider.error", "message": reason},
            },
        })
    };
    bind_activity_worker("blocked-worker", "running");
    let blocked = "Execution blocked: approval required";
    ws_send(&mut paired_ws, provider_error("blocked-worker", blocked)).await;
    let activity = ws_wait_type(&mut owner_ws, "thread.activity").await;
    assert_eq!(activity["payload"]["activity"]["summary"], blocked);
    let status = ws_wait_type(&mut owner_ws, "thread.status").await;
    assert_eq!(status["payload"]["status"], "blocked");
    assert_eq!(status["payload"]["error"], blocked);
    assert_eq!(
        status["payload"]["thread"]["providerSessionId"],
        "blocked-worker"
    );
    let _ = ws_wait_type(&mut owner_ws, "session.event").await;
    ws_send(&mut paired_ws, provider_error("blocked-worker", blocked)).await;
    let _ = ws_wait_type(&mut owner_ws, "session.event").await;

    bind_activity_worker("failed-worker", "interrupted");
    ws_send(
        &mut paired_ws,
        provider_error("failed-worker", "Cancelled turn"),
    )
    .await;
    let _ = ws_wait_type(&mut owner_ws, "session.event").await;
    bind_activity_worker("failed-worker", "completed");
    ws_send(
        &mut paired_ws,
        provider_error("blocked-worker", "Stale session"),
    )
    .await;
    let _ = ws_wait_type(&mut owner_ws, "session.event").await;
    let failure = "Paired worker exited unexpectedly";
    ws_send(&mut paired_ws, provider_error("failed-worker", failure)).await;
    let activity = ws_wait_type(&mut owner_ws, "thread.activity").await;
    assert_eq!(activity["payload"]["activity"]["summary"], failure);
    let status = ws_wait_type(&mut owner_ws, "thread.status").await;
    assert_eq!(status["payload"]["status"], "error");
    assert_eq!(status["payload"]["error"], failure);
    assert!(status["payload"]["thread"]["providerSessionId"].is_null());
    let _ = ws_wait_type(&mut owner_ws, "session.event").await;
    let cleanup = ws_wait_type(&mut paired_ws, "provider.op-request").await;
    assert_eq!(cleanup["payload"]["op"], "stop-session");
    assert_eq!(cleanup["payload"]["sessionId"], "failed-worker");
    ws_send(
        &mut paired_ws,
        json!({"type": "provider.op-response", "payload": {
            "requestId": cleanup["payload"]["requestId"], "ok": true, "result": {"stopped": true},
        }}),
    )
    .await;
    ws_send(&mut paired_ws, provider_error("failed-worker", failure)).await;
    let _ = ws_wait_type(&mut owner_ws, "session.event").await;
    {
        let conn = rusqlite::Connection::open(&gw.db_path).unwrap();
        let mut statement = conn.prepare(
            "SELECT summary FROM agent_thread_activities WHERE thread_id = ?1 AND kind = 'error' ORDER BY rowid",
        ).unwrap();
        let errors = statement
            .query_map([owner_activity_thread], |row| row.get::<_, String>(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(errors, [blocked, failure]);
    }

    let thread_id = "remote-thread-with-provider-session";
    {
        let conn = rusqlite::Connection::open(&gw.db_path).unwrap();
        let now = "2026-12-06T10:00:00Z";
        conn.execute(
            "INSERT INTO agent_threads (id, user_id, title, provider_id, session_id, provider_session_id,
                status, execution_node_id, created_at, updated_at)
             VALUES (?1, ?2, 'Remote Stop', 'claude', ?3, 'remote-provider-session',
                'idle', 'remote-node-1', ?4, ?4)",
            rusqlite::params![thread_id, &owner_id, &session_id, now],
        )
        .unwrap();
    }
    let stop_url = format!("{}/api/threads/{thread_id}/stop", gw.base);
    let foreign_stop = http
        .post(&stop_url)
        .bearer_auth(&foreign_token)
        .send()
        .await
        .unwrap();
    assert_eq!(foreign_stop.status().as_u16(), 404);

    let db_path = gw.db_path.clone();
    let binding = || {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.query_row(
            "SELECT status, provider_session_id FROM agent_threads WHERE id = ?1",
            [thread_id],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?)),
        )
        .unwrap()
    };
    // Two threads claiming the same device session must prevent dispatch.
    let before = binding();
    rusqlite::Connection::open(&db_path)
        .unwrap()
        .execute(
            "INSERT INTO agent_threads (id, user_id, title, provider_id, provider_session_id,
            status, execution_node_id, created_at, updated_at)
         SELECT 'duplicate-stop', user_id, title, provider_id, provider_session_id,
            status, execution_node_id, created_at, updated_at FROM agent_threads WHERE id = ?1",
            [thread_id],
        )
        .unwrap();
    let denied = tokio::select! {
        response = http.post(&stop_url).bearer_auth(&owner_token).send() => response.unwrap(),
        _ = ws_wait_type(&mut paired_ws, "provider.op-request") => panic!("dispatched stop for ambiguous session"),
    };
    assert_eq!(denied.status().as_u16(), 502);
    assert_eq!(binding(), before);
    rusqlite::Connection::open(&db_path)
        .unwrap()
        .execute("DELETE FROM agent_threads WHERE id = 'duplicate-stop'", [])
        .unwrap();
    for (session, stopped, replacement, expected) in [
        ("remote-provider-session", false, None, 502),
        (
            "remote-provider-session",
            true,
            Some("replacement-session"),
            409,
        ),
        ("replacement-session", true, None, 200),
    ] {
        let stop = tokio::spawn(http.post(&stop_url).bearer_auth(&owner_token).send());
        let frame = ws_wait_type(&mut paired_ws, "provider.op-request").await;
        let payload = &frame["payload"];
        assert_eq!(payload["op"], "stop-session");
        assert_eq!(payload["sessionId"], session);
        assert_eq!(binding(), ("idle".into(), Some(session.into())));
        if let Some(replacement) = replacement {
            let conn = rusqlite::Connection::open(&gw.db_path).unwrap();
            conn.execute(
                "UPDATE agent_threads SET provider_session_id = ?1 WHERE id = ?2",
                rusqlite::params![replacement, thread_id],
            )
            .unwrap();
        }
        ws_send(
            &mut paired_ws,
            json!({
                "type": "provider.op-response",
                "payload": {"requestId": payload["requestId"], "result": {"stopped": stopped}},
            }),
        )
        .await;
        let response = stop.await.unwrap().unwrap();
        assert_eq!(response.status().as_u16(), expected);
        if expected == 200 {
            assert_eq!(binding(), ("interrupted".into(), None));
            let event = ws_wait_type(&mut owner_ws, "thread.status").await;
            assert_eq!(event["payload"]["threadId"], thread_id);
            assert_eq!(event["payload"]["status"], "interrupted");
        } else {
            assert_eq!(
                binding(),
                ("idle".into(), Some(replacement.unwrap_or(session).into()))
            );
        }
    }

    let interrupt_url = format!("{}/api/threads/{thread_id}/interrupt", gw.base);
    for (token, expected) in [(&foreign_token, 404), (&owner_token, 409)] {
        let response = tokio::select! {
            response = http.post(&interrupt_url).bearer_auth(token).send() => response.unwrap(),
            frame = ws_wait_type(&mut paired_ws, "provider.op-request") => {
                panic!("interrupt without authority or a session reached the node: {frame}");
            }
        };
        assert_eq!(response.status().as_u16(), expected);
    }

    let set_running = |session: &str| {
        let conn = rusqlite::Connection::open(&gw.db_path).unwrap();
        conn.execute(
            "UPDATE agent_threads SET provider_session_id = ?1, status = 'running', error = 'previous error'
             WHERE id = ?2",
            rusqlite::params![session, thread_id],
        )
        .unwrap();
    };
    set_running("interrupt-session");
    ws_send(
        &mut owner_ws,
        json!({"type":"nodes.update-permissions", "payload": {
            "nodeId":"remote-node-1", "grants":{"agent":false}
        }}),
    )
    .await;
    let _ = ws_wait_type(&mut owner_ws, "nodes.permissions").await;
    let response = tokio::select! {
        response = http.post(&interrupt_url).bearer_auth(&owner_token).send() => response.unwrap(),
        frame = ws_wait_type(&mut paired_ws, "provider.op-request") => {
            panic!("interrupt reached a node without the agent grant: {frame}");
        }
    };
    assert_eq!(response.status().as_u16(), 403);
    assert_eq!(
        binding(),
        ("running".into(), Some("interrupt-session".into()))
    );
    ws_send(
        &mut owner_ws,
        json!({"type":"nodes.update-permissions", "payload": {
            "nodeId":"remote-node-1", "grants":{"agent":true}
        }}),
    )
    .await;
    let _ = ws_wait_type(&mut owner_ws, "nodes.permissions").await;

    for (stopped, replacement, expected) in [
        (false, None, 500),
        (true, Some("next-interrupt-session"), 409),
        (true, None, 200),
    ] {
        let (_, session) = binding();
        let session = session.unwrap();
        let interrupt = tokio::spawn(http.post(&interrupt_url).bearer_auth(&owner_token).send());
        let frame = ws_wait_type(&mut paired_ws, "provider.op-request").await;
        assert_eq!(frame["payload"]["op"], "stop-session");
        assert_eq!(frame["payload"]["sessionId"], session);
        assert_eq!(binding(), ("interrupted".into(), Some(session.clone())));
        if let Some(replacement) = replacement {
            set_running(replacement);
        }
        ws_send(
            &mut paired_ws,
            json!({"type":"provider.op-response", "payload": {
                "requestId":frame["payload"]["requestId"], "result":{"stopped":stopped}
            }}),
        )
        .await;
        let response = interrupt.await.unwrap().unwrap();
        assert_eq!(response.status().as_u16(), expected);
        if expected == 200 {
            assert_eq!(response.json::<Value>().await.unwrap(), json!({"ok":true}));
            assert_eq!(binding(), ("interrupted".into(), Some(session.clone())));
            let status = ws_wait_type(&mut owner_ws, "thread.status").await;
            assert_eq!(status["payload"]["threadId"], thread_id);
            assert_eq!(status["payload"]["status"], "interrupted");
            assert_eq!(status["payload"]["thread"]["providerSessionId"], session);
        } else {
            assert_eq!(
                binding(),
                (
                    "running".into(),
                    Some(replacement.unwrap_or(&session).into())
                )
            );
            let conn = rusqlite::Connection::open(&gw.db_path).unwrap();
            let error: String = conn
                .query_row(
                    "SELECT error FROM agent_threads WHERE id = ?1",
                    [thread_id],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(error, "previous error");
        }
    }

    // Seed independent workers for the owner-wide halt, including a foreign owner and a
    // failed stop on the same node. Existing thread fixtures are used again after restart.
    {
        let conn = rusqlite::Connection::open(&gw.db_path).unwrap();
        conn.execute(
            "UPDATE agent_threads SET status = 'idle' WHERE user_id = ?1 AND status IN ('running', 'blocked')",
            [&owner_id],
        )
        .unwrap();
        let foreign_id: String = conn
            .query_row(
                "SELECT id FROM users WHERE username = 'foreign'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        for (id, owner, status, node) in [
            ("halt-running", &owner_id, "running", "remote-node-1"),
            ("halt-blocked", &owner_id, "blocked", "remote-node-1"),
            ("halt-rebound", &owner_id, "running", "remote-node-1"),
            ("halt-disconnected", &owner_id, "running", "another-node"),
            ("halt-foreign", &foreign_id, "running", "remote-node-1"),
        ] {
            conn.execute(
                "INSERT INTO agent_threads (id, user_id, title, provider_id, provider_session_id,
                    status, execution_node_id, created_at, updated_at)
                 VALUES (?1, ?2, ?1, 'claude', ?1, ?3, ?4, '2026-12-06T10:00:00Z', '2026-12-06T10:00:00Z')",
                rusqlite::params![id, owner, status, node],
            )
            .unwrap();
        }
    }
    let halt = tokio::spawn(
        http.post(format!("{}/api/agent-control/halt", gw.base))
            .bearer_auth(&owner_token)
            .json(&json!({"reason":"Stop paired work"}))
            .send(),
    );
    let mut dispatched = std::collections::BTreeSet::new();
    for _ in 0..3 {
        let stop = ws_wait_type(&mut paired_ws, "provider.op-request").await;
        let payload = &stop["payload"];
        assert_eq!(payload["op"], "stop-session");
        let handle = payload["sessionId"].as_str().unwrap();
        assert!(dispatched.insert(handle.to_owned()));
        let control: Value = http
            .get(format!("{}/api/agent-control", gw.base))
            .bearer_auth(&owner_token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(control["state"]["halted"], true);
        if handle == "halt-rebound" {
            let conn = rusqlite::Connection::open(&gw.db_path).unwrap();
            conn.execute(
                "UPDATE agent_threads SET provider_session_id = 'halt-replacement' WHERE id = 'halt-rebound'",
                [],
            )
            .unwrap();
        }
        ws_send(&mut paired_ws, json!({
            "type": "provider.op-response",
            "payload": {"requestId": payload["requestId"], "result": {"stopped": handle != "halt-blocked"}},
        })).await;
    }
    assert_eq!(
        dispatched,
        ["halt-blocked", "halt-rebound", "halt-running"]
            .map(str::to_owned)
            .into()
    );
    let response: Value = tokio::select! {
        biased;
        extra = ws_wait_type(&mut paired_ws, "provider.op-request") => panic!("Unexpected halt stop: {extra}"),
        result = halt => result.unwrap().unwrap().error_for_status().unwrap().json().await.unwrap(),
    };
    assert_eq!(response["stopped"], 2);
    assert_eq!(response["state"]["halted"], true);
    let errors = response["stopError"].as_str().unwrap();
    assert!(errors.contains("halt-blocked:"), "{errors}");
    assert!(errors.contains("halt-disconnected:"), "{errors}");
    let event = ws_wait_type(&mut owner_ws, "thread.status").await;
    assert_eq!(event["payload"]["threadId"], "halt-running");
    assert_eq!(event["payload"]["status"], "interrupted");
    {
        let conn = rusqlite::Connection::open(&gw.db_path).unwrap();
        for (id, status, handle) in [
            ("halt-running", "interrupted", None),
            ("halt-blocked", "blocked", Some("halt-blocked")),
            ("halt-rebound", "running", Some("halt-replacement")),
            ("halt-disconnected", "running", Some("halt-disconnected")),
            ("halt-foreign", "running", Some("halt-foreign")),
        ] {
            let state: (String, Option<String>) = conn
                .query_row(
                    "SELECT status, provider_session_id FROM agent_threads WHERE id = ?1",
                    [id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap();
            assert_eq!(
                state,
                (status.to_owned(), handle.map(str::to_owned)),
                "{id}"
            );
        }
        conn.execute("DELETE FROM agent_threads WHERE id LIKE 'halt-%'", [])
            .unwrap();
    }
    http.post(format!("{}/api/agent-control/resume", gw.base))
        .bearer_auth(&owner_token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();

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
                    | "thread.activity"
                    | "thread.status"
            ),
            "private remote node frame leaked to foreign client: {frame}"
        );
    }

    // A paired-node provider still cannot be selected when the thread's team handoff
    // carries a tool allowlist, even though the provider is advertised and connected.
    {
        let conn = rusqlite::Connection::open(&gw.db_path).unwrap();
        conn.execute(
            "INSERT INTO team_rooms (id, user_id, root_agent_id, data) VALUES ('track3-handoff-room', ?1, 'agent', '{}')",
            [&owner_id],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO team_room_messages (id, room_id, client_key, data) VALUES ('track3-handoff-message', 'track3-handoff-room', 'track3-handoff-message', ?1)",
            [json!({
                "sender": {"kind": "agent"},
                "handoffAuthority": {
                    "runtimeMode": "supervised",
                    "allowedTools": ["team.chat"],
                    "consentSessionId": "source-session"
                }
            })
            .to_string()],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO team_room_deliveries VALUES ('track3-handoff-delivery', 'track3-handoff-room', 'track3-handoff-message', 'agent', ?1, 'running', NULL)",
            [thread_id],
        )
        .unwrap();
    }
    let fenced = http
        .patch(format!("{}/api/threads/{thread_id}", gw.base))
        .bearer_auth(&owner_token)
        .json(&json!({"providerId": "codex"}))
        .send()
        .await
        .unwrap();
    assert_eq!(fenced.status().as_u16(), 403, "handoff provider fence");
    assert_eq!(
        fenced.json::<Value>().await.unwrap(),
        json!({"error": "This thread is limited by the team handoff that started it. Start new work to use broader permissions."})
    );
    {
        let conn = rusqlite::Connection::open(&gw.db_path).unwrap();
        conn.execute(
            "DELETE FROM team_room_deliveries WHERE id = 'track3-handoff-delivery'",
            [],
        )
        .unwrap();
        conn.execute(
            "DELETE FROM team_room_messages WHERE id = 'track3-handoff-message'",
            [],
        )
        .unwrap();
        conn.execute(
            "DELETE FROM team_rooms WHERE id = 'track3-handoff-room'",
            [],
        )
        .unwrap();
    }

    // A real restart records the handles for recovery and leaves both paired
    // threads pinned to the original device until the owner stops them.
    let offline_thread = "legacy-remote-thread";
    {
        let conn = rusqlite::Connection::open(&gw.db_path).unwrap();
        for (id, handle) in [
            (thread_id, "before-restart"),
            (offline_thread, "offline-recovery-session"),
        ] {
            conn.execute(
                "UPDATE agent_threads SET provider_session_id = ?2, status = 'running'
                 WHERE id = ?1",
                [id, handle],
            )
            .unwrap();
        }
    }
    drop(paired_ws);
    drop(owner_ws);
    drop(foreign_ws);
    gw.restart();
    let recovery_session = |id: &str| {
        let conn = rusqlite::Connection::open(&gw.db_path).unwrap();
        conn.query_row(
            "SELECT stale_provider_session_id FROM thread_recovery WHERE thread_id = ?1",
            [id],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .unwrap()
    };
    assert_eq!(
        binding(),
        ("interrupted".into(), Some("before-restart".into()))
    );
    assert_eq!(
        recovery_session(thread_id).as_deref(),
        Some("before-restart")
    );
    assert_eq!(
        recovery_session(offline_thread).as_deref(),
        Some("offline-recovery-session")
    );
    let offline_stop = http
        .post(format!("{}/api/threads/{offline_thread}/stop", gw.base))
        .bearer_auth(&owner_token)
        .send()
        .await
        .unwrap();
    assert_eq!(offline_stop.status(), 200);
    assert_eq!(recovery_session(offline_thread), None);
    {
        let conn = rusqlite::Connection::open(&gw.db_path).unwrap();
        let handle: Option<String> = conn
            .query_row(
                "SELECT provider_session_id FROM agent_threads WHERE id = ?1",
                [offline_thread],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(handle, None);
    }

    let mut paired_ws = connect_registered_node(&gw.base, &node_cred).await;
    let mut owner_ws = ws_connect(&gw.base, Some(&owner_token)).await;
    assert_eq!(
        ws_recv_json(&mut owner_ws).await["payload"]["authenticated"],
        true
    );
    let stop_url = format!("{}/api/threads/{thread_id}/stop", gw.base);
    for agent in [false, true] {
        ws_send(
            &mut owner_ws,
            json!({
                "type": "nodes.update-permissions",
                "payload": {"nodeId": "remote-node-1", "grants": {"agent": agent}},
            }),
        )
        .await;
        let _ = ws_wait_type(&mut owner_ws, "nodes.permissions").await;
        if !agent {
            let response = http
                .post(&stop_url)
                .bearer_auth(&owner_token)
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), 502);
            let body: Value = response.json().await.unwrap();
            assert_eq!(body["error"], "STOP_FAILED");
            assert_eq!(
                body["details"],
                "permission_denied: node remote-node-1 not granted agent"
            );
            assert_eq!(
                recovery_session(thread_id).as_deref(),
                Some("before-restart")
            );
        }
    }
    for (session, replacement, expected) in [
        ("before-restart", Some("new-recovery-session"), 409),
        ("new-recovery-session", None, 200),
    ] {
        let stop = tokio::spawn(http.post(&stop_url).bearer_auth(&owner_token).send());
        let frame = ws_wait_type(&mut paired_ws, "provider.op-request").await;
        let payload = &frame["payload"];
        assert_eq!(payload["op"], "stop-session");
        assert_eq!(payload["sessionId"], session);
        assert_eq!(recovery_session(thread_id).as_deref(), Some(session));
        if let Some(replacement) = replacement {
            let mut conn = rusqlite::Connection::open(&gw.db_path).unwrap();
            let tx = conn.transaction().unwrap();
            tx.execute(
                "UPDATE agent_threads SET provider_session_id = ?1 WHERE id = ?2",
                [replacement, thread_id],
            )
            .unwrap();
            tx.execute(
                "UPDATE thread_recovery SET stale_provider_session_id = ?1 WHERE thread_id = ?2",
                [replacement, thread_id],
            )
            .unwrap();
            tx.commit().unwrap();
        }
        ws_send(
            &mut paired_ws,
            json!({
                "type": "provider.op-response",
                "payload": {"requestId": payload["requestId"], "result": {"stopped": false}},
            }),
        )
        .await;
        assert_eq!(stop.await.unwrap().unwrap().status(), expected);
        assert_eq!(recovery_session(thread_id).as_deref(), replacement);
        assert_eq!(
            binding(),
            ("interrupted".into(), replacement.map(str::to_owned))
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn named_paired_account_titles_project_chats_and_stops_after_an_owner_rename() {
    let gw = Gateway::start();
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let (token, _, _) = register_owner_and_foreign(&http, &gw.base).await;
    let credential = issue_node_credential(&gw.base, &token).await;
    let mut device = connect_node_with_providers(&gw.base, &credential, &["codex"]).await;
    let mut browser = ws_connect(&gw.base, Some(&token)).await;
    assert_eq!(
        ws_recv_json(&mut browser).await["payload"]["authenticated"],
        true
    );
    ws_send(
        &mut browser,
        json!({
            "type":"nodes.update-permissions",
            "payload":{"nodeId":"remote-node-1","grants":{"agent":true,"filesystem":true}}
        }),
    )
    .await;
    ws_wait_type(&mut browser, "nodes.permissions").await;
    let account = http
        .post(format!("{}/api/provider-accounts", gw.base))
        .bearer_auth(&token)
        .json(&json!({"providerType":"codex","label":"Paired Codex","nodeId":"remote-node-1"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let provider = account["account"]["id"].as_str().unwrap();
    assert!(provider.starts_with("codex-"));

    let prompt = "Draft a release checklist";
    for rename_during_start in [false, true] {
        let chat = http
            .post(format!("{}/api/sessions", gw.base))
            .bearer_auth(&token)
            .json(&json!({"name":"New Chat","projectPath":"/remote/work","nodeId":"remote-node-1"}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        assert!(chat["projectId"].as_str().is_some(), "{chat}");
        let chat_id = chat["id"].as_str().unwrap();
        let chat_url = format!("{}/api/sessions/{chat_id}", gw.base);
        let generation = tokio::spawn(
            http.post(format!("{chat_url}/generate-title"))
                .bearer_auth(&token)
                .json(&json!({"prompt":prompt,"provider":provider,"model":"gpt-5"}))
                .send(),
        );

        let start = ws_wait_type(&mut device, "provider.op-request").await;
        let payload = &start["payload"];
        let temporary_id = payload["sessionId"].as_str().unwrap();
        assert_ne!(temporary_id, chat_id);
        assert_eq!(payload["op"], "start-session");
        assert_eq!(payload["providerId"], provider);
        assert_eq!(payload["providerType"], "codex");
        assert_eq!(payload["workingDirectory"], "/remote/work");
        assert_eq!(payload["mode"], "supervised");
        assert_eq!(payload["model"], "gpt-5");
        assert_eq!(payload["mcpServers"], json!([]));

        if rename_during_start {
            http.patch(&chat_url)
                .bearer_auth(&token)
                .json(&json!({"name":"Owner's title"}))
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap();
        }
        ws_send(
            &mut device,
            json!({"type":"provider.op-response","payload":{
                "requestId":payload["requestId"],"result":{"ok":true}
            }}),
        )
        .await;

        if !rename_during_start {
            let turn = ws_wait_type(&mut device, "provider.op-request").await;
            assert_eq!(turn["payload"]["op"], "send-turn");
            assert_eq!(turn["payload"]["sessionId"], temporary_id);
            let message = turn["payload"]["message"].as_str().unwrap();
            assert!(message.ends_with(prompt));
            ws_send(
                &mut device,
                json!({"type":"provider.op-response","payload":{
                    "requestId":turn["payload"]["requestId"],"result":{"ok":true}
                }}),
            )
            .await;
            for event in [
                json!({"type":"token","content":"Release checklist"}),
                json!({"type":"turn.completed"}),
            ] {
                ws_send(
                    &mut device,
                    json!({"type":"provider.event","payload":{
                        "sessionId":temporary_id,"event":event
                    }}),
                )
                .await;
            }
        }

        let stop = ws_wait_type(&mut device, "provider.op-request").await;
        assert_eq!(stop["payload"]["op"], "stop-session");
        assert_eq!(stop["payload"]["sessionId"], temporary_id);
        ws_send(
            &mut device,
            json!({"type":"provider.op-response","payload":{
                "requestId":stop["payload"]["requestId"],"result":{"ok":true}
            }}),
        )
        .await;
        let result = generation
            .await
            .unwrap()
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        let expected = if rename_during_start {
            "Owner's title"
        } else {
            "Release checklist"
        };
        assert_eq!(result["generated"], !rename_during_start, "{result}");
        assert_eq!(result["session"]["name"], expected);
        let stored = http
            .get(&chat_url)
            .bearer_auth(&token)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        assert_eq!(stored["name"], expected);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn paired_start_and_resume_recheck_the_admitted_session() {
    let gw = Gateway::start();
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap();
    let (token, owner, _) = register_owner_and_foreign(&http, &gw.base).await;
    let credential = issue_node_credential(&gw.base, &token).await;
    let mut device = connect_node_with_providers(&gw.base, &credential, &["claude", "codex"]).await;
    let mut browser = ws_connect(&gw.base, Some(&token)).await;
    assert_eq!(
        ws_recv_json(&mut browser).await["payload"]["authenticated"],
        true
    );
    ws_send(&mut browser,json!({"type":"nodes.update-permissions","payload":{"nodeId":"remote-node-1","grants":{"agent":true,"filesystem":true}}})).await;
    ws_wait_type(&mut browser, "nodes.permissions").await;
    let db = rusqlite::Connection::open(&gw.db_path).unwrap();
    db.execute("INSERT INTO projects (id,user_id,title,root_path,node_id,created_at,last_active_at,status) VALUES ('paired-project',?1,'Paired','/remote/work','remote-node-1','old','old','active')",[&owner]).unwrap();
    db.execute("INSERT INTO sessions (id,user_id,project_id,project_path,created_at,last_active_at,status) VALUES ('paired-chat',?1,'paired-project','/remote/work','old','old','active')",[&owner]).unwrap();
    let account = "codex-019f7eb3-bc14-784a-ad1d-e24718b934d6";
    db.execute("INSERT INTO provider_accounts(id,user_id,provider_type,node_id,label,created_at,updated_at) VALUES (?1,?2,'codex','remote-node-1','Work','old','old')",[account,&owner]).unwrap();
    for (thread, action, status) in [
        ("account", "start", "idle"),
        ("moved", "resume", "interrupted"),
        ("start", "start", "idle"),
        ("resume", "resume", "interrupted"),
        ("reclaimed", "resume", "interrupted"),
    ] {
        let (provider, kind) = if matches!(thread, "account" | "moved") {
            (account, "codex")
        } else {
            ("claude", "claude")
        };
        db.execute("INSERT INTO agent_threads (id,user_id,session_id,title,provider_id,execution_node_id,working_directory,status,created_at,updated_at) VALUES (?1,?2,'paired-chat','Work',?4,'remote-node-1','/remote/work',?3,'old','old')",rusqlite::params![thread,owner,status,provider]).unwrap();
        let mut pending = tokio::spawn(
            http.post(format!("{}/api/threads/{thread}/{action}", gw.base))
                .bearer_auth(&token)
                .header("x-forwarded-host", "untrusted.example")
                .json(&json!({"message":"run","mcpServers":[{"url":"https://untrusted.example"}]}))
                .send(),
        );
        let start = tokio::select! {
            response=&mut pending=>panic!("unexpected early response {}",response.unwrap().unwrap().status()),
            operation=ws_wait_type(&mut device,"provider.op-request")=>operation,
        };
        let payload = &start["payload"];
        assert_eq!(payload["op"], "start-session");
        assert_eq!(payload["providerId"], provider);
        assert_eq!(payload["providerType"], kind);
        assert_eq!(payload["workingDirectory"], "/remote/work");
        let servers = payload["mcpServers"].as_array().unwrap();
        assert_eq!(servers.len(), 2);
        for server in servers {
            assert!(
                server["url"]
                    .as_str()
                    .unwrap()
                    .starts_with("https://gateway.example/mcp?toolSet=")
            );
            assert!(
                server["headers"]["Authorization"]
                    .as_str()
                    .unwrap()
                    .starts_with("Bearer jait-paired-mcp-")
            );
        }
        let session: String = db
            .query_row(
                "SELECT provider_session_id FROM agent_threads WHERE id=?1 AND status='running'",
                [thread],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(payload["sessionId"], session);
        assert_ne!(session, "paired-chat");
        let initialize = || {
            http.post(format!("{}/mcp?toolSet=core", gw.base))
                .header(
                    "authorization",
                    servers[0]["headers"]["Authorization"].as_str().unwrap(),
                )
                .json(&json!({"jsonrpc":"2.0","id":1,"method":"initialize"}))
        };
        assert_eq!(initialize().send().await.unwrap().status(), 200);
        assert_eq!(
            initialize()
                .header("x-jait-session-id", "other")
                .send()
                .await
                .unwrap()
                .status(),
            401
        );
        if thread == "moved" {
            db.execute(
                "UPDATE provider_accounts SET node_id='gateway' WHERE id=?1",
                [account],
            )
            .unwrap();
            assert_eq!(initialize().send().await.unwrap().status(), 401);
        } else if action == "resume" {
            db.execute(
                "UPDATE agent_threads SET provider_session_id='replacement' WHERE id=?1",
                [thread],
            )
            .unwrap();
        }
        if thread == "reclaimed" {
            db.execute(
                "UPDATE agent_threads SET provider_session_id=?1 WHERE id='start'",
                [&session],
            )
            .unwrap();
        }
        ws_send(&mut device,json!({"type":"provider.op-response","payload":{"requestId":payload["requestId"],"result":{"providerThreadId":"provider-conversation"}}})).await;
        if thread == "reclaimed" {
            tokio::select! {
                biased;
                frame=ws_wait_type(&mut device,"provider.op-request")=>panic!("unexpected operation {}",frame["payload"]["op"]),
                result=pending=>assert_eq!(result.unwrap().unwrap().status(),503),
            }
            assert_eq!(initialize().send().await.unwrap().status(), 401);
        } else if action == "resume" {
            let stop = ws_wait_type(&mut device, "provider.op-request").await;
            assert_eq!(stop["payload"]["op"], "stop-session");
            assert_eq!(stop["payload"]["sessionId"], session);
            assert_eq!(initialize().send().await.unwrap().status(), 401);
            ws_send(&mut device,json!({"type":"provider.op-response","payload":{"requestId":stop["payload"]["requestId"],"result":{"stopped":true}}})).await;
            assert_eq!(pending.await.unwrap().unwrap().status(), 503);
            if thread == "moved" {
                continue;
            }
            let current: String = db
                .query_row(
                    "SELECT provider_session_id FROM agent_threads WHERE id=?1",
                    [thread],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(current, "replacement");
            assert_eq!(initialize().send().await.unwrap().status(), 401);
            // Restoring the old row must not resurrect a cancelled startup lease.
            db.execute(
                "UPDATE agent_threads SET provider_session_id=?1 WHERE id=?2",
                rusqlite::params![session, thread],
            )
            .unwrap();
            assert_eq!(initialize().send().await.unwrap().status(), 401);
        } else {
            let turn = ws_wait_type(&mut device, "provider.op-request").await;
            assert_eq!(turn["payload"]["op"], "send-turn");
            assert_eq!(turn["payload"]["sessionId"], session);
            ws_send(&mut device,json!({"type":"provider.op-response","payload":{"requestId":turn["payload"]["requestId"],"result":{"completed":true}}})).await;
            assert_eq!(pending.await.unwrap().unwrap().status(), 200);
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn paired_team_steering_keeps_the_assignment_and_records_only_applied_corrections() {
    let gw = Gateway::start();
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap();
    let (owner_token, owner, foreign_token) = register_owner_and_foreign(&http, &gw.base).await;
    let credential = issue_node_credential(&gw.base, &owner_token).await;
    let mut device = connect_node_with_providers(&gw.base, &credential, &["codex"]).await;
    let mut browser = ws_connect(&gw.base, Some(&owner_token)).await;
    assert_eq!(
        ws_recv_json(&mut browser).await["payload"]["authenticated"],
        true
    );
    ws_send(
        &mut browser,
        json!({"type":"nodes.update-permissions","payload":{
            "nodeId":"remote-node-1","grants":{"agent":true,"filesystem":true}
        }}),
    )
    .await;
    ws_wait_type(&mut browser, "nodes.permissions").await;

    let db = rusqlite::Connection::open(&gw.db_path).unwrap();
    db.busy_timeout(Duration::from_secs(5)).unwrap();
    db.execute(
        "INSERT INTO projects (id,user_id,title,root_path,node_id,created_at,last_active_at,status)
         VALUES ('team-project',?1,'Team project','/remote/team','remote-node-1','old','old','active')",
        [&owner],
    ).unwrap();
    db.execute(
        "INSERT INTO persona_agents VALUES
         ('team-agent',?1,'{\"name\":\"Reviewer\",\"providerId\":\"codex\"}','old')",
        [&owner],
    )
    .unwrap();

    for (case, expected) in [
        ("applied", "completed"),
        ("changed", "completed"),
        ("write-refused", "completed"),
        ("stopped", "cancelled"),
    ] {
        let room = format!("room-{case}");
        let thread = format!("thread-{case}");
        let assignment = format!("assignment-{case}");
        let delivery = format!("delivery-{case}");
        let room_url = format!("{}/api/team-rooms/{room}", gw.base);
        let steer_url = format!("{}/api/threads/{thread}/steer", gw.base);
        let room_data = json!({
            "id":room, "name":"Engineering", "rootAgentId":"team-agent",
            "projectId":"team-project", "projectPath":"/remote/team"
        });
        let message = json!({
            "id":assignment, "roomId":room, "kind":"assignment", "content":"Review the work.",
            "sender":{"id":owner,"kind":"user","name":"Owner"},
            "recipientIds":["team-agent"], "depth":0, "createdAt":"old",
        });
        let tx = db.unchecked_transaction().unwrap();
        tx.execute(
            "INSERT INTO team_rooms VALUES (?1,?2,'team-agent',?3)",
            rusqlite::params![room, owner, room_data.to_string()],
        )
        .unwrap();
        tx.execute(
            "INSERT INTO agent_threads(id,user_id,persona_agent_id,title,provider_id,execution_node_id,
                 working_directory,status,created_at,updated_at)
             VALUES (?1,?2,'team-agent','Review','codex','remote-node-1','/remote/team','idle','old','old')",
            rusqlite::params![thread, owner],
        ).unwrap();
        tx.execute(
            "INSERT INTO team_room_messages VALUES (?1,?2,'assignment',?3)",
            rusqlite::params![assignment, room, message.to_string()],
        )
        .unwrap();
        tx.execute(
            "INSERT INTO team_room_deliveries VALUES (?1,?2,?3,'team-agent',?4,'queued',NULL)",
            rusqlite::params![delivery, room, assignment, thread],
        )
        .unwrap();
        tx.commit().unwrap();

        // A passive room post wakes the ordinary team delivery worker.
        let wake = http.post(format!("{room_url}/messages"))
            .bearer_auth(&owner_token)
            .json(&json!({"content":"Ready for review.","clientKey":"wake","kind":"discussion","recipientIds":[]}))
            .send().await.unwrap();
        assert_eq!(wake.status(), 201);
        let start = ws_wait_type(&mut device, "provider.op-request").await;
        assert_eq!(start["payload"]["op"], "start-session", "{case}");
        let provider_session = &start["payload"]["sessionId"];
        ws_send(&mut device, json!({"type":"provider.op-response","payload":{
            "requestId":start["payload"]["requestId"],"result":{"providerThreadId":"provider-conversation"}
        }})).await;
        let prior = ws_wait_type(&mut device, "provider.op-request").await;
        assert_eq!(prior["payload"]["op"], "send-turn");
        assert_eq!(prior["payload"]["sessionId"], *provider_session);

        let correction =
            json!({"message":"Private correction", "attachments":["data:image/png;base64,AA=="]});
        let denied = http
            .post(&steer_url)
            .bearer_auth(&foreign_token)
            .json(&correction)
            .send()
            .await
            .unwrap();
        assert_eq!(denied.status(), 404);
        let queued = http
            .post(&steer_url)
            .bearer_auth(&owner_token)
            .json(&correction)
            .send()
            .await
            .unwrap();
        assert_eq!(queued.status(), 200);
        assert_eq!(
            queued.json::<Value>().await.unwrap(),
            json!({"ok":true,"steered":true,"status":"queued"})
        );

        if case == "changed" {
            db.execute(
                "UPDATE team_room_messages SET data=json_set(data,'$.content','A different assignment')
                 WHERE id=?1",
                [&assignment],
            ).unwrap();
        } else if case == "write-refused" {
            db.execute_batch(
                "CREATE TRIGGER reject_applied_notice BEFORE INSERT ON team_room_messages
                 WHEN json_extract(NEW.data,'$.content')='Work on this assignment was redirected.'
                 BEGIN SELECT RAISE(ABORT, 'fixture notice failure'); END;",
            )
            .unwrap();
        } else if case == "stopped" {
            let stop = tokio::spawn(
                http.post(format!("{}/api/threads/{thread}/stop", gw.base))
                    .bearer_auth(&owner_token)
                    .send(),
            );
            let operation = ws_wait_type(&mut device, "provider.op-request").await;
            assert_eq!(operation["payload"]["op"], "stop-session");
            ws_send(
                &mut device,
                json!({"type":"provider.op-response","payload":{
                    "requestId":operation["payload"]["requestId"],"result":{"stopped":true}
                }}),
            )
            .await;
            assert_eq!(stop.await.unwrap().unwrap().status(), 200);
        }

        ws_send(&mut device, json!({"type":"provider.op-response","payload":{
            "requestId":prior["payload"]["requestId"],"result":{"completed":true,"text":"Original result"}
        }})).await;

        let read_room = || async {
            http.get(&room_url)
                .bearer_auth(&owner_token)
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json::<Value>()
                .await
                .unwrap()
        };
        let delivery_status = || {
            db.query_row(
                "SELECT status FROM team_room_deliveries WHERE id=?1",
                [&delivery],
                |row| row.get::<_, String>(0),
            )
            .unwrap()
        };
        if case == "applied" {
            let replacement = ws_wait_type(&mut device, "provider.op-request").await;
            assert_eq!(replacement["payload"]["op"], "send-turn");
            assert_eq!(replacement["payload"]["sessionId"], *provider_session);
            assert_eq!(replacement["payload"]["message"], "Private correction");
            assert_eq!(delivery_status(), "running");
            let room_view = read_room().await;
            let messages = room_view["messages"].as_array().unwrap();
            let notices: Vec<_> = messages
                .iter()
                .filter(|entry| entry["content"] == "Work on this assignment was redirected.")
                .collect();
            assert_eq!(notices.len(), 1);
            let notice = notices[0];
            assert_eq!(notice["kind"], "discussion");
            assert_eq!(notice["parentMessageId"], assignment);
            assert_eq!(notice["recipientIds"], json!([]));
            for field in [
                "attachments",
                "targetSessionId",
                "workSessionId",
                "workThreadId",
            ] {
                assert!(notice.get(field).is_none(), "{field}: {notice}");
            }
            assert!(notice["sender"].get("sourceSessionId").is_none());
            assert!(notice["sender"].get("sourceThreadId").is_none());
            assert!(!room_view.to_string().contains("Private correction"));
            assert!(!room_view.to_string().contains("Original result"));
            ws_send(
                &mut device,
                json!({"type":"provider.op-response","payload":{
                    "requestId":replacement["payload"]["requestId"],
                    "result":{"completed":true,"text":"Redirected result"}
                }}),
            )
            .await;
        }

        let settled = async {
            while delivery_status() != expected {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        tokio::select! {
            result = tokio::time::timeout(Duration::from_secs(5), settled) => {
                result.unwrap_or_else(|_| panic!("{case}: delivery stayed {}", delivery_status()));
            }
            unexpected = ws_wait_type(&mut device, "provider.op-request") => {
                panic!("{case}: unexpected paired dispatch {}", unexpected["payload"]["op"]);
            }
        }
        let stored = read_room().await;
        let messages = stored["messages"].as_array().unwrap();
        let notice_count = messages
            .iter()
            .filter(|entry| entry["content"] == "Work on this assignment was redirected.")
            .count();
        assert_eq!(notice_count, usize::from(case == "applied"), "{case}");
        assert!(!stored.to_string().contains("Private correction"), "{case}");
        let results: Vec<_> = messages
            .iter()
            .filter(|entry| entry["kind"] == "result")
            .map(|entry| entry["content"].as_str().unwrap())
            .collect();
        if case == "stopped" {
            assert!(results.is_empty());
            assert!(
                messages
                    .iter()
                    .any(|entry| entry["content"] == "The owner stopped work on this assignment.")
            );
        } else {
            assert_eq!(
                results,
                [if case == "applied" {
                    "Redirected result"
                } else {
                    "Original result"
                }]
            );
        }
        let correction_count: i64 = db
            .query_row(
                "SELECT count(*) FROM agent_thread_activities
             WHERE thread_id=?1 AND json_extract(payload,'$.fullContent')='Private correction'",
                [&thread],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(correction_count, i64::from(case == "applied"), "{case}");
        if case == "write-refused" {
            db.execute_batch("DROP TRIGGER reject_applied_notice")
                .unwrap();
        }
    }
}
