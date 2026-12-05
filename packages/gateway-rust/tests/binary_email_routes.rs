//! Black-box HTTP tests for all 16 `/api/email/*` routes through the composed `jait-gateway` binary.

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
    db_path: PathBuf,
    base: String,
}

impl Gateway {
    fn spawn() -> Self {
        let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/disposable")
            .join(format!("binary-email-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        let directory = directory.canonicalize().unwrap();
        let db_path = directory.join("gateway.sqlite");
        let mut child = Command::new(env!("CARGO_BIN_EXE_jait-gateway"))
            .env_clear()
            .env("HOME", &directory)
            .env("JAIT_RUST_APPLICATION", "1")
            .env("JAIT_RUST_PORT", "0")
            .env("JAIT_RUST_DB", &db_path)
            .env("JAIT_RUST_PROJECT_ROOT", &directory)
            .env("JWT_SECRET", "binary-email-secret")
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
    invitation: Option<&str>,
) -> (String, String) {
    let mut payload = json!({ "username": username, "password": password });
    if let Some(invitation) = invitation {
        payload["invitation"] = json!(invitation);
    }
    let response = client
        .post(format!("{base}/api/auth/register"))
        .json(&payload)
        .send()
        .await
        .unwrap();
    assert!(response.status().is_success());
    let body: Value = response.json().await.unwrap();
    (
        body["access_token"].as_str().unwrap().to_owned(),
        body["user"]["id"].as_str().unwrap().to_owned(),
    )
}

async fn sign_in_invited(
    client: &reqwest::Client,
    base: &str,
    owner_token: &str,
    username: &str,
    password: &str,
) -> (String, String) {
    let response = client
        .post(format!("{base}/api/auth/invitations"))
        .bearer_auth(owner_token)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 200);
    let body: Value = response.json().await.unwrap();
    let invitation = body["invitation"]
        .as_str()
        .expect("registration invitation");
    sign_in(client, base, username, password, Some(invitation)).await
}

#[tokio::test]
async fn email_routes_enforce_auth_ownership_and_native_protocol_host_through_the_binary() {
    let gw = Gateway::spawn();
    let http = client();

    // Unauthenticated requests are rejected with 401.
    for path in [
        "/api/email/config",
        "/api/email/accounts",
        "/api/email/discover?email=user@example.com",
        "/api/email/folders",
        "/api/email/messages",
    ] {
        let res = http.get(format!("{}{path}", gw.base)).send().await.unwrap();
        assert_eq!(res.status().as_u16(), 401, "expected 401 for GET {path}");
    }

    let (owner_token, owner_id) =
        sign_in(&http, &gw.base, "email-owner", "StrongPass123!", None).await;
    let (other_token, _other_id) = sign_in_invited(
        &http,
        &gw.base,
        &owner_token,
        "email-other",
        "StrongPass123!",
    )
    .await;

    // 1. GET /api/email/config — initially unconfigured.
    let res = http
        .get(format!("{}/api/email/config", gw.base))
        .bearer_auth(&owner_token)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 200);
    let body: Value = res.json().await.unwrap();
    assert_eq!(body["providers"]["gmail"], json!(false));
    assert_eq!(body["providers"]["outlook"], json!(false));

    // 2. POST /api/email/config/:provider — save Gmail OAuth app credentials.
    let res = http
        .post(format!("{}/api/email/config/gmail", gw.base))
        .bearer_auth(&owner_token)
        .json(&json!({
            "clientId": "test-gmail-client-id.apps.googleusercontent.com",
            "clientSecret": "test-gmail-client-secret"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 200);
    assert_eq!(res.json::<Value>().await.unwrap()["ok"], json!(true));

    // Verify config reflects saved credentials for owner only.
    let res = http
        .get(format!("{}/api/email/config", gw.base))
        .bearer_auth(&owner_token)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 200);
    assert_eq!(
        res.json::<Value>().await.unwrap()["providers"]["gmail"],
        json!(true)
    );

    let res = http
        .get(format!("{}/api/email/config", gw.base))
        .bearer_auth(&other_token)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 200);
    assert_eq!(
        res.json::<Value>().await.unwrap()["providers"]["gmail"],
        json!(false)
    );

    // 3. GET /api/email/connect/:provider — returns Google OAuth URL.
    let res = http
        .get(format!("{}/api/email/connect/gmail", gw.base))
        .bearer_auth(&owner_token)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 200);
    let connect_body: Value = res.json().await.unwrap();
    let auth_url = connect_body["authUrl"].as_str().unwrap();
    assert!(
        auth_url.starts_with("https://accounts.google.com/o/oauth2/v2/auth?"),
        "unexpected auth url: {auth_url}"
    );
    assert!(auth_url.contains("state="));

    // 4. GET /api/email/oauth/callback — rejects forged Origin, handles error & missing code.
    let res = http
        .get(format!(
            "{}/api/email/oauth/callback?error=access_denied",
            gw.base
        ))
        .header("Origin", "https://evil.example")
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 403);

    let res = http
        .get(format!(
            "{}/api/email/oauth/callback?error=access_denied",
            gw.base
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 200);
    let html = res.text().await.unwrap();
    assert!(html.contains("Connection failed"));
    assert!(html.contains("access_denied"));

    let res = http
        .get(format!("{}/api/email/oauth/callback", gw.base))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 200);
    assert!(
        res.text()
            .await
            .unwrap()
            .contains("Missing authorization code.")
    );

    // 5. GET /api/email/accounts — empty initially.
    let res = http
        .get(format!("{}/api/email/accounts", gw.base))
        .bearer_auth(&owner_token)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 200);
    assert_eq!(res.json::<Value>().await.unwrap()["accounts"], json!([]));

    // 6. POST /api/email/accounts — validates input & enforces SSRF guard on private IMAP/SMTP host
    // (must NOT return the old NoMailProtocol stub error).
    let res = http
        .post(format!("{}/api/email/accounts", gw.base))
        .bearer_auth(&owner_token)
        .json(&json!({
            "email": "owner@example.com",
            "imap": { "host": "127.0.0.1", "port": 993, "secure": true, "user": "owner@example.com", "password": "pw" },
            "smtp": { "host": "127.0.0.1", "port": 465, "secure": true, "user": "owner@example.com", "password": "pw" }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 400);
    let err_msg = res.json::<Value>().await.unwrap()["error"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        !err_msg.contains("not available in the Rust gateway yet"),
        "unexpected fail-closed stub error: {err_msg}"
    );

    // 7. GET /api/email/discover — rejects missing email.
    let res = http
        .get(format!("{}/api/email/discover", gw.base))
        .bearer_auth(&owner_token)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 400);

    // Seed an owned account row in SQLite to exercise PATCH, DELETE, and POST /api/email/images
    // plus cross-user 404 isolation.
    {
        let conn = rusqlite::Connection::open(&gw.db_path).unwrap();
        let now = "2026-12-03T23:00:00Z";
        conn.execute(
            "INSERT INTO email_accounts (id, user_id, provider, email, display_name, status, created_at, updated_at)
             VALUES (?1, ?2, 'imap', 'owner@example.com', 'Owner Mail', 'connected', ?3, ?3)",
            rusqlite::params!["acct-owner-1", &owner_id, now],
        )
        .unwrap();
    }

    let res = http
        .get(format!("{}/api/email/accounts", gw.base))
        .bearer_auth(&owner_token)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 200);
    let accounts = res.json::<Value>().await.unwrap();
    assert_eq!(accounts["accounts"].as_array().unwrap().len(), 1);
    assert_eq!(accounts["accounts"][0]["id"], json!("acct-owner-1"));

    // Other user cannot see or mutate owner's account.
    let res = http
        .get(format!("{}/api/email/accounts", gw.base))
        .bearer_auth(&other_token)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 200);
    assert_eq!(res.json::<Value>().await.unwrap()["accounts"], json!([]));

    let res = http
        .patch(format!("{}/api/email/accounts/acct-owner-1", gw.base))
        .bearer_auth(&other_token)
        .json(&json!({ "displayName": "Hijacked" }))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 404);

    // A cold cache answers without reading the mailbox or its missing credentials.
    let cached = format!(
        "{}/api/email/messages?accountId=acct-owner-1&cached=true",
        gw.base
    );
    let res = http
        .get(&cached)
        .bearer_auth(&owner_token)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 200);
    assert_eq!(res.json::<Value>().await.unwrap(), json!({"messages":null}));
    let res = http
        .get(cached)
        .bearer_auth(&other_token)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 400);

    // 8. PATCH /api/email/accounts/:id — owner updates displayName.
    let res = http
        .patch(format!("{}/api/email/accounts/acct-owner-1", gw.base))
        .bearer_auth(&owner_token)
        .json(&json!({ "displayName": "Work Inbox" }))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 200);
    let updated: Value = res.json().await.unwrap();
    assert_eq!(updated["account"]["displayName"], json!("Work Inbox"));

    // 9. POST /api/email/images — owned account succeeds (empty + blocked private URLs omitted).
    let res = http
        .post(format!("{}/api/email/images", gw.base))
        .bearer_auth(&owner_token)
        .json(&json!({
            "accountId": "acct-owner-1",
            "urls": ["http://127.0.0.1:1/secret.png"]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 200);
    assert_eq!(res.json::<Value>().await.unwrap()["images"], json!({}));

    let res = http
        .post(format!("{}/api/email/images", gw.base))
        .bearer_auth(&other_token)
        .json(&json!({ "accountId": "acct-owner-1", "urls": [] }))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 404);

    // 10. DELETE /api/email/accounts/:id — other user gets 404, owner succeeds.
    let res = http
        .delete(format!("{}/api/email/accounts/acct-owner-1", gw.base))
        .bearer_auth(&other_token)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 404);

    let res = http
        .delete(format!("{}/api/email/accounts/acct-owner-1", gw.base))
        .bearer_auth(&owner_token)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 200);
    assert_eq!(res.json::<Value>().await.unwrap()["ok"], json!(true));

    // 11-16. Mailbox endpoints (folders, messages, get, tag, delete, send) exercise the real
    // EmailService + NativeProtocolHost path without any fail-closed stub.
    let res = http
        .get(format!("{}/api/email/folders", gw.base))
        .bearer_auth(&owner_token)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 400);
    let err = res.json::<Value>().await.unwrap()["error"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        !err.contains("not available in the Rust gateway yet"),
        "{err}"
    );

    let res = http
        .get(format!(
            "{}/api/email/messages?folder=INBOX&limit=10",
            gw.base
        ))
        .bearer_auth(&owner_token)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 400);
    let err = res.json::<Value>().await.unwrap()["error"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        !err.contains("not available in the Rust gateway yet"),
        "{err}"
    );

    let res = http
        .get(format!("{}/api/email/messages/msg-1", gw.base))
        .bearer_auth(&owner_token)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 400);
    let err = res.json::<Value>().await.unwrap()["error"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        !err.contains("not available in the Rust gateway yet"),
        "{err}"
    );

    let res = http
        .post(format!("{}/api/email/messages/msg-1/tag", gw.base))
        .bearer_auth(&owner_token)
        .json(&json!({ "add": ["STARRED"], "remove": [] }))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 400);
    let err = res.json::<Value>().await.unwrap()["error"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        !err.contains("not available in the Rust gateway yet"),
        "{err}"
    );

    let res = http
        .post(format!("{}/api/email/messages/msg-1/delete", gw.base))
        .bearer_auth(&owner_token)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 400);
    let err = res.json::<Value>().await.unwrap()["error"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        !err.contains("not available in the Rust gateway yet"),
        "{err}"
    );

    let res = http
        .post(format!("{}/api/email/send", gw.base))
        .bearer_auth(&owner_token)
        .json(&json!({ "subject": "Hello", "body": "World" }))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 400);
    assert_eq!(
        res.json::<Value>().await.unwrap()["error"],
        json!("A recipient is required")
    );
}
