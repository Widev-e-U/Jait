//! Black-box HTTP tests for all 7 `/api/channels/*` routes through the composed `jait-gateway` binary.

use axum::{
    Json, Router,
    extract::{Path, State},
    routing::any,
};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::Duration,
};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::mpsc as async_mpsc,
};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async, tungstenite::Message};

struct Gateway {
    child: Child,
    directory: PathBuf,
    cleanup_dir: bool,
    base: String,
}

impl Gateway {
    fn spawn(telegram_api_base: &str) -> Self {
        let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/disposable")
            .join(format!("binary-channels-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        let directory = directory.canonicalize().unwrap();
        Self::spawn_in(directory, true, telegram_api_base)
    }

    fn spawn_in(directory: PathBuf, cleanup_dir: bool, telegram_api_base: &str) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_jait-gateway"))
            .env_clear()
            .env("HOME", &directory)
            .env("JAIT_RUST_APPLICATION", "1")
            .env("JAIT_RUST_PORT", "0")
            .env("JAIT_RUST_DB", directory.join("gateway.sqlite"))
            .env("JAIT_RUST_PROJECT_ROOT", &directory)
            .env("JAIT_TELEGRAM_API_BASE", telegram_api_base)
            .env("JWT_SECRET", "binary-channels-secret")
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
            cleanup_dir,
            base: format!("http://{address}"),
        }
    }
}

impl Drop for Gateway {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if self.cleanup_dir {
            let _ = std::fs::remove_dir_all(&self.directory);
        }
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
    invite: Option<&Value>,
) -> String {
    let mut registration = json!({"username": username, "password": "StrongPass123!"});
    if let Some(invite) = invite {
        registration["invitation"] = invite.clone();
    }
    let response = client
        .post(format!("{base}/api/auth/register"))
        .json(&registration)
        .send()
        .await
        .unwrap();
    let body: Value = response.error_for_status().unwrap().json().await.unwrap();
    body["access_token"].as_str().unwrap().to_owned()
}

async fn mock_telegram_handler(
    State(polls): State<async_mpsc::Sender<Value>>,
    Path((_bot, method)): Path<(String, String)>,
    body: Option<Json<Value>>,
) -> Json<Value> {
    match method.as_str() {
        "getMe" => Json(json!({
            "ok": true,
            "result": {
                "id": 123456,
                "is_bot": true,
                "first_name": "JaitTestBot",
                "username": "jait_test_bot"
            }
        })),
        "setMyCommands" => Json(json!({ "ok": true, "result": true })),
        "getUpdates" => {
            let Json(body) = body.expect("poll request has a JSON body");
            let updates = if body["offset"] == 0 {
                json!([{ "update_id": 42 }])
            } else {
                json!([])
            };
            let _ = polls.try_send(body);
            tokio::time::sleep(Duration::from_millis(120)).await;
            Json(json!({ "ok": true, "result": updates }))
        }
        _ => Json(json!({ "ok": true, "result": true })),
    }
}

async fn spawn_mock_telegram() -> (String, async_mpsc::Receiver<Value>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (polls, responses) = async_mpsc::channel(8);
    let app = Router::new()
        .route("/{bot}/{method}", any(mock_telegram_handler))
        .with_state(polls);
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://{addr}"), responses)
}

type ChannelSocket = WebSocketStream<MaybeTlsStream<TcpStream>>;

async fn open_channel_socket(base: &str, token: &str) -> ChannelSocket {
    let (mut socket, _) = connect_async(format!(
        "{}/ws?token={token}",
        base.replacen("http://", "ws://", 1)
    ))
    .await
    .unwrap();
    socket
        .send(Message::Ping(b"ready".as_slice().into()))
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Message::Pong(data) = socket.next().await.unwrap().unwrap() {
                assert_eq!(data.as_ref(), b"ready");
                break;
            }
        }
    })
    .await
    .expect("WebSocket must be ready before starting the channel");
    socket
}

async fn assert_channel_status_events(sockets: &mut [ChannelSocket], count: usize) {
    for socket in sockets {
        tokio::time::timeout(Duration::from_secs(5), async {
            for _ in 0..count {
                loop {
                    let frame = socket.next().await.unwrap().unwrap();
                    if let Message::Text(text) = frame {
                        let event: Value = serde_json::from_str(text.as_ref()).unwrap();
                        if event["type"] == "channel.status.changed" {
                            assert_eq!(event["sessionId"], "");
                            assert!(event["timestamp"].as_str().is_some());
                            assert_eq!(event["payload"], json!({"id":"telegram"}));
                            break;
                        }
                    }
                }
            }
        })
        .await
        .expect("channel status changes must refresh connected clients");
    }
}

fn assert_pairing_link(link: &str) {
    let code = link
        .strip_prefix("https://t.me/jait_test_bot?start=")
        .expect("expected a start link for the fixture bot");
    assert_eq!(code.len(), 16, "pairing code encodes 12 random bytes");
    assert!(
        code.bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    );
}

#[tokio::test]
async fn channel_routes_configure_start_pair_status_and_stop_telegram_through_the_binary() {
    let (telegram_base, mut polls) = spawn_mock_telegram().await;
    let gw = Gateway::spawn(&telegram_base);
    let http = client();

    // Unauthenticated requests are rejected with 401.
    let res = http
        .get(format!("{}/api/channels", gw.base))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 401);

    let token = sign_in(&http, &gw.base, "channels-owner", None).await;

    // 1. GET /api/channels — lists registered Telegram connector with tokenSet: false.
    let res = http
        .get(format!("{}/api/channels", gw.base))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 200);
    let list: Value = res.json().await.unwrap();
    let items = list.as_array().unwrap();
    assert!(items.iter().any(|c| c["id"] == "telegram"));
    let tg = items.iter().find(|c| c["id"] == "telegram").unwrap();
    assert_eq!(tg["label"], json!("Telegram"));
    assert_eq!(tg["status"], json!("stopped"));
    assert_eq!(tg["enabled"], json!(false));
    assert_eq!(tg["config"]["tokenSet"], json!(false));
    assert!(tg["config"].get("token").is_none());

    // Unknown channel returns 404.
    let res = http
        .get(format!("{}/api/channels/unknown/status", gw.base))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 404);

    // 2. GET /api/channels/:id/setup — returns BotFather setup guide.
    let res = http
        .get(format!("{}/api/channels/telegram/setup", gw.base))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 200);
    let setup: Value = res.json().await.unwrap();
    assert!(setup["link"].as_str().unwrap().contains("BotFather"));
    assert!(!setup["suggestedName"].as_str().unwrap().is_empty());

    // 3. PATCH /api/channels/:id/config — extracts Telegram token, persists, redacts raw token.
    let res = http
        .patch(format!("{}/api/channels/telegram/config", gw.base))
        .bearer_auth(&token)
        .json(&json!({
            "token": "Use this token: 12345678:ABCDEFGHIJKLMNOPQRSTUVWXYZ1234567890"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 200);
    let patched: Value = res.json().await.unwrap();
    assert_eq!(patched["tokenSet"], json!(true));
    assert!(patched.get("token").is_none());

    let invitation: Value = http
        .post(format!("{}/api/auth/invitations", gw.base))
        .bearer_auth(&token)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let other_token = sign_in(
        &http,
        &gw.base,
        "channels-other",
        Some(&invitation["invitation"]),
    )
    .await;
    let mut sockets = [
        open_channel_socket(&gw.base, &token).await,
        open_channel_socket(&gw.base, &other_token).await,
    ];

    // 4. POST /api/channels/:id/start — verifies bot via getMe and enters pairing/connected state.
    let res = http
        .post(format!("{}/api/channels/telegram/start", gw.base))
        .bearer_auth(&token)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 200);
    let started: Value = res.json().await.unwrap();
    assert_eq!(started["ok"], json!(true));
    assert_eq!(started["status"], json!("qr"));
    let first_link = started["link"].as_str().unwrap().to_owned();
    assert_pairing_link(&first_link);
    assert!(started["expiresAt"].as_str().is_some());
    assert_channel_status_events(&mut sockets, 2).await;

    for offset in [0, 43] {
        let request = tokio::time::timeout(Duration::from_secs(5), polls.recv())
            .await
            .expect("gateway should make a getUpdates request")
            .expect("Telegram fixture should still be running");
        assert_eq!(request["offset"], offset);
        assert!(request["timeout"].as_u64().unwrap() > 0);
        assert_eq!(
            request["allowed_updates"],
            json!(["message", "callback_query"])
        );
    }

    // 5. GET /api/channels/:id/status — reflects live status, link, and redacted persisted config.
    let res = http
        .get(format!("{}/api/channels/telegram/status", gw.base))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 200);
    let status: Value = res.json().await.unwrap();
    assert_eq!(status["id"], json!("telegram"));
    assert_eq!(status["status"], json!("qr"));
    assert_eq!(status["link"], json!(first_link));
    assert_eq!(status["config"]["enabled"], json!(true));
    assert_eq!(status["config"]["tokenSet"], json!(true));
    assert!(status["config"].get("token").is_none());

    // 6. POST /api/channels/:id/pair — rotates pairing token and returns fresh link.
    let res = http
        .post(format!("{}/api/channels/telegram/pair", gw.base))
        .bearer_auth(&token)
        .json(&json!({ "returnUrl": "https://app.example/channels" }))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 200);
    let paired: Value = res.json().await.unwrap();
    assert_eq!(paired["ok"], json!(true));
    assert_eq!(paired["status"], json!("qr"));
    let second_link = paired["link"].as_str().unwrap().to_owned();
    assert_pairing_link(&second_link);
    assert_ne!(first_link, second_link);
    assert_channel_status_events(&mut sockets, 1).await;

    // 7. POST /api/channels/:id/stop — stops polling and persists enabled: false.
    let res = http
        .post(format!("{}/api/channels/telegram/stop", gw.base))
        .bearer_auth(&token)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 200);
    assert_eq!(res.json::<Value>().await.unwrap()["ok"], json!(true));

    let res = http
        .get(format!("{}/api/channels/telegram/status", gw.base))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 200);
    let stopped: Value = res.json().await.unwrap();
    assert_eq!(stopped["status"], json!("stopped"));
    assert_channel_status_events(&mut sockets, 2).await;
    assert_eq!(stopped["config"]["enabled"], json!(false));
    assert_eq!(stopped["config"]["tokenSet"], json!(true));
    while polls.try_recv().is_ok() {}
    assert!(
        tokio::time::timeout(Duration::from_millis(400), polls.recv())
            .await
            .is_err(),
        "getUpdates should stop after the channel is stopped"
    );
}

#[tokio::test]
async fn enabled_channels_auto_start_on_gateway_restart_through_the_binary() {
    let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../.jait/artifacts/disposable")
        .join(format!(
            "binary-channels-autostart-{}",
            uuid::Uuid::new_v4()
        ));
    std::fs::create_dir_all(&directory).unwrap();
    let directory = directory.canonicalize().unwrap();

    let (telegram_base_1, mut polls_1) = spawn_mock_telegram().await;
    let http = client();
    let token = {
        let gw1 = Gateway::spawn_in(directory.clone(), false, &telegram_base_1);
        let token = sign_in(&http, &gw1.base, "autostart-owner", None).await;
        let res = http
            .patch(format!("{}/api/channels/telegram/config", gw1.base))
            .bearer_auth(&token)
            .json(&json!({
                "token": "12345678:ABCDEFGHIJKLMNOPQRSTUVWXYZ1234567890"
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(res.status().as_u16(), 200);
        let res = http
            .post(format!("{}/api/channels/telegram/start", gw1.base))
            .bearer_auth(&token)
            .json(&json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(res.status().as_u16(), 200);
        let _ = tokio::time::timeout(Duration::from_secs(5), polls_1.recv())
            .await
            .expect("first gateway should poll Telegram");
        token
    };

    // Restart the gateway on the same SQLite database; Telegram must auto-start without calling /start.
    let (telegram_base_2, mut polls_2) = spawn_mock_telegram().await;
    let gw2 = Gateway::spawn_in(directory, true, &telegram_base_2);
    let poll = tokio::time::timeout(Duration::from_secs(10), polls_2.recv())
        .await
        .expect("restarted gateway should auto-start enabled Telegram channel")
        .expect("second Telegram fixture should remain open");
    assert_eq!(poll["offset"], 0);

    let res = http
        .get(format!("{}/api/channels/telegram/status", gw2.base))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 200);
    let status: Value = res.json().await.unwrap();
    assert_eq!(status["config"]["enabled"], json!(true));
    assert_ne!(status["status"], json!("stopped"));
}

#[tokio::test]
async fn channel_reads_keep_pairing_private_and_head_preserves_the_link() {
    use reqwest::{Method, header::CACHE_CONTROL};

    let (telegram_base, _polls) = spawn_mock_telegram().await;
    let gw = Gateway::spawn(&telegram_base);
    let http = client();
    let token = sign_in(&http, &gw.base, "channels-reader", None).await;
    let base = format!("{}/api/channels", gw.base);
    let credential = "12345678:ABCDEFGHIJKLMNOPQRSTUVWXYZ1234567890";
    let config = http
        .patch(format!("{base}/telegram/config"))
        .bearer_auth(&token)
        .json(&json!({"token": credential}))
        .send()
        .await
        .unwrap();
    assert_eq!(config.status(), 200);
    assert!(!config.headers().contains_key(CACHE_CONTROL));
    let start = http
        .post(format!("{base}/telegram/start"))
        .bearer_auth(&token)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(start.status(), 200);
    assert!(!start.headers().contains_key(CACHE_CONTROL));
    let started: Value = start.json().await.unwrap();
    let original = started["link"].as_str().unwrap();
    assert_pairing_link(original);

    // Check the pairing again *after* the HEAD requests, including on the list.
    for (suffix, status) in [
        ("/unknown/status", 404),
        ("/unknown/setup", 404),
        ("/telegram/setup", 200),
        ("/telegram/status", 200),
        ("", 200),
    ] {
        for signed_in in [false, true] {
            for method in [Method::HEAD, Method::GET] {
                let mut request = http.request(method.clone(), format!("{base}{suffix}"));
                if signed_in {
                    request = request.bearer_auth(&token);
                }
                let response = request.send().await.unwrap();
                assert_eq!(
                    response.status().as_u16(),
                    if signed_in { status } else { 401 },
                    "{method} {suffix}"
                );
                let policies = response.headers().get_all(CACHE_CONTROL);
                let mut headers = policies.iter();
                assert_eq!(headers.next().unwrap(), "private, no-store");
                assert!(headers.next().is_none());
                let bytes = response.bytes().await.unwrap();
                if method == Method::HEAD {
                    assert!(bytes.is_empty());
                    continue;
                }
                let body: Value = serde_json::from_slice(&bytes).unwrap();
                assert!(!body.to_string().contains(credential));
                if !signed_in || status == 404 {
                    assert!(body.get("link").is_none());
                    assert!(body.get("qr").is_none());
                    assert!(!body.to_string().contains(original));
                    continue;
                }
                if suffix == "/telegram/setup" {
                    assert!(body["link"].as_str().unwrap().contains("BotFather"));
                    assert!(body["qr"].as_str().unwrap().starts_with("data:image/png"));
                    continue;
                }
                let channel = if suffix.is_empty() {
                    body.as_array()
                        .unwrap()
                        .iter()
                        .find(|row| row["id"] == "telegram")
                        .unwrap()
                } else {
                    &body
                };
                assert_eq!(channel["id"], "telegram");
                assert_eq!(channel["status"], "qr");
                assert_eq!(channel["link"], original);
                assert_eq!(channel["config"]["tokenSet"], true);
                assert!(channel["config"].get("token").is_none());
            }
        }
    }
}
