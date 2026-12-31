//! Black-box test for the background email inbox refresh (Node `EmailService.startInboxRefresh`)
//! through the composed `jait-gateway` binary. A loopback mock stands in for Google's OAuth and
//! Gmail APIs (`JAIT_EMAIL_API_BASE`); the test never lists messages itself, so a warm
//! `cached=true` read proves the gateway's own refresh loaded the inbox.

#[path = "email/outlook.rs"]
mod outlook;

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
        Self::spawn_with(email_api_base, |_| {})
    }

    fn spawn_with(email_api_base: &str, configure: impl FnOnce(&mut Command)) -> Self {
        let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/disposable")
            .join(format!("binary-email-refresh-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        let directory = directory.canonicalize().unwrap();
        std::fs::create_dir(directory.join("state")).unwrap();
        let mut command = Command::new(env!("CARGO_BIN_EXE_jait-gateway"));
        command
            .env_clear()
            .env("HOME", &directory)
            .env("JAIT_RUST_APPLICATION", "1")
            .env("JAIT_RUST_PORT", "0")
            .env("JAIT_RUST_DB", directory.join("state/gateway.sqlite"))
            .env("JAIT_RUST_PROJECT_ROOT", &directory)
            .env("JWT_SECRET", "binary-email-refresh-secret")
            .env("JAIT_EMAIL_API_BASE", email_api_base)
            .env("JAIT_EMAIL_INBOX_REFRESH_INTERVAL_MS", "200");
        configure(&mut command);
        let mut child = command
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
    writes: Arc<std::sync::Mutex<Vec<(String, Value)>>>,
}

async fn mock_google(
    State(mock): State<Mock>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: axum::body::Bytes,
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
    if method == Method::POST {
        let parsed = if body.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&body).unwrap()
        };
        mock.writes.lock().unwrap().push((rest.to_owned(), parsed));
        let reply = match rest {
            "/drafts" => json!({"message":{"id":"draft-message"}}),
            "/messages/send" => json!({"id":"sent-message"}),
            "/messages/msg-refreshed/modify" | "/messages/msg-refreshed/trash" => json!({}),
            _ => return (StatusCode::NOT_FOUND, Json(json!({}))),
        };
        return (StatusCode::OK, Json(reply));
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

async fn connect_google(http: &reqwest::Client, gw: &Gateway, owner: &str) -> String {
    connect_via_oauth(
        http,
        gw,
        owner,
        "gmail",
        "refresh-client.apps.googleusercontent.com",
        "refresh-owner@gmail.example",
    )
    .await
}
async fn connect_via_oauth(
    http: &reqwest::Client,
    gw: &Gateway,
    owner: &str,
    provider: &str,
    client: &str,
    email: &str,
) -> String {
    // Use real OAuth callback handling with loopback credentials and no external network.
    let res = http
        .post(format!("{}/api/email/config/{provider}", gw.base))
        .bearer_auth(owner)
        .json(&json!({
            "clientId": client,
            "clientSecret": "refresh-client-secret"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 200);
    let connect: Value = http
        .get(format!("{}/api/email/connect/{provider}", gw.base))
        .bearer_auth(owner)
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
        .bearer_auth(owner)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let account_id = accounts["accounts"][0]["id"].as_str().unwrap().to_owned();
    assert_eq!(accounts["accounts"][0]["email"], json!(email));

    account_id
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

    let account_id = connect_google(&http, &gw, &owner).await;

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

#[tokio::test(flavor = "multi_thread")]
async fn mail_tools_require_exact_account_and_individual_change_approval() {
    let (api, mock) = start_mock().await;
    let gw = Gateway::spawn(&api);
    let http = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(17))
        .build()
        .unwrap();
    let owner = register(&http, &gw.base, "mail-owner", None).await;
    let account_id = connect_google(&http, &gw, &owner).await;
    let addr = |path: &str| format!("{}/api/{path}", gw.base);
    let post = |path: &str| http.post(addr(path)).bearer_auth(&owner);
    let get = |path: &str| http.get(addr(path)).bearer_auth(&owner);
    let session = post("sessions")
        .json(&json!({"projectPath":gw.directory}))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let id = session["id"].as_str().unwrap();
    let tool = |name: &str, input: Value| {
        post("tools/execute").json(&json!({"sessionId":id,"tool":name,"input":input}))
    };
    let invitation: Value = post("auth/invitations")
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
        "mail-other",
        invitation["invitation"].as_str(),
    )
    .await;
    let other_session = http
        .post(addr("sessions"))
        .bearer_auth(&other)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let foreign=http.post(addr("tools/execute")).bearer_auth(&other).json(&json!({"sessionId":other_session["id"],"tool":"email_read","input":{"accountId":account_id,"id":"msg-refreshed"}})).send().await.unwrap().json::<Value>().await.unwrap();
    assert_eq!(foreign["ok"], false);
    assert!(!foreign.to_string().contains("refresh-owner"));
    for (name, input) in [
        ("email_accounts", json!({})),
        ("email_list", json!({"folder":"inbox","limit":30})),
        ("email_read", json!({"id":"msg-refreshed"})),
        (
            "email_view",
            json!({"action":"open","messageId":"msg-refreshed"}),
        ),
        (
            "email_view",
            json!({"action":"compose","subject":"For review"}),
        ),
    ] {
        let reply = tool(name, input)
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        assert_eq!(reply["ok"], true, "{name} {reply}");
        assert!(!reply.to_string().contains("mock-access-token"));
        match name {
            "email_accounts" => assert_eq!(reply["data"]["accounts"][0]["id"], account_id),
            "email_list" => assert_eq!(reply["data"]["messages"][0]["id"], "msg-refreshed"),
            "email_read" => assert_eq!(reply["data"]["subject"], "Refreshed inbox"),
            _ => {}
        }
    }

    let body = "Hello\n\nLocal fixture";
    for (name, args) in [
        (
            "email_send",
            json!({"to":"a@example.test","body":"one line"}),
        ),
        (
            "email_draft",
            json!({"html":true,"body":"one<br><script>hidden</script>"}),
        ),
        ("email_view", json!({"action":"compose","body":"one line"})),
        ("email_draft", json!({"accountId":false,"body":body})),
        (
            "email_send",
            json!({"to":"a@example.test\nBcc: other","body":body}),
        ),
        ("email_tag", json!({"id":"..","add":["INBOX"]})),
        (
            "email_delete",
            json!({"id":"msg-refreshed","userId":"someone-else"}),
        ),
    ] {
        let rejected = tool(name, args)
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        assert_eq!(rejected["ok"], false, "{name} {rejected}");
    }
    let dry=post("tools/execute").json(&json!({"sessionId":id,"tool":"email_send","dryRun":true,"input":{"to":"test@example.test","body":body}}))
        .send().await.unwrap().json::<Value>().await.unwrap();
    assert_eq!(dry["data"]["requiresConsent"], false);
    assert_eq!(dry["data"]["requiresEmailConfirmation"], true);
    assert!(mock.writes.lock().unwrap().is_empty());

    for (name, input, decision) in [
        (
            "email_send",
            json!({"to":"test@example.test","body":body}),
            "reject",
        ),
        ("email_draft", json!({"body":body}), "change"),
        ("email_draft", json!({"body":body}), "approve"),
        (
            "email_send",
            json!({"to":"test@example.test","body":body,"includeSignature":false}),
            "approve",
        ),
        (
            "email_tag",
            json!({"id":"msg-refreshed","add":["STARRED"]}),
            "approve",
        ),
        ("email_delete", json!({"id":"msg-refreshed"}), "approve"),
    ] {
        let request = tool(name, input.clone());
        let before = mock.writes.lock().unwrap().len();
        let running =
            tokio::spawn(
                async move { request.send().await.unwrap().json::<Value>().await.unwrap() },
            );
        let sending = name == "email_send";
        let endpoint = if sending {
            "user-questions/requests"
        } else {
            "consent/pending"
        };
        let Some(prompt) = tokio::time::timeout(Duration::from_secs(8), async {
            loop {
                let pending = get(endpoint)
                    .send()
                    .await
                    .unwrap()
                    .json::<Value>()
                    .await
                    .unwrap();
                if let Some(p) = pending["requests"].as_array().and_then(|p| p.first()) {
                    break Some(p.clone());
                }
                if running.is_finished() {
                    break None;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap() else {
            panic!("No review for {name}: {}", running.await.unwrap());
        };
        if sending {
            let text = prompt["questions"][0]["question"].as_str().unwrap();
            let preview: Value = serde_json::from_str(text.split_once("\n\n").unwrap().1).unwrap();
            assert_eq!(prompt["sessionId"], id);
            assert_eq!(preview["accountId"], account_id);
            assert_eq!(preview["to"], input["to"]);
            assert_eq!(preview["body"], body);
            assert_eq!(mock.writes.lock().unwrap().len(), before);
            let choice = if decision == "approve" {
                "Send"
            } else {
                "Cancel"
            };
            let target = format!(
                "user-questions/requests/{}/submit",
                prompt["id"].as_str().unwrap()
            );
            assert!(
                post(&target)
                    .json(&json!({"answers":{"delivery":{"selected":[choice]}}}))
                    .send()
                    .await
                    .unwrap()
                    .status()
                    .is_success()
            );
        } else {
            assert_eq!(prompt["sessionId"], id);
            assert_eq!(prompt["individualApproval"], true);
            assert_ne!(prompt["canApproveForever"], true);
            assert_eq!(prompt["toolName"], name);
            assert_eq!(prompt["preview"]["accountId"], account_id);
            assert_eq!(
                prompt["preview"]["mailbox"]["email"],
                "refresh-owner@gmail.example"
            );
            if name == "email_draft" && decision == "approve" {
                assert_eq!(
                    prompt["preview"]["body"],
                    format!("{body}\n\n-- \nFixture signature")
                );
            }
            let target = format!("consent/{}", prompt["id"].as_str().unwrap());
            assert_eq!(
                post(&format!("{target}/approve-all"))
                    .json(&json!({}))
                    .send()
                    .await
                    .unwrap()
                    .status(),
                409
            );
            if decision == "change" {
                let update = http
                    .patch(addr(&format!("email/accounts/{account_id}")))
                    .bearer_auth(&owner)
                    .json(&json!({"signature":"Fixture signature","signatureEnabled":true}))
                    .send()
                    .await
                    .unwrap();
                assert!(update.status().is_success());
            }
            assert_eq!(mock.writes.lock().unwrap().len(), before);
            let verb = if decision == "reject" {
                "reject"
            } else {
                "approve"
            };
            assert_eq!(
                post(&format!("{target}/{verb}"))
                    .json(&json!({}))
                    .send()
                    .await
                    .unwrap()
                    .status(),
                200
            );
        }
        let reply = running.await.unwrap();
        assert_eq!(reply["ok"], decision == "approve", "{name} {reply}");
        if decision == "change" {
            assert!(
                reply["message"].as_str().unwrap().contains("changed"),
                "{reply}"
            );
        }
        if name == "email_draft" && decision == "approve" {
            assert_eq!(reply["data"]["accountId"], account_id);
            assert_eq!(reply["data"]["messageId"], "draft-message");
        }
        assert_eq!(
            mock.writes.lock().unwrap().len(),
            before + usize::from(decision == "approve")
        );
    }
    let writes = mock.writes.lock().unwrap();
    assert_eq!(
        writes.iter().map(|(p, _)| p.as_str()).collect::<Vec<_>>(),
        vec![
            "/drafts",
            "/messages/send",
            "/messages/msg-refreshed/modify",
            "/messages/msg-refreshed/trash"
        ]
    );
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    let raw = URL_SAFE_NO_PAD
        .decode(writes[0].1["message"]["raw"].as_str().unwrap())
        .unwrap();
    let message = mail_parser::MessageParser::new().parse(&raw).unwrap();
    assert!(message.body_text(0).unwrap().contains("Fixture signature"));
    let sent = URL_SAFE_NO_PAD
        .decode(writes[1].1["raw"].as_str().unwrap())
        .unwrap();
    assert!(!String::from_utf8_lossy(&sent).contains("Fixture signature"));
    assert_eq!(writes[2].1["addLabelIds"], json!(["STARRED"]));
    assert_eq!(mock.unauthorized.load(Ordering::SeqCst), 0);
}
