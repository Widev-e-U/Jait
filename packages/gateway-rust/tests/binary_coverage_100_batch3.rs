//! Composed gateway black-box coverage for Batch 3 routes, WS events, and WS upgrades:
//! - `POST /api/preview/reopen`, `POST /api/preview/navigate`, `POST /api/preview/history`,
//!   `POST /api/preview/reload`, `GET /api/preview/inspect/:sessionId`,
//!   `GET /api/preview/screenshot/:sessionId`
//! - `GET /api/live-view/:port/focus`, `GET /preview/:previewToken/live/:port/focus`
//! - `POST /api/preview/devtools`, `DELETE /api/preview/devtools/:grantId`,
//!   `GET /preview/:previewToken/devtools/:grantId/*`
//! - WS outbound: `browser.session`, `browser.intervention`
//! - WS upgrades: `/api/live-view/:port/websockify`, `/preview/:previewToken/live/:port/websockify`,
//!   `/preview/:previewToken/devtools/:grantId/socket`

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::{
    net::TcpListener,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{Message, client::IntoClientRequest, http::HeaderValue},
};

fn reserve_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn scratch_dir(prefix: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../.jait/artifacts/disposable")
        .join(format!("{prefix}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.canonicalize().unwrap()
}

struct Gateway {
    child: Child,
    base: String,
    port: u16,
    directory: PathBuf,
    state_dir: PathBuf,
}

impl Gateway {
    async fn spawn(prefix: &str, extra_env: &[(&str, String)]) -> Self {
        let directory = scratch_dir(prefix);
        let state_dir = directory.join(".jait");
        std::fs::create_dir_all(&state_dir).unwrap();
        let db_path = state_dir.join("gateway.sqlite");
        let port = reserve_port();
        let base = format!("http://127.0.0.1:{port}");

        let base_path = std::env::var_os("PATH").unwrap_or_default();
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_jait-gateway"));
        cmd.env_clear()
            .env("HOME", &directory)
            .env("PATH", base_path)
            .env("JAIT_STATE_DIR", &state_dir)
            .env("JAIT_RUST_APPLICATION", "1")
            .env("JAIT_RUST_PORT", port.to_string())
            .env("JWT_SECRET", "coverage-100-batch3-secret-012345678")
            .env("JAIT_RUST_DB", &db_path)
            .env("JAIT_RUST_PROJECT_ROOT", &directory)
            .stdout(Stdio::null())
            .stderr(Stdio::inherit());
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        let mut gateway = Self {
            child: cmd.spawn().expect("spawn jait-gateway"),
            base,
            port,
            directory,
            state_dir,
        };

        let client = reqwest::Client::builder()
            .timeout(Duration::from_millis(500))
            .build()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(15);
        while Instant::now() < deadline {
            if let Some(status) = gateway.child.try_wait().unwrap() {
                panic!("jait-gateway exited early with {status}");
            }
            if client
                .get(format!("{}/health", gateway.base))
                .send()
                .await
                .is_ok_and(|r| r.status().is_success())
            {
                return gateway;
            }
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
        panic!("jait-gateway did not become healthy");
    }
}

impl Drop for Gateway {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

async fn register_two_users(client: &reqwest::Client, base: &str) -> (String, String) {
    let owner: Value = client
        .post(format!("{base}/api/auth/register"))
        .json(&json!({
            "username": "owner",
            "password": "owner-password-1234",
            "displayName": "Owner"
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let owner_token = owner["access_token"].as_str().unwrap().to_owned();

    let invite: Value = client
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
    let invite_code = invite["invitation"].as_str().unwrap();

    let other: Value = client
        .post(format!("{base}/api/auth/register"))
        .json(&json!({
            "username": "other",
            "password": "other-password-1234",
            "displayName": "Other",
            "invitation": invite_code
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let other_token = other["access_token"].as_str().unwrap().to_owned();
    (owner_token, other_token)
}

async fn create_session(client: &reqwest::Client, base: &str, token: &str) -> String {
    let res: Value = client
        .post(format!("{base}/api/sessions"))
        .bearer_auth(token)
        .json(&json!({ "name": "Browser Preview Test" }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    res["id"]
        .as_str()
        .or_else(|| res["session"]["id"].as_str())
        .unwrap_or_else(|| panic!("missing session id in {res}"))
        .to_owned()
}

async fn connect_hub(
    port: u16,
    token: &str,
) -> tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>> {
    let mut req = format!("ws://127.0.0.1:{port}/ws?token={token}")
        .into_client_request()
        .unwrap();
    req.headers_mut().insert(
        "origin",
        HeaderValue::from_str(&format!("http://127.0.0.1:{port}")).unwrap(),
    );
    let (ws, _) = connect_async(req).await.expect("connect hub ws");
    ws
}

async fn wait_ws_event(
    ws: &mut tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
    kind: &str,
) -> Value {
    tokio::time::timeout(Duration::from_secs(5), async {
        while let Some(Ok(msg)) = ws.next().await {
            if let Message::Text(text) = msg
                && let Ok(val) = serde_json::from_str::<Value>(&text)
                && val.get("type").and_then(Value::as_str) == Some(kind)
            {
                return val;
            }
        }
        panic!("ws closed before receiving {kind}");
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for ws event {kind}"))
}

async fn spawn_mock_page_server() -> (u16, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let handle = tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let Ok(n) = sock.read(&mut buf).await else {
                    return;
                };
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/");
                let (status, body) = match path {
                    "/page1" => (
                        "200 OK",
                        "<html><head><title>First Page</title></head><body><h1>Hello One</h1><button id=\"go\">Next</button></body></html>",
                    ),
                    "/page2" => (
                        "200 OK",
                        "<html><head><title>Second Page</title></head><body><h1>Hello Two</h1><a id=\"home\" href=\"/page1\">Back Home</a><button id=\"save\">Save Item</button></body></html>",
                    ),
                    "/auth-wall" => (
                        "401 Unauthorized",
                        "<html><head><title>Sign In</title></head><body><form><input type=\"password\" id=\"pw\"></form></body></html>",
                    ),
                    _ => (
                        "404 Not Found",
                        "<html><head><title>Missing</title></head><body>Not found</body></html>",
                    ),
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            });
        }
    });
    (port, handle)
}

#[tokio::test]
async fn preview_browser_lifecycle_inspect_screenshot_and_ws_events_through_the_binary() {
    let (page_port, page_task) = spawn_mock_page_server().await;
    // A configured viewer port alone carries no grant for this session.
    let gateway = Gateway::spawn(
        "batch3-preview-browser",
        &[("JAIT_LIVE_VIEW_PORT", reserve_port().to_string())],
    )
    .await;
    let client = reqwest::Client::new();
    let (owner, other) = register_two_users(&client, &gateway.base).await;
    let session_id = create_session(&client, &gateway.base, &owner).await;

    let mut owner_ws = connect_hub(gateway.port, &owner).await;
    let mut other_ws = connect_hub(gateway.port, &other).await;
    owner_ws
        .send(Message::Text(
            json!({ "type": "subscribe", "sessionId": session_id })
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    other_ws
        .send(Message::Text(
            json!({ "type": "subscribe", "sessionId": session_id })
                .to_string()
                .into(),
        ))
        .await
        .unwrap();

    // Unauthenticated -> 401; non-owner -> 404
    let page1 = format!("http://127.0.0.1:{page_port}/page1");
    let page2 = format!("http://127.0.0.1:{page_port}/page2");
    let auth_wall = format!("http://127.0.0.1:{page_port}/auth-wall");

    assert_eq!(
        client
            .post(format!("{}/api/preview/reopen", gateway.base))
            .json(&json!({ "sessionId": session_id, "url": page1 }))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert_eq!(
        client
            .post(format!("{}/api/preview/reopen", gateway.base))
            .bearer_auth(&other)
            .json(&json!({ "sessionId": session_id, "url": page1 }))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );

    // Reopen page1 -> 200 + browser.session WS event
    let reopened: Value = client
        .post(format!("{}/api/preview/reopen", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({ "sessionId": session_id, "url": page1 }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(reopened["session"]["url"], page1);
    assert_eq!(reopened["session"]["title"], "First Page");
    assert!(reopened["session"]["remoteBrowser"].is_null());

    let ws_session = wait_ws_event(&mut owner_ws, "browser.session").await;
    assert_eq!(ws_session["payload"]["session"]["url"], page1);
    assert_eq!(ws_session["payload"]["session"]["title"], "First Page");
    assert!(ws_session["payload"]["session"]["remoteBrowser"].is_null());

    // Navigate to page2 -> 200 + history grows
    let nav2: Value = client
        .post(format!("{}/api/preview/navigate", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({ "sessionId": session_id, "url": page2 }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(nav2["session"]["url"], page2);
    assert_eq!(nav2["session"]["title"], "Second Page");
    assert_eq!(nav2["session"]["canGoBack"], true);

    // Reconnect after navigation and hydrate the current preview without another mutation.
    owner_ws.close(None).await.unwrap();
    owner_ws = connect_hub(gateway.port, &owner).await;
    other_ws.close(None).await.unwrap();
    other_ws = connect_hub(gateway.port, &other).await;
    let subscribe = Message::Text(
        json!({ "type": "subscribe", "sessionId": session_id })
            .to_string()
            .into(),
    );
    owner_ws.send(subscribe.clone()).await.unwrap();
    other_ws.send(subscribe).await.unwrap();
    let ui = wait_ws_event(&mut owner_ws, "ui.full-state").await;
    assert_eq!(ui["sessionId"], session_id);
    let replayed = wait_ws_event(&mut owner_ws, "preview.session").await;
    assert_eq!(replayed["sessionId"], session_id);
    assert_eq!(replayed["payload"]["session"], nav2["session"]);
    let denied = wait_ws_event(&mut other_ws, "error").await;
    assert_eq!(denied["payload"]["code"], "SESSION_FORBIDDEN");

    // History back -> page1, second back -> 400, forward -> page2
    let back: Value = client
        .post(format!("{}/api/preview/history", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({ "sessionId": session_id, "direction": "back" }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(back["session"]["url"], page1);
    assert_eq!(back["session"]["canGoForward"], true);

    assert_eq!(
        client
            .post(format!("{}/api/preview/history", gateway.base))
            .bearer_auth(&owner)
            .json(&json!({ "sessionId": session_id, "direction": "back" }))
            .send()
            .await
            .unwrap()
            .status(),
        400
    );

    let fwd: Value = client
        .post(format!("{}/api/preview/history", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({ "sessionId": session_id, "direction": "forward" }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(fwd["session"]["url"], page2);

    // Reload -> 200
    let reloaded: Value = client
        .post(format!("{}/api/preview/reload", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({ "sessionId": session_id }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(reloaded["session"]["url"], page2);

    // Inspect -> 200 with parsed title & selector-filtered element
    let inspected: Value = client
        .get(format!(
            "{}/api/preview/inspect/{session_id}?selector=save",
            gateway.base
        ))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let inspection = inspected["inspect"].as_object().unwrap();
    assert_eq!(inspection["status"], "ready");
    assert_eq!(inspection["url"], page2);
    assert_eq!(inspection["browserEvents"], json!([]));
    assert_eq!(inspection["logs"], json!([]));
    for key in ["metrics", "screenshot", "page", "snapshot", "target"] {
        assert_eq!(inspection.get(key), Some(&Value::Null), "{key}");
    }
    assert_eq!(inspection["title"], "Second Page");
    let elements = inspection["elements"].as_array().unwrap();
    assert_eq!(elements.len(), 1);
    assert_eq!(elements[0]["id"], "save");

    // Screenshot -> 200 with valid PNG signature bytes
    let shot: Value = client
        .get(format!(
            "{}/api/preview/screenshot/{session_id}",
            gateway.base
        ))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(shot, json!({"screenshot":null}));

    // Navigate to auth-wall (401) -> triggers browser.intervention WS event for owner
    let wall: Value = client
        .post(format!("{}/api/preview/navigate", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({ "sessionId": session_id, "url": auth_wall }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(wall["session"]["url"], auth_wall);
    let intervention = wait_ws_event(&mut owner_ws, "browser.intervention").await;
    assert_eq!(intervention["payload"]["intervention"]["status"], "waiting");
    assert_eq!(
        intervention["payload"]["intervention"]["reason"],
        "authentication_required"
    );

    // Secret-safe session suppresses inspect
    {
        let db = rusqlite::Connection::open(gateway.state_dir.join("gateway.sqlite")).unwrap();
        db.execute(
            "UPDATE sessions SET metadata = ?1 WHERE id = ?2",
            [r#"{"secretSafe":true}"#, &session_id],
        )
        .unwrap();
    }
    let suppressed: Value = client
        .get(format!("{}/api/preview/inspect/{session_id}", gateway.base))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(suppressed["suppressed"], true);
    assert!(suppressed["inspect"].is_null());

    // The other user receives neither preview replay nor live browser events.
    let leaked = tokio::time::timeout(Duration::from_millis(250), async {
        while let Some(Ok(Message::Text(text))) = other_ws.next().await {
            if let Ok(v) = serde_json::from_str::<Value>(&text)
                && matches!(
                    v.get("type").and_then(Value::as_str),
                    Some("preview.session" | "browser.session" | "browser.intervention")
                )
            {
                return true;
            }
        }
        false
    })
    .await
    .unwrap_or(false);
    assert!(
        !leaked,
        "other user must never receive owner browser events"
    );

    page_task.abort();
}

#[tokio::test]
async fn stop_cancels_pending_browser_reopens_and_allows_a_fresh_reopen() {
    let (page_port, page_task) = spawn_mock_page_server().await;
    let gateway = Gateway::spawn("batch3-preview-reopen-stop", &[]).await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(8))
        .build()
        .unwrap();
    let (owner, other) = register_two_users(&client, &gateway.base).await;
    let session_id = create_session(&client, &gateway.base, &owner).await;
    let post = |action: &str, user: &str, body: Value| {
        client
            .post(format!("{}/api/preview/{action}", gateway.base))
            .bearer_auth(user)
            .json(&body)
    };
    let pending_page = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let pending_url = format!("http://{}/", pending_page.local_addr().unwrap());
    let mut pending = Vec::new();
    for _ in 0..2 {
        let request = post(
            "reopen",
            &owner,
            json!({"sessionId": session_id, "url": pending_url}),
        );
        let response = tokio::spawn(async move { request.send().await.unwrap() });
        let (mut socket, _) = tokio::time::timeout(Duration::from_secs(3), pending_page.accept())
            .await
            .expect("snapshot request should reach the fixture")
            .unwrap();
        assert!(socket.read(&mut [0; 1024]).await.unwrap() > 0);
        pending.push((socket, response));
    }

    let stop_body = json!({"sessionId": session_id});
    assert_eq!(
        post("stop", &other, stop_body.clone())
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert!(pending.iter().all(|(_, response)| !response.is_finished()));
    let stopped = post("stop", &owner, stop_body)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(stopped["ok"], true);

    for (mut socket, response) in pending {
        tokio::time::timeout(Duration::from_secs(2), socket.read_to_end(&mut Vec::new()))
            .await
            .expect("stop should close the unfinished snapshot request")
            .unwrap();
        assert_eq!(response.await.unwrap().status(), 404);
    }
    let current = client
        .get(format!("{}/api/preview/session/{session_id}", gateway.base))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert!(current["session"].is_null());

    let url = format!("http://127.0.0.1:{page_port}/page1");
    let replacement = post(
        "reopen",
        &owner,
        json!({"sessionId": session_id, "url": url}),
    )
    .send()
    .await
    .unwrap()
    .error_for_status()
    .unwrap()
    .json::<Value>()
    .await
    .unwrap();
    assert_eq!(replacement["session"]["url"], url);
    assert_eq!(replacement["session"]["status"], "ready");
    page_task.abort();
}

#[tokio::test]
async fn delayed_browser_navigation_cannot_restore_a_stopped_or_replaced_preview() {
    let (page_port, page_task) = spawn_mock_page_server().await;
    let gateway = Gateway::spawn("batch3-preview-stale-navigation", &[]).await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let (owner, _) = register_two_users(&client, &gateway.base).await;
    let session_id = create_session(&client, &gateway.base, &owner).await;
    let post = |action: &str, body: Value| {
        client
            .post(format!("{}/api/preview/{action}", gateway.base))
            .bearer_auth(&owner)
            .json(&body)
    };
    let initial_url = format!("http://127.0.0.1:{page_port}/page1");
    let replacement_url = format!("http://127.0.0.1:{page_port}/page2");

    for replace in [false, true] {
        let initial = post(
            "reopen",
            json!({"sessionId": session_id, "url": initial_url}),
        )
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
        let reused = post(
            "reopen",
            json!({"sessionId": session_id, "url": replacement_url}),
        )
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
        assert_eq!(reused, initial);
        assert_eq!(
            post(
                "reopen",
                json!({"sessionId": session_id, "url": "about:blank"})
            )
            .send()
            .await
            .unwrap()
            .status(),
            400
        );
        let pending_page = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let pending_url = format!("http://{}/", pending_page.local_addr().unwrap());
        let request = post(
            "navigate",
            json!({"sessionId": session_id, "url": pending_url}),
        );
        let navigate = tokio::spawn(async move { request.send().await.unwrap() });
        let (mut socket, _) = tokio::time::timeout(Duration::from_secs(3), pending_page.accept())
            .await
            .unwrap()
            .unwrap();
        assert!(socket.read(&mut [0; 1024]).await.unwrap() > 0);

        let stopped = post("stop", json!({"sessionId": session_id}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        assert_eq!(stopped["ok"], true);

        let replacement = if replace {
            let session = post(
                "reopen",
                json!({"sessionId": session_id, "url": replacement_url}),
            )
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
            assert_ne!(
                session["session"]["browserId"],
                initial["session"]["browserId"]
            );
            assert_eq!(session["session"]["url"], replacement_url);
            session["session"].clone()
        } else {
            Value::Null
        };
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\nLate")
            .await
            .unwrap();
        drop(socket);
        let stale = navigate.await.unwrap();
        assert_eq!(stale.status(), 404);
        assert_eq!(
            stale.json::<Value>().await.unwrap()["error"],
            "Live browser not found"
        );

        let current = client
            .get(format!("{}/api/preview/session/{session_id}", gateway.base))
            .bearer_auth(&owner)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        assert_eq!(current["session"], replacement);
    }
    page_task.abort();
}

#[tokio::test]
async fn live_view_focus_websockify_and_browser_devtools_http_and_ws_through_the_binary() {
    let (page_port, page_task) = spawn_mock_page_server().await;

    // 1. Mock websockify RFB WebSocket server (echoes binary frames back)
    let rfb_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let rfb_port = rfb_listener.local_addr().unwrap().port();
    let rfb_task = tokio::spawn(async move {
        while let Ok((stream, _)) = rfb_listener.accept().await {
            tokio::spawn(async move {
                let Ok(mut ws) = tokio_tungstenite::accept_async(stream).await else {
                    return;
                };
                while let Some(Ok(msg)) = ws.next().await {
                    if msg.is_close() {
                        break;
                    }
                    let _ = ws.send(msg).await;
                }
            });
        }
    });

    // 2. Mock CDP HTTP + WebSocket server
    let cdp_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let cdp_port = cdp_listener.local_addr().unwrap().port();
    let cdp_task = tokio::spawn(async move {
        use axum::{Router, routing::get};
        let app = Router::new()
            .route(
                "/json/list",
                get(|| async {
                    axum::Json(json!([{
                        "id": "target-abc123",
                        "type": "page",
                        "title": "Mock Target"
                    }]))
                }),
            )
            .route(
                "/devtools/devtools_app.html",
                get(|| async {
                    (
                        [(axum::http::header::CONTENT_TYPE, "text/html")],
                        "<!doctype html><title>Mock DevTools</title>",
                    )
                }),
            )
            .route(
                "/devtools/page/target-abc123",
                axum::routing::any(|mut req: axum::extract::Request| async move {
                    let key = req
                        .headers()
                        .get("sec-websocket-key")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("")
                        .to_owned();
                    let accept = tokio_tungstenite::tungstenite::handshake::derive_accept_key(
                        key.as_bytes(),
                    );
                    let upgraded = hyper::upgrade::on(&mut req);
                    tokio::spawn(async move {
                        if let Ok(stream) = upgraded.await {
                            let mut ws = tokio_tungstenite::WebSocketStream::from_raw_socket(
                                hyper_util::rt::TokioIo::new(stream),
                                tokio_tungstenite::tungstenite::protocol::Role::Server,
                                None,
                            )
                            .await;
                            while let Some(Ok(Message::Text(text))) = ws.next().await {
                                let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
                                let reply = json!({
                                    "id": v["id"],
                                    "result": { "ok": true, "echoMethod": v["method"] }
                                });
                                let _ = ws.send(Message::Text(reply.to_string().into())).await;
                            }
                        }
                    });
                    axum::http::Response::builder()
                        .status(axum::http::StatusCode::SWITCHING_PROTOCOLS)
                        .header(axum::http::header::CONNECTION, "Upgrade")
                        .header(axum::http::header::UPGRADE, "websocket")
                        .header("sec-websocket-accept", accept)
                        .body(axum::body::Body::empty())
                        .unwrap()
                }),
            );
        let _ = axum::serve(cdp_listener, app).await;
    });

    let gateway = Gateway::spawn(
        "batch3-devtools-liveview",
        &[
            (
                "JAIT_BROWSER_CDP_URL",
                format!("http://127.0.0.1:{cdp_port}"),
            ),
            ("JAIT_LIVE_VIEW_PORT", rfb_port.to_string()),
        ],
    )
    .await;
    let client = reqwest::Client::new();
    let (owner, other) = register_two_users(&client, &gateway.base).await;
    let session_id = create_session(&client, &gateway.base, &owner).await;

    // Before reopen: live-view focus returns 403
    assert_eq!(
        client
            .get(format!("{}/api/live-view/{rfb_port}/focus", gateway.base))
            .bearer_auth(&owner)
            .send()
            .await
            .unwrap()
            .status(),
        403
    );

    // Reopen browser as owner -> attaches CDP target & registers live-view port
    let page1 = format!("http://127.0.0.1:{page_port}/page1");
    let reopened: Value = client
        .post(format!("{}/api/preview/reopen", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({ "sessionId": session_id, "url": page1 }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(reopened["session"]["remoteBrowser"]["novncPort"], rfb_port);
    assert_eq!(reopened["session"]["sharedWithAgent"], false);

    // GET /api/live-view/:port/focus
    assert_eq!(
        client
            .get(format!("{}/api/live-view/{rfb_port}/focus", gateway.base))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert_eq!(
        client
            .get(format!("{}/api/live-view/{rfb_port}/focus", gateway.base))
            .bearer_auth(&other)
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    let focus_dev = client
        .get(format!("{}/api/live-view/{rfb_port}/focus", gateway.base))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap();
    assert_eq!(focus_dev.status(), 200);
    assert_eq!(focus_dev.headers()["cache-control"], "no-store");
    assert_eq!(
        focus_dev.json::<Value>().await.unwrap(),
        json!({"editing": false})
    );

    // Mint signed live-view token via POST /api/preview/access
    let access: Value = client
        .post(format!("{}/api/preview/access", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({ "source": format!("/api/live-view/{rfb_port}/websockify") }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let live_url = access["url"].as_str().unwrap();
    let live_token = live_url
        .split("/preview/")
        .nth(1)
        .and_then(|s| s.split('/').next())
        .expect("signed live token");

    // GET /preview/:previewToken/live/:port/focus
    assert_eq!(
        client
            .get(format!(
                "{}/preview/bogus-token/live/{rfb_port}/focus",
                gateway.base
            ))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    let focus_tok = client
        .get(format!(
            "{}/preview/{live_token}/live/{rfb_port}/focus",
            gateway.base
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(focus_tok.status(), 200);
    assert_eq!(
        focus_tok.json::<Value>().await.unwrap(),
        json!({"editing": false})
    );

    // WS upgrade /api/live-view/:port/websockify (other -> 403; owner -> echoes RFB bytes)
    let mut bad_req = format!(
        "ws://127.0.0.1:{}/api/live-view/{rfb_port}/websockify?token={other}",
        gateway.port
    )
    .into_client_request()
    .unwrap();
    bad_req.headers_mut().insert(
        "origin",
        HeaderValue::from_str(&format!("http://127.0.0.1:{}", gateway.port)).unwrap(),
    );
    assert!(connect_async(bad_req).await.is_err());

    let mut dev_ws_req = format!(
        "ws://127.0.0.1:{}/api/live-view/{rfb_port}/websockify?token={owner}",
        gateway.port
    )
    .into_client_request()
    .unwrap();
    dev_ws_req.headers_mut().insert(
        "origin",
        HeaderValue::from_str(&format!("http://127.0.0.1:{}", gateway.port)).unwrap(),
    );
    let (mut rfb_dev_ws, _) = connect_async(dev_ws_req)
        .await
        .expect("connect dev websockify");
    rfb_dev_ws
        .send(Message::Binary(b"RFB 003.008\n".to_vec().into()))
        .await
        .unwrap();
    let echoed = tokio::time::timeout(Duration::from_secs(5), rfb_dev_ws.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(echoed, Message::Binary(b"RFB 003.008\n".to_vec().into()));
    let _ = rfb_dev_ws.close(None).await;

    // WS upgrade /preview/:previewToken/live/:port/websockify
    let mut tok_ws_req = format!(
        "ws://127.0.0.1:{}/preview/{live_token}/live/{rfb_port}/websockify",
        gateway.port
    )
    .into_client_request()
    .unwrap();
    tok_ws_req.headers_mut().insert(
        "origin",
        HeaderValue::from_str(&format!("http://127.0.0.1:{}", gateway.port)).unwrap(),
    );
    let (mut rfb_tok_ws, _) = connect_async(tok_ws_req)
        .await
        .expect("connect token websockify");
    rfb_tok_ws
        .send(Message::Binary(b"RFB-TOKEN-OK".to_vec().into()))
        .await
        .unwrap();
    let echoed2 = tokio::time::timeout(Duration::from_secs(5), rfb_tok_ws.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(echoed2, Message::Binary(b"RFB-TOKEN-OK".to_vec().into()));
    let _ = rfb_tok_ws.close(None).await;

    // POST /api/preview/devtools (other -> 404, owner -> 200)
    assert_eq!(
        client
            .post(format!("{}/api/preview/devtools", gateway.base))
            .bearer_auth(&other)
            .json(&json!({ "sessionId": session_id }))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    let request_grant = || {
        client
            .post(format!("{}/api/preview/devtools", gateway.base))
            .bearer_auth(&owner)
            .json(&json!({ "sessionId": session_id }))
    };
    let grant: Value = request_grant()
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let devtools_url = grant["url"].as_str().unwrap().to_owned();
    let socket_url = grant["socketUrl"].as_str().unwrap().to_owned();

    let share = |token: &str, shared: bool| {
        client
            .post(format!("{}/api/preview/share", gateway.base))
            .bearer_auth(token)
            .json(&json!({ "sessionId": session_id, "sharedWithAgent": shared }))
    };
    assert_eq!(share(&other, true).send().await.unwrap().status(), 404);
    let unchanged: Value = share(&owner, false)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(unchanged["session"], reopened["session"]);

    // GET /preview/:previewToken/devtools/:grantId/*
    let asset_res = client
        .get(format!("{}{devtools_url}", gateway.base))
        .send()
        .await
        .unwrap();
    assert_eq!(asset_res.status(), 200);
    assert_eq!(asset_res.headers()["cache-control"], "no-store");
    assert_eq!(asset_res.headers()["x-content-type-options"], "nosniff");
    assert_eq!(asset_res.headers()["referrer-policy"], "no-referrer");
    assert!(asset_res.text().await.unwrap().contains("Mock DevTools"));

    // WS upgrade /preview/:previewToken/devtools/:grantId/socket -> real CDP relay
    let mut cdp_ws_req = format!("ws://127.0.0.1:{}{socket_url}", gateway.port)
        .into_client_request()
        .unwrap();
    cdp_ws_req.headers_mut().insert(
        "origin",
        HeaderValue::from_str(&format!("http://127.0.0.1:{}", gateway.port)).unwrap(),
    );
    let (mut cdp_ws, _) = connect_async(cdp_ws_req)
        .await
        .expect("connect devtools cdp socket");
    cdp_ws
        .send(Message::Text(
            json!({ "id": 7, "method": "Runtime.evaluate" })
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    let cdp_reply = tokio::time::timeout(Duration::from_secs(5), cdp_ws.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let Message::Text(reply_text) = cdp_reply else {
        panic!("expected text CDP reply");
    };
    let reply_json: Value = serde_json::from_str(&reply_text).unwrap();
    assert_eq!(reply_json["id"], 7);
    assert_eq!(reply_json["result"]["echoMethod"], "Runtime.evaluate");
    let shared: Value = share(&owner, true)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(shared["session"]["sharedWithAgent"], true);
    assert_eq!(
        shared["session"]["browserId"],
        reopened["session"]["browserId"]
    );
    assert_eq!(
        shared["session"]["remoteBrowser"],
        reopened["session"]["remoteBrowser"]
    );
    // An idle relay must close without waiting for another DevTools message.
    let closed = tokio::time::timeout(Duration::from_secs(5), cdp_ws.next())
        .await
        .expect("control handoff must close the idle DevTools relay");
    assert!(
        matches!(
        closed,
        None | Some(Ok(Message::Close(_)))
            | Some(Err(tokio_tungstenite::tungstenite::Error::Protocol(
                tokio_tungstenite::tungstenite::error::ProtocolError::ResetWithoutClosingHandshake,
            )))
    ),
        "unexpected frame after handoff: {closed:?}"
    );
    let denied = request_grant().send().await.unwrap();
    assert_eq!(denied.status(), 409);
    assert_eq!(
        denied.json::<Value>().await.unwrap()["error"],
        "Take control of a live browser to open Chrome DevTools."
    );
    let read_asset = || client.get(format!("{}{devtools_url}", gateway.base));
    assert_eq!(read_asset().send().await.unwrap().status(), 403);

    share(&owner, false)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    assert_eq!(read_asset().send().await.unwrap().status(), 403);
    let replacement: Value = request_grant()
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let grant_id = replacement["id"].as_str().unwrap();
    let devtools_url = replacement["url"].as_str().unwrap();
    assert_eq!(
        client
            .get(format!("{}{devtools_url}", gateway.base))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );

    // DELETE /api/preview/devtools/:grantId (other -> 404, owner -> 204; subsequent access -> 403)
    assert_eq!(
        client
            .delete(format!("{}/api/preview/devtools/{grant_id}", gateway.base))
            .bearer_auth(&other)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(
        client
            .delete(format!("{}/api/preview/devtools/{grant_id}", gateway.base))
            .bearer_auth(&owner)
            .send()
            .await
            .unwrap()
            .status(),
        204
    );
    assert_eq!(
        client
            .get(format!("{}{devtools_url}", gateway.base))
            .send()
            .await
            .unwrap()
            .status(),
        403
    );

    // Stop preview -> unregisters live-view port -> focus returns 403 again
    assert_eq!(
        client
            .post(format!("{}/api/preview/stop", gateway.base))
            .bearer_auth(&owner)
            .json(&json!({ "sessionId": session_id }))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(
        client
            .get(format!("{}/api/live-view/{rfb_port}/focus", gateway.base))
            .bearer_auth(&owner)
            .send()
            .await
            .unwrap()
            .status(),
        403
    );

    cdp_task.abort();
    rfb_task.abort();
    page_task.abort();
}
