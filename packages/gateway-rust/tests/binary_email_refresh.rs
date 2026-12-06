//! Black-box test for the background email inbox refresh (Node `EmailService.startInboxRefresh`)
//! through the composed `jait-gateway` binary. A loopback mock stands in for Google's OAuth and
//! Gmail APIs (`JAIT_EMAIL_API_BASE`); the test never lists messages itself, so a warm
//! `cached=true` read proves the gateway's own refresh loaded the inbox.

use axum::{
    Json, Router,
    extract::State,
    http::{HeaderMap, Method, StatusCode, Uri},
    routing::any,
};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    time::Duration,
};

struct Gateway {
    child: Child,
    directory: PathBuf,
    base: String,
}

impl Gateway {
    fn spawn(email_api_base: &str) -> Self {
        let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/disposable")
            .join(format!("binary-email-refresh-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        let directory = directory.canonicalize().unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_jait-gateway"))
            .env_clear()
            .env("HOME", &directory)
            .env("JAIT_RUST_APPLICATION", "1")
            .env("JAIT_RUST_PORT", "0")
            .env("JAIT_RUST_DB", directory.join("gateway.sqlite"))
            .env("JAIT_RUST_PROJECT_ROOT", &directory)
            .env("JWT_SECRET", "binary-email-refresh-secret")
            .env("JAIT_EMAIL_API_BASE", email_api_base)
            .env("JAIT_EMAIL_INBOX_REFRESH_INTERVAL_MS", "200")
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

#[derive(Clone, Default)]
struct Mock {
    inbox_lists: Arc<AtomicUsize>,
    unauthorized: Arc<AtomicUsize>,
}

async fn mock_google(
    State(mock): State<Mock>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
) -> (StatusCode, Json<Value>) {
    let path = uri.path();
    if method == Method::POST && path == "/oauth2.googleapis.com/token" {
        return (
            StatusCode::OK,
            Json(json!({
                "access_token": "mock-access-token",
                "refresh_token": "mock-refresh-token",
                "expires_in": 3600
            })),
        );
    }
    let Some(rest) = path.strip_prefix("/gmail.googleapis.com/gmail/v1/users/me") else {
        return (StatusCode::NOT_FOUND, Json(json!({})));
    };
    if headers.get("authorization").and_then(|v| v.to_str().ok())
        != Some("Bearer mock-access-token")
    {
        mock.unauthorized.fetch_add(1, Ordering::SeqCst);
        return (StatusCode::UNAUTHORIZED, Json(json!({})));
    }
    match rest {
        "/profile" => (
            StatusCode::OK,
            Json(json!({ "emailAddress": "refresh-owner@gmail.example" })),
        ),
        "/labels" => (
            StatusCode::OK,
            Json(json!({ "labels": [
                { "id": "INBOX", "name": "INBOX" },
                { "id": "UNREAD", "name": "UNREAD" }
            ]})),
        ),
        "/messages" => {
            let query = uri.query().unwrap_or("");
            assert!(query.contains("labelIds=INBOX"), "{query}");
            assert!(query.contains("maxResults=30"), "{query}");
            mock.inbox_lists.fetch_add(1, Ordering::SeqCst);
            (
                StatusCode::OK,
                Json(json!({ "messages": [{ "id": "msg-refreshed" }] })),
            )
        }
        "/messages/msg-refreshed" => (
            StatusCode::OK,
            Json(json!({
                "id": "msg-refreshed",
                "threadId": "thread-1",
                "labelIds": ["INBOX", "UNREAD"],
                "snippet": "Warmed by the background refresh",
                "payload": { "headers": [
                    { "name": "From", "value": "sender@example.com" },
                    { "name": "To", "value": "refresh-owner@gmail.example" },
                    { "name": "Subject", "value": "Refreshed inbox" },
                    { "name": "Date", "value": "Sat, 05 Dec 2026 18:00:00 +0000" }
                ]}
            })),
        ),
        _ => (StatusCode::NOT_FOUND, Json(json!({}))),
    }
}

async fn start_mock() -> (String, Mock) {
    let mock = Mock::default();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = Router::new()
        .route("/{*path}", any(mock_google))
        .with_state(mock.clone());
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://{addr}"), mock)
}

async fn register(
    http: &reqwest::Client,
    base: &str,
    username: &str,
    invitation: Option<&str>,
) -> String {
    let mut payload = json!({ "username": username, "password": "StrongPass123!" });
    if let Some(invitation) = invitation {
        payload["invitation"] = json!(invitation);
    }
    let response = http
        .post(format!("{base}/api/auth/register"))
        .json(&payload)
        .send()
        .await
        .unwrap();
    assert!(response.status().is_success());
    let body: Value = response.json().await.unwrap();
    body["access_token"].as_str().unwrap().to_owned()
}

#[tokio::test(flavor = "multi_thread")]
async fn email_inbox_refresh_warms_owner_cache_through_the_binary() {
    let (mock_base, mock) = start_mock().await;
    let gw = Gateway::spawn(&mock_base);
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap();

    let owner = register(&http, &gw.base, "refresh-owner", None).await;
    let invitation: Value = http
        .post(format!("{}/api/auth/invitations", gw.base))
        .bearer_auth(&owner)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let other = register(
        &http,
        &gw.base,
        "refresh-other",
        invitation["invitation"].as_str(),
    )
    .await;

    // Connect a Gmail mailbox through the real OAuth callback against the loopback mock.
    let res = http
        .post(format!("{}/api/email/config/gmail", gw.base))
        .bearer_auth(&owner)
        .json(&json!({
            "clientId": "refresh-client.apps.googleusercontent.com",
            "clientSecret": "refresh-client-secret"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 200);
    let connect: Value = http
        .get(format!("{}/api/email/connect/gmail", gw.base))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let auth_url = url::Url::parse(connect["authUrl"].as_str().unwrap()).unwrap();
    let state = auth_url
        .query_pairs()
        .find(|(k, _)| k == "state")
        .map(|(_, v)| v.into_owned())
        .unwrap();
    let mut callback = url::Url::parse(&format!("{}/api/email/oauth/callback", gw.base)).unwrap();
    callback
        .query_pairs_mut()
        .append_pair("code", "mock-code")
        .append_pair("state", &state);
    let res = http.get(callback).send().await.unwrap();
    assert_eq!(res.status().as_u16(), 200);
    let html = res.text().await.unwrap();
    assert!(!html.contains("Connection failed"), "{html}");

    let accounts: Value = http
        .get(format!("{}/api/email/accounts", gw.base))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let account_id = accounts["accounts"][0]["id"].as_str().unwrap().to_owned();
    assert_eq!(
        accounts["accounts"][0]["email"],
        json!("refresh-owner@gmail.example")
    );

    // The test never issues an uncached list: only the gateway's refresh can warm the cache.
    let cached = format!(
        "{}/api/email/messages?accountId={account_id}&cached=true",
        gw.base
    );
    let mut warmed = Value::Null;
    for _ in 0..100 {
        let body: Value = http
            .get(&cached)
            .bearer_auth(&owner)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if !body["messages"].is_null() {
            warmed = body;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let messages = warmed["messages"]
        .as_array()
        .expect("background refresh should warm the inbox cache");
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0]["id"], json!("msg-refreshed"));
    assert_eq!(messages[0]["subject"], json!("Refreshed inbox"));
    assert_eq!(messages[0]["unread"], json!(true));

    // The refresh keeps running on its interval.
    let seen = mock.inbox_lists.load(Ordering::SeqCst);
    assert!(seen >= 1);
    let mut repeated = false;
    for _ in 0..50 {
        if mock.inbox_lists.load(Ordering::SeqCst) > seen {
            repeated = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(repeated, "inbox refresh should repeat on its interval");
    assert_eq!(mock.unauthorized.load(Ordering::SeqCst), 0);

    // The warmed cache stays owner-scoped.
    let res = http.get(&cached).bearer_auth(&other).send().await.unwrap();
    assert_eq!(res.status().as_u16(), 400);
}
