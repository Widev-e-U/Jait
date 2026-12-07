//! Black-box HTTP tests for the native Microsoft Teams channel and its
//! `POST /api/messages` webhook listener (`teamsWebhookListener`) through the
//! composed `jait-gateway` binary.

use axum::{Json, Router, routing::get};
use base64::Engine as _;
use jsonwebtoken::{Algorithm, EncodingKey, Header, encode};
use rsa::{RsaPrivateKey, pkcs1::EncodeRsaPrivateKey, rand_core::OsRng, traits::PublicKeyParts};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader},
    net::TcpListener as StdTcpListener,
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::Duration,
};
use tokio::net::TcpListener;

struct Gateway {
    child: Child,
    directory: PathBuf,
    cleanup_dir: bool,
    base: String,
}

impl Gateway {
    fn spawn_in(directory: PathBuf, cleanup_dir: bool, jwks_url: &str, webhook_port: u16) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_jait-gateway"))
            .env_clear()
            .env("HOME", &directory)
            .env("JAIT_RUST_APPLICATION", "1")
            .env("JAIT_RUST_PORT", "0")
            .env("JAIT_RUST_DB", directory.join("gateway.sqlite"))
            .env("JAIT_RUST_PROJECT_ROOT", &directory)
            .env("JAIT_MSTEAMS_JWKS_URL", jwks_url)
            .env("MSTEAMS_WEBHOOK_HOST", "127.0.0.1")
            .env("MSTEAMS_WEBHOOK_PORT", webhook_port.to_string())
            .env("JWT_SECRET", "binary-msteams-secret")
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

fn free_loopback_port() -> u16 {
    let listener = StdTcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap()
}

async fn sign_in(client: &reqwest::Client, base: &str, username: &str, password: &str) -> String {
    let response = client
        .post(format!("{base}/api/auth/register"))
        .json(&json!({ "username": username, "password": password }))
        .send()
        .await
        .unwrap();
    assert!(response.status().is_success());
    let body: Value = response.json().await.unwrap();
    body["access_token"].as_str().unwrap().to_owned()
}

struct RsaFixture {
    encoding_key: EncodingKey,
    jwks_url: String,
    kid: String,
}

impl RsaFixture {
    async fn spawn() -> Self {
        let mut rng = OsRng;
        let private_key = RsaPrivateKey::new(&mut rng, 2048).unwrap();
        let der = private_key.to_pkcs1_der().unwrap();
        let encoding_key = EncodingKey::from_rsa_der(der.as_bytes());
        let n =
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(private_key.n().to_bytes_be());
        let e =
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(private_key.e().to_bytes_be());
        let kid = "teams-test-key-1".to_owned();
        let jwks = json!({
            "keys": [{
                "kty": "RSA",
                "kid": kid,
                "use": "sig",
                "alg": "RS256",
                "n": n,
                "e": e,
            }]
        });
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = Router::new().route("/jwks", get(move || async move { Json(jwks.clone()) }));
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        Self {
            encoding_key,
            jwks_url: format!("http://{addr}/jwks"),
            kid,
        }
    }

    fn sign_jwt(&self, issuer: &str, audience: &str, exp_offset_secs: i64) -> String {
        let now = chrono::Utc::now().timestamp();
        let mut header = Header::new(Algorithm::RS256);
        header.kid = Some(self.kid.clone());
        let claims = json!({
            "iss": issuer,
            "aud": audience,
            "nbf": now - 30,
            "exp": now + exp_offset_secs,
        });
        encode(&header, &claims, &self.encoding_key).unwrap()
    }
}

fn teams_activity(service_url: &str) -> Value {
    json!({
        "id": "act-1",
        "type": "message",
        "text": "<at>Jait</at> Hello from Teams!",
        "serviceUrl": service_url,
        "from": { "id": "user-1", "name": "Alice", "aadObjectId": "aad-alice" },
        "recipient": { "id": "bot-app-id", "name": "Jait" },
        "conversation": { "id": "19:conv-1;messageid=1", "conversationType": "personal" },
        "channelData": { "tenant": { "id": "tenant-test-1" } }
    })
}

#[tokio::test]
async fn msteams_webhook_listener_authenticates_and_serves_messages_through_the_binary() {
    let fixture = RsaFixture::spawn().await;
    let webhook_port = free_loopback_port();
    let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../.jait/artifacts/disposable")
        .join(format!("binary-msteams-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&directory).unwrap();
    let directory = directory.canonicalize().unwrap();

    let gw = Gateway::spawn_in(directory, true, &fixture.jwks_url, webhook_port);
    let http = client();
    let token = sign_in(&http, &gw.base, "teams-owner", "StrongPass123!").await;

    // 1. GET /api/channels lists msteams as stopped before configuration.
    let list: Value = http
        .get(format!("{}/api/channels", gw.base))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let teams = list
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["id"] == "msteams")
        .expect("msteams channel should be registered");
    assert_eq!(teams["label"], json!("Microsoft Teams"));
    assert_eq!(teams["status"], json!("stopped"));
    assert_eq!(teams["enabled"], json!(false));

    // 2. GET /api/channels/msteams/setup reports no setup step (matching Node MSTeamsConnector).
    let setup_res = http
        .get(format!("{}/api/channels/msteams/setup", gw.base))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(setup_res.status().as_u16(), 404);

    // 3. Starting without credentials reports error status rather than binding a listener.
    let missing_creds: Value = http
        .post(format!("{}/api/channels/msteams/start", gw.base))
        .bearer_auth(&token)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(missing_creds["ok"], json!(true));
    assert_eq!(missing_creds["status"], json!("error"));
    assert!(
        missing_creds["error"]
            .as_str()
            .unwrap()
            .contains("MSTEAMS_APP_ID")
    );

    // 4. PATCH /api/channels/msteams/config persists credentials and redacts appPassword.
    let cfg_res = http
        .patch(format!("{}/api/channels/msteams/config", gw.base))
        .bearer_auth(&token)
        .json(&json!({
            "appId": "bot-app-id",
            "appPassword": "super-secret-teams-password",
            "tenantId": "tenant-test-1"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(cfg_res.status().as_u16(), 200);
    let cfg: Value = cfg_res.json().await.unwrap();
    assert_eq!(cfg["appId"], json!("bot-app-id"));
    assert_eq!(cfg["tenantId"], json!("tenant-test-1"));
    assert_eq!(cfg["appPasswordSet"], json!(true));
    assert!(cfg.get("appPassword").is_none());

    // 5. POST /api/channels/msteams/start binds the real Teams webhook listener on POST /api/messages.
    let start_res = http
        .post(format!("{}/api/channels/msteams/start", gw.base))
        .bearer_auth(&token)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(start_res.status().as_u16(), 200);
    let started: Value = start_res.json().await.unwrap();
    assert_eq!(started["ok"], json!(true), "{started}");
    assert_eq!(started["status"], json!("connected"), "{started}");

    let webhook_url = format!("http://127.0.0.1:{webhook_port}/api/messages");

    // Non-POST returns 404.
    assert_eq!(
        http.get(&webhook_url)
            .send()
            .await
            .unwrap()
            .status()
            .as_u16(),
        404
    );
    // Missing Authorization header returns 401.
    assert_eq!(
        http.post(&webhook_url)
            .json(&teams_activity("https://smba.trafficmanager.net/amer/"))
            .send()
            .await
            .unwrap()
            .status()
            .as_u16(),
        401
    );
    // Wrong issuer JWT returns 401.
    let bad_issuer_jwt = fixture.sign_jwt("https://evil.example", "bot-app-id", 300);
    assert_eq!(
        http.post(&webhook_url)
            .bearer_auth(&bad_issuer_jwt)
            .json(&teams_activity("https://smba.trafficmanager.net/amer/"))
            .send()
            .await
            .unwrap()
            .status()
            .as_u16(),
        401
    );
    // Wrong audience JWT returns 401.
    let bad_aud_jwt = fixture.sign_jwt("https://api.botframework.com", "wrong-app", 300);
    assert_eq!(
        http.post(&webhook_url)
            .bearer_auth(&bad_aud_jwt)
            .json(&teams_activity("https://smba.trafficmanager.net/amer/"))
            .send()
            .await
            .unwrap()
            .status()
            .as_u16(),
        401
    );
    // Valid RS256 Bot Framework JWT + allowed serviceUrl returns 202 Accepted.
    let valid_jwt = fixture.sign_jwt("https://api.botframework.com", "bot-app-id", 300);
    let accepted = http
        .post(&webhook_url)
        .bearer_auth(&valid_jwt)
        .json(&teams_activity("https://smba.trafficmanager.net/amer/"))
        .send()
        .await
        .unwrap();
    assert_eq!(accepted.status().as_u16(), 202);

    // Valid JWT + disallowed serviceUrl host is rejected (400) — SSRF/allowlist preserved.
    let blocked_service = http
        .post(&webhook_url)
        .bearer_auth(&valid_jwt)
        .json(&teams_activity("https://evil.example/"))
        .send()
        .await
        .unwrap();
    assert_eq!(blocked_service.status().as_u16(), 400);

    // 6. POST /api/channels/msteams/stop closes the webhook listener and persists enabled: false.
    let stop_res = http
        .post(format!("{}/api/channels/msteams/stop", gw.base))
        .bearer_auth(&token)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(stop_res.status().as_u16(), 200);
    let status: Value = http
        .get(format!("{}/api/channels/msteams/status", gw.base))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(status["status"], json!("stopped"));
    assert_eq!(status["config"]["enabled"], json!(false));
    assert_eq!(status["config"]["appPasswordSet"], json!(true));
    assert!(status["config"].get("appPassword").is_none());

    // The webhook listener must no longer accept connections after stop.
    assert!(
        http.post(&webhook_url)
            .bearer_auth(&valid_jwt)
            .json(&teams_activity("https://smba.trafficmanager.net/amer/"))
            .send()
            .await
            .is_err(),
        "Teams webhook listener should stop accepting connections after /stop"
    );
}
