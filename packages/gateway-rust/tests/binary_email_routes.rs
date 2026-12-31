//! Black-box HTTP tests for `/api/email/*` routes through the composed `jait-gateway` binary.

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
        Self::spawn_with_env(&[])
    }

    fn spawn_with_env(extra_env: &[(&str, &str)]) -> Self {
        let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/disposable")
            .join(format!("binary-email-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        let directory = directory.canonicalize().unwrap();
        let db_path = directory.join("gateway.sqlite");
        let mut command = Command::new(env!("CARGO_BIN_EXE_jait-gateway"));
        command
            .env_clear()
            .env("HOME", &directory)
            .env("JAIT_RUST_APPLICATION", "1")
            .env("JAIT_RUST_PORT", "0")
            .env("JAIT_RUST_DB", &db_path)
            .env("JAIT_RUST_PROJECT_ROOT", &directory)
            .env("JWT_SECRET", "binary-email-secret");
        for (key, value) in extra_env {
            command.env(key, value);
        }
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

    // Review must hide foreign accounts just as it hides unknown ones.
    let draft_url = format!("{}/api/email/draft", gw.base);
    let review =
        |account: &str| json!({"accountId": account, "id": "private-draft", "action": "review"});
    let anonymous = http
        .post(&draft_url)
        .json(&review("acct-owner-1"))
        .send()
        .await
        .unwrap();
    assert_eq!(anonymous.status().as_u16(), 401);
    let denial = anonymous.text().await.unwrap();
    for private in ["owner@example.com", "acct-owner-1", "private-draft"] {
        assert!(!denial.contains(private));
    }
    for account in ["acct-owner-1", "absent-account"] {
        let response = http
            .post(&draft_url)
            .bearer_auth(&other_token)
            .json(&review(account))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status().as_u16(), 404);
        assert_eq!(
            response.json::<Value>().await.unwrap(),
            json!({"error": "Account not found"})
        );
    }
    let incomplete = http
        .post(&draft_url)
        .bearer_auth(&owner_token)
        .json(&json!({"accountId": "acct-owner-1", "action": "review"}))
        .send()
        .await
        .unwrap();
    assert_eq!(incomplete.status().as_u16(), 400);
    assert_eq!(
        incomplete.json::<Value>().await.unwrap(),
        json!({"error": "Missing draft id"})
    );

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

// Public, generated RFC 2606 `.test` fixture cert/key for `mail.jait.test`; never a production identity.
const MAIL_TEST_CERT_DER_B64: &str = "MIIDUjCCAjqgAwIBAgIUHISd2b8hGbWdLuJ5h8Yax7WWWFUwDQYJKoZIhvcNAQELBQAwGTEXMBUGA1UEAwwObWFpbC5qYWl0LnRlc3QwHhcNMjYxMjA2MTAzMTQ2WhcNMzYxMjAzMTAzMTQ2WjAZMRcwFQYDVQQDDA5tYWlsLmphaXQudGVzdDCCASIwDQYJKoZIhvcNAQEBBQADggEPADCCAQoCggEBAN1CMLLUx3dr70UZaGvHxIIsRi6LpIO2Nm5A7EtE/cgz9wiWa/NcJ4HtDGKWnAQ7I6YUdraSOG4qnOWWKhz5HtZi6G/FS02kSFh2M+xWyEvc+dG7ODZ9u2FagYIzm6kIed+ph4UaoXYQ3SgKnWdNEVl0tdk0tirhVOfC0vy4OJKTiRWQmCAxK/SQr+LaHky8Vh18efJDjBX6/MkNGVH3mSzmcuDEN2HBMZITXe15RozpU0x+f1LkO5ssL2GF8fGrsBLv/DHbSbMjplMeX/0sWeWwzq1XcndDlkJp8W7we53IzvPva2bSQUjrmBvcIwxfU7e2iXYqZTQMwzMNVb0N64MCAwEAAaOBkTCBjjAdBgNVHQ4EFgQUvPo7HKiteTqtJZQB4DCHtWRmAPswHwYDVR0jBBgwFoAUvPo7HKiteTqtJZQB4DCHtWRmAPswGQYDVR0RBBIwEIIObWFpbC5qYWl0LnRlc3QwDAYDVR0TAQH/BAIwADAOBgNVHQ8BAf8EBAMCBaAwEwYDVR0lBAwwCgYIKwYBBQUHAwEwDQYJKoZIhvcNAQELBQADggEBABm0y3MfBqZkfkF5COPFGCqmfhHaCZha+pfxAAih0NDOz/TwBxW/1v7B3dZGJCfY7ri7jf0ZPEqsfT174eg8N/JTpxttjlLC8rnGYhw9KVUKH3nyi+sBwQkwrOUgnw4KwE6sWejUjZPofgOG/OmkMANjMTuD8lPAJPFGuRVDrZMUDQKrLyFlPV+3UAmgWLxm1s7sp5M5NBuTK7wwqFPxSFXgyoOxTEYKtgg0yKFaRDWRpVUD8OKkw2nOVGjeVHQlIlJIpNNIL2xIMAw4IcHqV/5PFN3LLQ6h/REq2wmwNyljr28oLcn1ZfdPxqJm4O23AzvL+q2CSG8jZ7CMPs7oBbo=";
const MAIL_TEST_KEY_PKCS8_DER_B64: &str = "MIIEvwIBADANBgkqhkiG9w0BAQEFAASCBKkwggSlAgEAAoIBAQDdQjCy1Md3a+9FGWhrx8SCLEYui6SDtjZuQOxLRP3IM/cIlmvzXCeB7QxilpwEOyOmFHa2kjhuKpzllioc+R7WYuhvxUtNpEhYdjPsVshL3PnRuzg2fbthWoGCM5upCHnfqYeFGqF2EN0oCp1nTRFZdLXZNLYq4VTnwtL8uDiSk4kVkJggMSv0kK/i2h5MvFYdfHnyQ4wV+vzJDRlR95ks5nLgxDdhwTGSE13teUaM6VNMfn9S5DubLC9hhfHxq7AS7/wx20mzI6ZTHl/9LFnlsM6tV3J3Q5ZCafFu8HudyM7z72tm0kFI65gb3CMMX1O3tol2KmU0DMMzDVW9DeuDAgMBAAECggEAOWbjMHoQd7SKYlBprVCp9CWdXZT/7OXYcDkqtIplFswYgmNYBU56t3Py2x78wgI/yOYVOF9uAXLPuqZ/LX4aGH+XkuvKEg4VcNHVvbJ0C258Z4OdXVG4S9UJtWhDMZLP341hadBTZEiSv8ElPfgaEK29Qekxe6Vy/B+o0kTO9IOThCZmyoH4qAdjPyubJjESih4aW0l7lgTootk8whiIHxsZvyVBXItDQYb8RRUhAfj/OMD4ARn0NN5Z1TAXr2jXy6ilXuKmNWa4G4DpWkbeURXflX1qYe6uF7A7vdCqCZSVbp7efiQJIms62x4xX+k9u8IHWEocETYbb1OnsIF5oQKBgQD74eSZ5zYLmf+HWfPLGe/qPgaiVidPhIgnIP7Ez1glhWrhDHupmctATAChvfiezGbgt+xMuCmWqlNp1wrfTAg3Zra46fnWu30m5NIid0EcVJPQUE/jJSMZCX5/2PkDuYCs39vu5TYrevTg+zKp9SfdQSZNklXRXP4u2fzZJ5mRIQKBgQDg4COWrf1MsguWRiQTKmx4O0QO1OI3xckRqSRXXbExVdeoeH2iw/gF9vRgYmcn0m1GamEtT5rRSQKHMs6na92tWShBhMjK3+g+CWFvRlyT5QVYOxeJba333EOSMpwKDr9CxVFnqvRpHvhnsuBBsDZvzPRMcouOGy97xsnAHiiUIwKBgQCa1WtO6AAi9ZFMRJFGgjUmiuZNGCSmDtQbKX8ywDpxJihjGudRhEaayZ2Bz2NrSj7bWHQbXQHDqgQIhbYbOYO7eppL5Rg9VZdDN1ms8h3GKn+KiDPzbzq6A0oNkPTRw1BD9IAfxCqeY8DwI7orG5ZbvdarzI6QWletuTZizqLpwQKBgQDaNkXykpWIlgEOarPY8ULejMwnBEccTc4mWBaOvLkUIbOqpHltt3J2/0P2P6bQCq7FNLdly6h0y78rSI8mAVLUQv8ATQS3cP0hLeMhoop1bTh5fKYDUq4NJe1f8cJfNB4+gdDTox2W4Fm17usUcxTv+ldZ05E+bXzvRGBEED/aNwKBgQCPvx+I0fugQkitZ8MDVGXEynLIHWMXu4sdXrkGcj+XLmChFXU1n4b2zlkCVEQwFgp4It4sbx4Q8PfQjx8k1n2zR7JTQy6ymmXwidniO8lrs5v2WqG5VGFhkXOsetNOmDCn8kwIY4BYS5BZmDtDSSRKWd+DFdXrPGKlWrpVyRkV3Q==";

fn mail_tls_acceptor() -> tokio_rustls::TlsAcceptor {
    use base64::Engine;
    use tokio_rustls::rustls::{
        ServerConfig,
        pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer},
    };
    let cert = CertificateDer::from(
        base64::engine::general_purpose::STANDARD
            .decode(MAIL_TEST_CERT_DER_B64)
            .unwrap(),
    );
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(
        base64::engine::general_purpose::STANDARD
            .decode(MAIL_TEST_KEY_PKCS8_DER_B64)
            .unwrap(),
    ));
    let config = ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(vec![cert], key)
        .unwrap();
    tokio_rustls::TlsAcceptor::from(std::sync::Arc::new(config))
}

#[derive(Default)]
struct MailServerLog {
    imap_commands: std::sync::Mutex<Vec<String>>,
    smtp_data: std::sync::Mutex<Vec<String>>,
}

async fn start_tls_imap_server(
    acceptor: tokio_rustls::TlsAcceptor,
    log: std::sync::Arc<MailServerLog>,
) -> u16 {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader as TokioBufReader};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let header_bytes = b"From: Alice <alice@example.com>\r\nTo: owner@example.com\r\nSubject: Native IMAP Check\r\nDate: Sun, 06 Dec 2026 10:00:00 +0000\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n";
        let full_bytes = b"From: Alice <alice@example.com>\r\nTo: owner@example.com\r\nSubject: Native IMAP Check\r\nDate: Sun, 06 Dec 2026 10:00:00 +0000\r\nMessage-ID: <imap-42@example.com>\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nHello from real TLS IMAP!\r\n";
        loop {
            let Ok((tcp, _)) = listener.accept().await else {
                break;
            };
            let acceptor = acceptor.clone();
            let log = log.clone();
            tokio::spawn(async move {
                let Ok(tls) = acceptor.accept(tcp).await else {
                    return;
                };
                let (reader, mut writer) = tokio::io::split(tls);
                let mut reader = TokioBufReader::new(reader);
                if writer.write_all(b"* OK IMAP4rev1 ready\r\n").await.is_err() {
                    return;
                }
                let mut line = String::new();
                loop {
                    line.clear();
                    let Ok(n) = reader.read_line(&mut line).await else {
                        break;
                    };
                    if n == 0 {
                        break;
                    }
                    let trimmed = line.trim();
                    let Some((tag, rest)) = trimmed.split_once(' ') else {
                        break;
                    };
                    let upper = rest.to_ascii_uppercase();
                    if !upper.starts_with("LOGIN ") {
                        log.imap_commands.lock().unwrap().push(rest.to_owned());
                    }
                    let reply: Vec<u8> = if upper.starts_with("LOGIN ") {
                        format!("{tag} OK LOGIN completed\r\n").into_bytes()
                    } else if upper.starts_with("LIST ") {
                        format!(
                            "* LIST () \"/\" \"INBOX\"\r\n* LIST (\\Trash) \"/\" \"Trash\"\r\n{tag} OK LIST completed\r\n"
                        )
                        .into_bytes()
                    } else if upper.starts_with("EXAMINE ") || upper.starts_with("SELECT ") {
                        format!(
                            "* 1 EXISTS\r\n* OK [UIDVALIDITY 777] valid\r\n{tag} OK selected\r\n"
                        )
                        .into_bytes()
                    } else if upper.contains("FETCH ") && upper.contains("BODY.PEEK[]") {
                        let mut out = format!(
                            "* 1 FETCH (UID 42 FLAGS () RFC822.SIZE {} BODYSTRUCTURE (\"TEXT\" \"PLAIN\") BODY[] {{{}}}\r\n",
                            full_bytes.len(),
                            full_bytes.len()
                        )
                        .into_bytes();
                        out.extend_from_slice(full_bytes);
                        out.extend_from_slice(
                            format!(")\r\n{tag} OK FETCH completed\r\n").as_bytes(),
                        );
                        out
                    } else if upper.contains("FETCH ") {
                        let mut out = format!(
                            "* 1 FETCH (UID 42 FLAGS () RFC822.SIZE {} BODYSTRUCTURE (\"TEXT\" \"PLAIN\") BODY[HEADER.FIELDS (FROM TO SUBJECT DATE CONTENT-TYPE)] {{{}}}\r\n",
                            full_bytes.len(),
                            header_bytes.len()
                        )
                        .into_bytes();
                        out.extend_from_slice(header_bytes);
                        out.extend_from_slice(
                            format!(")\r\n{tag} OK FETCH completed\r\n").as_bytes(),
                        );
                        out
                    } else if upper.starts_with("UID STORE ") || upper.starts_with("UID MOVE ") {
                        format!("{tag} OK done\r\n").into_bytes()
                    } else if upper == "LOGOUT" {
                        let _ = writer
                            .write_all(format!("* BYE\r\n{tag} OK LOGOUT\r\n").as_bytes())
                            .await;
                        break;
                    } else {
                        format!("{tag} BAD unsupported\r\n").into_bytes()
                    };
                    if writer.write_all(&reply).await.is_err() {
                        break;
                    }
                }
            });
        }
    });
    port
}

async fn start_tls_smtp_server(
    acceptor: tokio_rustls::TlsAcceptor,
    log: std::sync::Arc<MailServerLog>,
) -> u16 {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader as TokioBufReader};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((tcp, _)) = listener.accept().await else {
                break;
            };
            let acceptor = acceptor.clone();
            let log = log.clone();
            tokio::spawn(async move {
                let Ok(tls) = acceptor.accept(tcp).await else {
                    return;
                };
                let (reader, mut writer) = tokio::io::split(tls);
                let mut reader = TokioBufReader::new(reader);
                if writer
                    .write_all(b"220 mail.jait.test ESMTP ready\r\n")
                    .await
                    .is_err()
                {
                    return;
                }
                let mut line = String::new();
                let mut expect_auth = false;
                let mut in_data = false;
                let mut data_buf = String::new();
                loop {
                    line.clear();
                    let Ok(n) = reader.read_line(&mut line).await else {
                        break;
                    };
                    if n == 0 {
                        break;
                    }
                    if in_data {
                        if line == ".\r\n" || line == ".\n" {
                            log.smtp_data.lock().unwrap().push(data_buf.clone());
                            data_buf.clear();
                            in_data = false;
                            if writer.write_all(b"250 2.0.0 Ok: queued\r\n").await.is_err() {
                                break;
                            }
                        } else {
                            data_buf.push_str(&line);
                        }
                        continue;
                    }
                    let trimmed = line.trim();
                    let upper = trimmed.to_ascii_uppercase();
                    if expect_auth {
                        expect_auth = false;
                        if writer
                            .write_all(b"235 2.7.0 Authentication successful\r\n")
                            .await
                            .is_err()
                        {
                            break;
                        }
                    } else if upper.starts_with("EHLO ") {
                        if writer
                            .write_all(b"250-mail.jait.test\r\n250 AUTH PLAIN\r\n")
                            .await
                            .is_err()
                        {
                            break;
                        }
                    } else if upper == "AUTH PLAIN" {
                        expect_auth = true;
                        if writer.write_all(b"334 \r\n").await.is_err() {
                            break;
                        }
                    } else if upper.starts_with("MAIL FROM:") || upper.starts_with("RCPT TO:") {
                        if writer.write_all(b"250 Ok\r\n").await.is_err() {
                            break;
                        }
                    } else if upper == "DATA" {
                        in_data = true;
                        if writer
                            .write_all(b"354 End data with <CR><LF>.<CR><LF>\r\n")
                            .await
                            .is_err()
                        {
                            break;
                        }
                    } else if upper == "QUIT" {
                        let _ = writer.write_all(b"221 Bye\r\n").await;
                        break;
                    } else if writer.write_all(b"500 Unknown command\r\n").await.is_err() {
                        break;
                    }
                }
            });
        }
    });
    port
}

#[tokio::test(flavor = "multi_thread")]
async fn email_imap_smtp_mailbox_routes_work_through_the_binary() {
    let acceptor = mail_tls_acceptor();
    let log = std::sync::Arc::new(MailServerLog::default());
    let imap_port = start_tls_imap_server(acceptor.clone(), log.clone()).await;
    let smtp_port = start_tls_smtp_server(acceptor, log.clone()).await;

    let gw = Gateway::spawn_with_env(&[
        ("JAIT_EMAIL_LOOPBACK_HOST", "mail.jait.test"),
        ("JAIT_EMAIL_LOOPBACK_CA_DER_B64", MAIL_TEST_CERT_DER_B64),
    ]);
    let http = client();
    let (owner_token, _owner_id) =
        sign_in(&http, &gw.base, "imap-owner", "StrongPass123!", None).await;
    let (other_token, _other_id) = sign_in_invited(
        &http,
        &gw.base,
        &owner_token,
        "imap-other",
        "StrongPass123!",
    )
    .await;

    // SSRF guard still blocks raw loopback IP even when the `.test` loopback fixture is active.
    let res = http
        .post(format!("{}/api/email/accounts", gw.base))
        .bearer_auth(&owner_token)
        .json(&json!({
            "email": "owner@example.com",
            "imap": { "host": "127.0.0.1", "port": imap_port, "secure": true, "user": "owner@example.com", "password": "secret" },
            "smtp": { "host": "127.0.0.1", "port": smtp_port, "secure": true, "user": "owner@example.com", "password": "secret" }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 400);

    // 1. POST /api/email/accounts — connects real TLS IMAP + SMTP mailbox and verifies credentials.
    let res = http
        .post(format!("{}/api/email/accounts", gw.base))
        .bearer_auth(&owner_token)
        .json(&json!({
            "email": "owner@example.com",
            "displayName": "Owner IMAP",
            "imap": { "host": "mail.jait.test", "port": imap_port, "secure": true, "user": "owner@example.com", "password": "app-password" },
            "smtp": { "host": "mail.jait.test", "port": smtp_port, "secure": true, "user": "owner@example.com", "password": "app-password" }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 200);
    let created: Value = res.json().await.unwrap();
    let account_id = created["account"]["id"].as_str().unwrap().to_owned();
    assert_eq!(created["account"]["provider"], json!("imap"));
    assert_eq!(created["account"]["displayName"], json!("Owner IMAP"));

    // 2. GET /api/email/folders — real IMAP LIST response; other user denied.
    let res = http
        .get(format!(
            "{}/api/email/folders?accountId={account_id}",
            gw.base
        ))
        .bearer_auth(&other_token)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 400);
    assert_eq!(res.headers()["cache-control"], "private, no-store");
    assert!(res.json::<Value>().await.unwrap().get("folders").is_none());

    for (token, account, status) in [
        (Some(&owner_token), account_id.as_str(), 200),
        (Some(&other_token), account_id.as_str(), 400),
        (Some(&owner_token), "missing", 400),
        (None, account_id.as_str(), 401),
    ] {
        let url = format!("{}/api/email/folders?accountId={account}", gw.base);
        let mut head = http.head(&url);
        if let Some(token) = token {
            head = head.bearer_auth(token);
        }
        let res = head.send().await.unwrap();
        assert_eq!(res.status().as_u16(), status);
        assert_eq!(res.headers()["cache-control"], "private, no-store");
        assert!(res.bytes().await.unwrap().is_empty());

        if token.is_none() || account == "missing" {
            let mut get = http.get(&url);
            if let Some(token) = token {
                get = get.bearer_auth(token);
            }
            let res = get.send().await.unwrap();
            assert_eq!(res.status().as_u16(), status);
            assert_eq!(res.headers()["cache-control"], "private, no-store");
            assert!(res.json::<Value>().await.unwrap().get("folders").is_none());
        }
    }

    let res = http
        .get(format!(
            "{}/api/email/folders?accountId={account_id}",
            gw.base
        ))
        .bearer_auth(&owner_token)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 200);
    assert_eq!(res.headers()["cache-control"], "private, no-store");
    let folders: Value = res.json().await.unwrap();
    let folder_ids: Vec<&str> = folders["folders"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|f| f["id"].as_str())
        .collect();
    assert!(folder_ids.contains(&"INBOX"), "folders: {folders}");
    assert!(folder_ids.contains(&"Trash"), "folders: {folders}");

    let denied = http
        .get(format!(
            "{}/api/email/messages?accountId={account_id}",
            gw.base
        ))
        .bearer_auth(&other_token)
        .send()
        .await
        .unwrap();
    assert_eq!(denied.status().as_u16(), 400);
    assert_eq!(denied.headers()["cache-control"], "private, no-store");
    let refusal: Value = denied.json().await.unwrap();
    assert!(refusal.get("messages").is_none());

    // 3. GET /api/email/messages — real IMAP EXAMINE + FETCH headers.
    let res = http
        .get(format!(
            "{}/api/email/messages?accountId={account_id}&folder=INBOX&limit=10",
            gw.base
        ))
        .bearer_auth(&owner_token)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 200);
    assert_eq!(res.headers()["cache-control"], "private, no-store");
    let listed: Value = res.json().await.unwrap();
    let messages = listed["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0]["subject"], json!("Native IMAP Check"));
    let message_id = messages[0]["id"].as_str().unwrap().to_owned();

    // 4. GET /api/email/messages/:id — real IMAP FETCH BODY.PEEK[] + MIME parse.
    for (token, account, status) in [
        (Some(&owner_token), account_id.as_str(), 200),
        (Some(&other_token), account_id.as_str(), 400),
        (Some(&owner_token), "missing", 400),
        (None, account_id.as_str(), 401),
    ] {
        let url = format!(
            "{}/api/email/messages/{message_id}?accountId={account}",
            gw.base
        );
        let mut head = http.head(&url);
        if let Some(token) = token {
            head = head.bearer_auth(token);
        }
        let res = head.send().await.unwrap();
        assert_eq!(res.status().as_u16(), status);
        assert_eq!(res.headers()["cache-control"], "private, no-store");
        assert!(res.bytes().await.unwrap().is_empty());

        if status != 200 {
            let mut get = http.get(&url);
            if let Some(token) = token {
                get = get.bearer_auth(token);
            }
            let res = get.send().await.unwrap();
            assert_eq!(res.status().as_u16(), status);
            assert_eq!(res.headers()["cache-control"], "private, no-store");
            let refusal: Value = res.json().await.unwrap();
            assert!(refusal.get("message").is_none());
            let body = refusal.to_string();
            assert!(!body.contains("Native IMAP Check"));
            assert!(!body.contains("Hello from real TLS IMAP!"));
        }
    }

    let res = http
        .get(format!(
            "{}/api/email/messages/{message_id}?accountId={account_id}",
            gw.base
        ))
        .bearer_auth(&owner_token)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 200);
    assert_eq!(res.headers()["cache-control"], "private, no-store");
    let full: Value = res.json().await.unwrap();
    assert_eq!(full["message"]["subject"], json!("Native IMAP Check"));
    assert!(
        full["message"]["bodyText"]
            .as_str()
            .unwrap()
            .contains("Hello from real TLS IMAP!"),
        "body: {full}"
    );

    // 5. POST /api/email/messages/:id/tag — real IMAP UID STORE flags.
    let res = http
        .post(format!("{}/api/email/messages/{message_id}/tag", gw.base))
        .bearer_auth(&owner_token)
        .json(&json!({
            "accountId": account_id,
            "add": ["STARRED"],
            "remove": ["UNREAD"]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 200);
    assert_eq!(res.json::<Value>().await.unwrap()["ok"], json!(true));
    {
        let cmds = log.imap_commands.lock().unwrap();
        assert!(
            cmds.iter()
                .any(|c| c.contains("UID STORE 42 +FLAGS.SILENT (\\Flagged)")),
            "expected flag add in {cmds:?}"
        );
        assert!(
            cmds.iter()
                .any(|c| c.contains("UID STORE 42 +FLAGS.SILENT (\\Seen)")),
            "expected read mark in {cmds:?}"
        );
    }

    // 6. POST /api/email/send — real TLS SMTP AUTH PLAIN + DATA delivery.
    let res = http
        .post(format!("{}/api/email/send", gw.base))
        .bearer_auth(&owner_token)
        .json(&json!({
            "accountId": account_id,
            "to": "recipient@example.com",
            "subject": "SMTP Binary Test",
            "body": "Sent via native Rust TLS SMTP"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 200);
    let sent: Value = res.json().await.unwrap();
    assert_eq!(sent["ok"], json!(true));
    assert!(sent["id"].as_str().is_some_and(|id| !id.is_empty()));
    {
        use base64::Engine as _;
        let payloads = log.smtp_data.lock().unwrap();
        assert_eq!(payloads.len(), 1);
        let expected_subject = format!(
            "Subject: =?UTF-8?B?{}?=",
            base64::engine::general_purpose::STANDARD.encode("SMTP Binary Test")
        );
        let expected_body =
            base64::engine::general_purpose::STANDARD.encode("Sent via native Rust TLS SMTP");
        assert!(
            payloads[0].contains(&expected_subject),
            "expected encoded subject in {}",
            payloads[0]
        );
        assert!(
            payloads[0].contains(&expected_body),
            "expected encoded body in {}",
            payloads[0]
        );
    }

    // 7. POST /api/email/messages/:id/delete — real IMAP UID MOVE to Trash.
    let res = http
        .post(format!(
            "{}/api/email/messages/{message_id}/delete",
            gw.base
        ))
        .bearer_auth(&owner_token)
        .json(&json!({ "accountId": account_id }))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 200);
    assert_eq!(res.json::<Value>().await.unwrap()["ok"], json!(true));
    {
        let cmds = log.imap_commands.lock().unwrap();
        assert!(
            cmds.iter().any(|c| c.contains("UID MOVE 42 \"Trash\"")),
            "expected UID MOVE in {cmds:?}"
        );
    }
}
