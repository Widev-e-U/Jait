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

type AttachmentSocket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn socket_event(socket: &mut AttachmentSocket, kind: &str) -> Value {
    use futures_util::StreamExt;
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let message = socket.next().await.unwrap().unwrap();
            if let Ok(data) = message.to_text() {
                let value: Value = serde_json::from_str(data).unwrap();
                assert_ne!(value["type"], "error", "{value}");
                if value["type"] == kind {
                    return value["payload"].clone();
                }
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("missing {kind}"))
}

async fn socket_send(socket: &mut AttachmentSocket, kind: &str, data: Value) {
    use futures_util::SinkExt;
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            json!({"type":kind,"payload":data}).to_string().into(),
        ))
        .await
        .unwrap();
}

async fn attachment_socket(base: &str, token: &str) -> AttachmentSocket {
    let (mut socket, _) = tokio_tungstenite::connect_async(format!(
        "ws://{}/ws?token={token}",
        base.trim_start_matches("http://"),
    ))
    .await
    .unwrap();
    assert_eq!(
        socket_event(&mut socket, "session.created").await["authenticated"],
        true
    );
    socket
}

#[tokio::test(flavor = "multi_thread")]
async fn email_outlook_tools_preserve_consent_ownership_and_partial_results_through_the_binary() {
    use axum::{body::Bytes, response::IntoResponse};
    use base64::{Engine as _, engine::general_purpose::STANDARD};

    const CHUNK_SIZE: usize = 4 * 1024 * 1024;
    const LARGE_SIZE: usize = CHUNK_SIZE * 2 + 11;
    let large_uploads = Arc::new(AtomicUsize::new(0));
    let uploads = Arc::new(AtomicUsize::new(0));
    let deletions = Arc::new(AtomicUsize::new(0));
    let app = Router::new().route(
        "/{*path}",
        any({
            let uploads = uploads.clone();
            let large_uploads = large_uploads.clone();
            let deletions = deletions.clone();
            move |method: Method, uri: Uri, headers: HeaderMap, body: Bytes| {
                let deletions = deletions.clone();
                let uploads = uploads.clone();
                let large_uploads = large_uploads.clone();
                async move {
                if method == Method::GET && uri.path() == "/graph.microsoft.com/v1.0/me/messages/received/attachments/pdf/$value" {
                    assert_eq!(headers["authorization"], "Bearer test-access-token");
                    return Bytes::from_static(&[0x25, 0x80, 0xff]).into_response();
                }
                let (status, result) = match (method, uri.path()) {
                    (Method::POST, "/login.microsoftonline.com/common/oauth2/v2.0/token") => (
                        StatusCode::OK,
                        json!({"access_token":"test-access-token","refresh_token":"test-refresh-token","expires_in":3600}),
                    ),
                    (Method::GET, "/graph.microsoft.com/v1.0/me") => (
                        StatusCode::OK,
                        json!({"mail":"outlook-owner@example.test"}),
                    ),
                    (Method::GET, "/graph.microsoft.com/v1.0/me/messages/draft-123") => (
                        StatusCode::OK,
                        json!({"isDraft":true}),
                    ),
                    (Method::POST, "/graph.microsoft.com/v1.0/me/messages/draft-123/attachments") => {
                        assert_eq!(headers["authorization"], "Bearer test-access-token");
                        let body: Value = serde_json::from_slice(&body).unwrap();
                        assert_eq!(body["name"], "attachment.bin");
                        assert_eq!(body["contentBytes"], "AID/");
                        uploads.fetch_add(1, Ordering::SeqCst);
                        (StatusCode::CREATED, json!({"id":"attachment-123","name":"attachment.bin","size":3}))
                    }
                    (Method::POST, "/graph.microsoft.com/v1.0/me/messages/draft-123/attachments/createUploadSession") => {
                        assert_eq!(headers["authorization"], "Bearer test-access-token");
                        assert_eq!(serde_json::from_slice::<Value>(&body).unwrap(), json!({
                            "AttachmentItem":{"attachmentType":"file","name":"attachment.bin","size":LARGE_SIZE}
                        }));
                        large_uploads.fetch_add(1, Ordering::SeqCst);
                        // Deliberately return an untrusted URL so the fixture never uploads over an external network.
                        (StatusCode::CREATED, json!({"uploadUrl":"https://example.invalid/upload"}))
                    }
                    (Method::GET, "/graph.microsoft.com/v1.0/me/messages/received/attachments/pdf") => {
                        assert_eq!(headers["authorization"], "Bearer test-access-token");
                        (StatusCode::OK, json!({"id":"pdf","name":"sample.pdf","size":3,"contentType":"application/pdf","@odata.type":"#microsoft.graph.fileAttachment"}))
                    }
                    (Method::POST, "/graph.microsoft.com/v1.0/me/messages/draft-123/send") => {
                        assert_eq!(headers["authorization"], "Bearer test-access-token");
                        assert!(body.is_empty());
                        return StatusCode::ACCEPTED.into_response();
                    }
                    (Method::GET, "/graph.microsoft.com/v1.0/me/mailFolders/inbox/messageRules") => {
                        assert_eq!(headers["authorization"], "Bearer test-access-token");
                        (StatusCode::OK, json!({"value":[{"id":"created","displayName":"Categorize"}]}))
                    }
                    (Method::POST, "/graph.microsoft.com/v1.0/me/mailFolders/inbox/messageRules") => {
                        assert_eq!(headers["authorization"], "Bearer test-access-token");
                        let body: Value = serde_json::from_slice(&body).unwrap();
                        assert_eq!(body, json!({"displayName":"Categorize","sequence":1,"isEnabled":true,"conditions":{},"actions":{"assignCategories":["blue"]}}));
                        (StatusCode::CREATED, json!({"id":"created","displayName":"Categorize","isEnabled":true}))
                    }
                    (Method::PATCH, "/graph.microsoft.com/v1.0/me/mailFolders/inbox/messageRules/created") => {
                        let body: Value = serde_json::from_slice(&body).unwrap();
                        assert_eq!(body, json!({"isEnabled":false,"sequence":2}));
                        (StatusCode::OK, json!({"id":"created","isEnabled":false,"sequence":2}))
                    }
                    (Method::DELETE, "/graph.microsoft.com/v1.0/me/mailFolders/inbox/messageRules/created") => (StatusCode::NO_CONTENT, json!({})),
                    (Method::DELETE, "/graph.microsoft.com/v1.0/me/mailFolders/inbox/messageRules/denied") => (StatusCode::FORBIDDEN, json!({})),
                    (Method::DELETE, "/graph.microsoft.com/v1.0/me/mailFolders/obsolete") => {
                        assert_eq!(headers["authorization"], "Bearer test-access-token");
                        deletions.fetch_add(1, Ordering::SeqCst);
                        (StatusCode::NO_CONTENT, json!({}))
                    }
                    (Method::POST, "/graph.microsoft.com/v1.0/me/messages/first/move") => {
                        assert_eq!(headers["authorization"], "Bearer test-access-token");
                        let body: Value = serde_json::from_slice(&body).unwrap();
                        assert_eq!(body, json!({"destinationId":"archive"}));
                        (StatusCode::CREATED, json!({"id":"moved-1","parentFolderId":"archive-id"}))
                    }
                    (Method::POST, "/graph.microsoft.com/v1.0/me/messages/unconfirmed/move") => (
                        StatusCode::NOT_FOUND,
                        json!({"error":{"code":"ErrorItemNotFound","message":"Message not found"}}),
                    ),
                    (Method::POST, "/graph.microsoft.com/v1.0/me/messages/remaining/move") => (
                        StatusCode::CREATED,
                        json!({"id":"unexpected","parentFolderId":"archive-id"}),
                    ),
                    _ => (StatusCode::NOT_FOUND, json!({})),
                };
                (status, Json(result)).into_response()
                }
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let gw = Gateway::spawn(&upstream);
    let url = |path: &str| format!("{}{path}", gw.base);
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap();
    let owner = register(&http, &gw.base, "outlook-owner", None).await;
    http.post(url("/api/email/config/outlook"))
        .bearer_auth(&owner)
        .json(&json!({"clientId":"test-client","clientSecret":"test-secret"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let connect: Value = http
        .get(url("/api/email/connect/outlook"))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let auth_url = url::Url::parse(connect["authUrl"].as_str().unwrap()).unwrap();
    let (_, state) = auth_url
        .query_pairs()
        .find(|(key, _)| key == "state")
        .unwrap();
    let mut callback_url = url::Url::parse(&url("/api/email/oauth/callback")).unwrap();
    callback_url
        .query_pairs_mut()
        .append_pair("code", "test-code")
        .append_pair("state", &state);
    let callback = http
        .get(callback_url)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(!callback.contains("Connection failed"), "{callback}");
    let accounts: Value = http
        .get(url("/api/email/accounts"))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let account_id = accounts["accounts"][0]["id"].as_str().unwrap();
    let session: Value = http
        .post(url("/api/sessions"))
        .bearer_auth(&owner)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    std::fs::write(gw.directory.join("attachment.bin"), [0, 0x80, 0xff]).unwrap();
    let run_tool = |bearer: &str, session_id: &Value, tool: &str, input: Value, action: &str| {
        let request = http
            .post(url("/api/tools/execute"))
            .bearer_auth(bearer)
            .json(&json!({"tool":tool,"sessionId":session_id,"input":input}));
        let bearer = bearer.to_owned();
        let action = action.to_owned();
        let (http, url) = (&http, &url);
        let decide = async move {
            let approval = tokio::time::timeout(Duration::from_secs(8), async {
                loop {
                    let pending: Value = http
                        .get(url("/api/consent/pending"))
                        .bearer_auth(&bearer)
                        .send()
                        .await
                        .unwrap()
                        .error_for_status()
                        .unwrap()
                        .json()
                        .await
                        .unwrap();
                    if let Some(id) = pending["requests"][0]["id"].as_str() {
                        break id.to_owned();
                    }
                    tokio::time::sleep(Duration::from_millis(25)).await;
                }
            })
            .await
            .expect("Outlook mutation must request consent");
            http.post(url(&format!("/api/consent/{approval}/{action}")))
                .bearer_auth(&bearer)
                .json(&json!({}))
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap();
        };
        async move {
            let (response, ()) = tokio::join!(request.send(), decide);
            response
                .unwrap()
                .error_for_status()
                .unwrap()
                .json::<Value>()
                .await
                .unwrap()
        }
    };

    let upload = |path: &str, action: &str| {
        run_tool(
            &owner,
            &session["id"],
            "email_draft_attachment_add",
            json!({"id":"draft-123","accountId":account_id,"path":path}),
            action,
        )
    };
    let denied = upload("attachment.bin", "reject").await;
    assert_eq!(denied["ok"], false, "{denied}");
    assert_eq!(denied["data"]["consentRejected"], true, "{denied}");
    let out_of_scope = upload("../attachment.bin", "approve").await;
    assert_eq!(out_of_scope["ok"], false, "{out_of_scope}");
    assert!(
        out_of_scope["message"]
            .as_str()
            .unwrap()
            .contains("relative file path")
    );
    assert_eq!(uploads.load(Ordering::SeqCst), 0);
    let attached = upload("attachment.bin", "approve").await;
    assert_eq!(attached["ok"], true, "{attached}");
    assert_eq!(attached["data"]["id"], "attachment-123", "{attached}");
    assert_eq!(attached["data"]["accountId"], account_id, "{attached}");
    assert_eq!(uploads.load(Ordering::SeqCst), 1);
    let mut observer = attachment_socket(&gw.base, &owner).await;
    let mut device = attachment_socket(&gw.base, &owner).await;
    let node = "outlook-attachment-device";
    let root = "/paired-only/workspace";
    socket_send(
        &mut device,
        "node.hello",
        json!({
            "id":node,"name":"Attachment Device","platform":"linux","role":"desktop","pairCredential":true,
        }),
    )
    .await;
    assert_eq!(
        socket_event(&mut observer, "node.updated").await["id"],
        node
    );
    assert_eq!(
        socket_event(&mut device, "node.credential").await["nodeId"],
        node
    );
    socket_send(
        &mut device,
        "fs.register-node",
        json!({
            "id":node,"name":"Attachment Device","platform":"linux","confirmRegistration":true,
        }),
    )
    .await;
    assert_eq!(
        socket_event(&mut device, "node.registration").await["ok"],
        true
    );
    let grant = |allowed| {
        json!({
            "requestId": format!("filesystem-{allowed}"),"nodeId":node,"grants":{"filesystem":allowed}
        })
    };
    socket_send(&mut observer, "nodes.update-permissions", grant(true)).await;
    socket_event(&mut observer, "nodes.permissions.saved").await;
    let remote_session: Value = http
        .post(url("/api/sessions"))
        .bearer_auth(&owner)
        .json(&json!({"nodeId":node,"projectPath":root}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let remote_upload = |action: &str| {
        run_tool(
            &owner,
            &remote_session["id"],
            "email_draft_attachment_add",
            json!({"id":"draft-123","accountId":account_id,"path":"attachment.bin"}),
            action,
        )
    };
    let denied = remote_upload("reject").await;
    assert_eq!(denied["data"]["consentRejected"], true, "{denied}");
    assert_eq!(uploads.load(Ordering::SeqCst), 1);
    let (attached, ()) = tokio::join!(remote_upload("approve"), async {
        let chunk = socket_event(&mut device, "fs.op-request").await;
        assert_eq!(chunk["op"], "readProjectBinaryChunk");
        assert_eq!(chunk["projectRoot"], root);
        assert_eq!(chunk["path"], "attachment.bin");
        assert_eq!(chunk["offset"], 0);
        assert!(chunk["revision"].is_null());
        socket_send(
            &mut device,
            "fs.op-response",
            json!({
                "requestId":chunk["requestId"],
                "result":{"content":"AID/","offset":0,"size":3,"revision":"remote-small"},
            }),
        )
        .await;
    });
    assert_eq!(attached["data"]["id"], "attachment-123", "{attached}");
    assert_eq!(uploads.load(Ordering::SeqCst), 2);
    let (revoked, ()) = tokio::join!(remote_upload("approve"), async {
        let chunk = socket_event(&mut device, "fs.op-request").await;
        socket_send(&mut observer, "nodes.update-permissions", grant(false)).await;
        socket_event(&mut observer, "nodes.permissions.saved").await;
        socket_send(
            &mut device,
            "fs.op-response",
            json!({
                "requestId":chunk["requestId"],
                "result":{"content":"AID/","offset":0,"size":3,"revision":"remote-revoked"},
            }),
        )
        .await;
    });
    assert!(
        revoked["message"]
            .as_str()
            .unwrap()
            .contains("not granted filesystem"),
        "{revoked}"
    );
    assert_eq!(uploads.load(Ordering::SeqCst), 2);
    socket_send(&mut observer, "nodes.update-permissions", grant(true)).await;
    socket_event(&mut observer, "nodes.permissions.saved").await;
    let (large, ()) = tokio::join!(remote_upload("approve"), async {
        for (index, offset) in (0..LARGE_SIZE).step_by(CHUNK_SIZE).enumerate() {
            let chunk = socket_event(&mut device, "fs.op-request").await;
            assert_eq!(chunk["op"], "readProjectBinaryChunk");
            assert_eq!(chunk["offset"], offset);
            assert_eq!(chunk["projectRoot"], root);
            assert_eq!(
                chunk["revision"],
                if index == 0 {
                    Value::Null
                } else {
                    json!("remote-large")
                }
            );
            let content = STANDARD.encode(vec![index as u8; (LARGE_SIZE - offset).min(CHUNK_SIZE)]);
            socket_send(&mut device, "fs.op-response", json!({
                "requestId":chunk["requestId"],
                "result":{"content":content,"offset":offset,"size":LARGE_SIZE,"revision":"remote-large"},
            })).await;
        }
    });
    assert!(
        large["message"]
            .as_str()
            .unwrap()
            .contains("unexpected upload endpoint"),
        "{large}"
    );
    assert_eq!(large_uploads.load(Ordering::SeqCst), 1);

    let sent = run_tool(
        &owner,
        &session["id"],
        "email_draft_send",
        json!({"id":"draft-123"}),
        "approve",
    )
    .await;
    assert_eq!(sent["ok"], true, "{sent}");
    assert_eq!(sent["data"]["accountId"], account_id, "{sent}");
    assert_eq!(sent["data"]["draftMessageId"], "draft-123", "{sent}");

    let save = |path: &str, action: &str| {
        run_tool(
            &owner,
            &session["id"],
            "email_attachment_save",
            json!({"id":"received","attachmentId":"pdf","accountId":account_id,"path":path}),
            action,
        )
    };
    let path = ".jait/artifacts/saved.pdf";
    let destination = gw.directory.join(path);
    let denied = save(path, "reject").await;
    assert_eq!(denied["data"]["consentRejected"], true, "{denied}");
    assert!(!destination.exists());
    let invalid = save("../outside.pdf", "approve").await;
    assert_eq!(invalid["ok"], false, "{invalid}");
    let saved = save(path, "approve").await;
    assert_eq!(saved["ok"], true, "{saved}");
    assert_eq!(
        saved["data"],
        json!({
            "accountId": account_id,
            "path": path,
            "name": "sample.pdf",
            "contentType": "application/pdf",
            "size": 3,
            "pageLinks": [{"pageId":"email","title":"Email","href":"/emails"}],
        })
    );
    assert_eq!(std::fs::read(&destination).unwrap(), [0x25, 0x80, 0xff]);
    let existing = save("attachment.bin", "approve").await;
    assert_eq!(existing["ok"], false, "{existing}");
    assert_eq!(
        std::fs::read(gw.directory.join("attachment.bin")).unwrap(),
        [0, 0x80, 0xff]
    );

    let run_rule = |tool: &str, details: Value, action: &str| {
        let mut input = details;
        input["accountId"] = json!(account_id);
        run_tool(&owner, &session["id"], tool, input, action)
    };
    let listed = run_rule("email_rules", json!({}), "approve").await;
    assert_eq!(listed["data"]["rules"][0]["id"], "created", "{listed}");
    let invalid_cursor = run_rule(
        "email_rules",
        json!({"cursor":"https://graph.microsoft.com/v1.0/me/messages"}),
        "approve",
    )
    .await;
    assert!(
        invalid_cursor["message"]
            .as_str()
            .unwrap()
            .contains("Invalid Outlook pagination cursor"),
        "{invalid_cursor}"
    );
    let rule = json!({"displayName":" Categorize ","sequence":1,"isEnabled":true,"conditions":{},"actions":{"assignCategories":[" blue "]}});
    let rejected = run_rule("email_rule_create", json!({"rule":rule}), "reject").await;
    assert_eq!(rejected["data"]["consentRejected"], true, "{rejected}");
    let created = run_rule("email_rule_create", json!({"rule":rule}), "approve").await;
    assert_eq!(created["data"]["id"], "created", "{created}");
    let updated = run_rule(
        "email_rule_update",
        json!({"ruleId":"created","patch":{"isEnabled":false,"sequence":2}}),
        "approve",
    )
    .await;
    assert_eq!(updated["data"]["isEnabled"], false, "{updated}");
    let invalid = run_rule(
        "email_rule_update",
        json!({"ruleId":"created","patch":{"actions":{"markAsRead":false}}}),
        "approve",
    )
    .await;
    assert!(
        invalid["message"]
            .as_str()
            .unwrap()
            .contains("Specify at least one action"),
        "{invalid}"
    );
    let deleted_rule = run_rule("email_rule_delete", json!({"ruleId":"created"}), "approve").await;
    assert_eq!(
        deleted_rule["data"]["accountId"], account_id,
        "{deleted_rule}"
    );
    let forbidden = run_rule("email_rule_delete", json!({"ruleId":"denied"}), "approve").await;
    assert!(
        forbidden["message"]
            .as_str()
            .unwrap()
            .contains("MailboxSettings.ReadWrite"),
        "{forbidden}"
    );

    let delete = |bearer: &str, session_id: &Value, action: &str| {
        run_tool(
            bearer,
            session_id,
            "email_folder_delete",
            json!({"accountId":account_id,"folderId":"obsolete"}),
            action,
        )
    };
    let denied = delete(&owner, &session["id"], "reject").await;
    assert_eq!(denied["data"]["consentRejected"], true, "{denied}");
    assert_eq!(deletions.load(Ordering::SeqCst), 0);

    let invitation: Value = http
        .post(url("/api/auth/invitations"))
        .bearer_auth(&owner)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let other = register(
        &http,
        &gw.base,
        "outlook-other",
        invitation["invitation"].as_str(),
    )
    .await;
    let other_session: Value = http
        .post(url("/api/sessions"))
        .bearer_auth(&other)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let foreign = delete(&other, &other_session["id"], "approve").await;
    assert_eq!(foreign["ok"], false, "{foreign}");
    assert_eq!(deletions.load(Ordering::SeqCst), 0);
    let deleted = delete(&owner, &session["id"], "approve").await;
    assert_eq!(deleted["ok"], true, "{deleted}");
    assert_eq!(deleted["data"]["accountId"], account_id);
    assert_eq!(deletions.load(Ordering::SeqCst), 1);

    let partial = run_tool(&owner, &session["id"], "email_message_transfer_many", json!({
        "accountId":account_id, "ids":["first","unconfirmed","remaining"], "destinationId":"archive", "action":"move",
    }), "approve").await;
    assert_eq!(partial["ok"], false, "{partial}");
    assert_eq!(partial["data"]["accountId"], account_id, "{partial}");
    assert_eq!(
        partial["data"]["transferred"],
        json!([{"sourceId":"first","id":"moved-1","folderId":"archive-id"}]),
        "{partial}"
    );
    assert_eq!(partial["data"]["unconfirmedId"], "unconfirmed", "{partial}");
    assert_eq!(
        partial["data"]["remainingIds"],
        json!(["remaining"]),
        "{partial}"
    );
    server.abort();
}
