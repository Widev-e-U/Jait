//! GitHub App routes and observe-only intake through the production binary.
use axum::{
    Router,
    extract::Path,
    routing::{get, post},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use jsonwebtoken::{Algorithm, EncodingKey, crypto};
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
    fn start(github_api_url: &str) -> Self {
        let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/disposable/binary-github-apps-tests")
            .join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&directory).unwrap();
        let directory = directory.canonicalize().unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_jait-gateway"))
            .env_clear()
            .env("HOME", &directory)
            .env("JAIT_RUST_APPLICATION", "1")
            .env("JAIT_RUST_PORT", "0")
            .env("JAIT_RUST_PROJECT_ROOT", &directory)
            .env("JAIT_RUST_DB", directory.join("gateway.sqlite"))
            .env("JWT_SECRET", "isolated-github-apps-secret")
            .env("GITHUB_API_URL", github_api_url)
            .env("JAIT_PUBLIC_URL", "https://fixture.invalid")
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

async fn start_mock_github(
    pem: String,
    conversions: Arc<AtomicUsize>,
) -> (String, tokio::task::JoinHandle<()>) {
    let app = Router::new()
        .route(
            "/app-manifests/{code}/conversions",
            post({
                let pem = pem.clone();
                move |Path(_code): Path<String>| {
                    conversions.fetch_add(1, Ordering::SeqCst);
                    let pem = pem.clone();
                    async move {
                        axum::Json(json!({
                            "id": 12345,
                            "slug": "jait-test-bot",
                            "name": "Jait Test Bot",
                            "pem": pem,
                            "webhook_secret": "whsec-binary-test-1",
                            "html_url": "https://github.com/apps/jait-test-bot"
                        }))
                    }
                }
            }),
        )
        .route(
            "/app",
            get(|| async {
                axum::Json(json!({
                    "id": 12345,
                    "slug": "jait-test-bot",
                    "name": "Jait Test Bot",
                    "html_url": "https://github.com/apps/jait-test-bot"
                }))
            }),
        )
        .route(
            "/app/installations/{id}",
            get(|Path(id): Path<String>| async move {
                axum::Json(json!({
                    "id": id.parse::<u64>().unwrap_or(67890),
                    "account": {"login": "octocat"},
                    "repository_selection": "selected",
                    "permissions": {"contents": "read"}
                }))
            }),
        )
        .route(
            "/app/installations/{id}/access_tokens",
            post(|Path(_id): Path<String>| async {
                axum::Json(json!({
                    "token": "ghs_binary_test_token",
                    "expires_at": "2099-01-01T00:00:00Z",
                    "permissions": {"contents": "read"},
                    "repository_selection": "selected"
                }))
            }),
        )
        .route(
            "/installation/repositories",
            get(|| async {
                axum::Json(json!({
                    "total_count": 1,
                    "repositories": [{"full_name": "octocat/hello-world"}]
                }))
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://{addr}"), handle)
}

fn sign_webhook(secret: &str, body: &[u8]) -> String {
    let sig = crypto::sign(
        body,
        &EncodingKey::from_secret(secret.as_bytes()).expect("valid fixture webhook secret"),
        Algorithm::HS256,
    )
    .unwrap();
    let raw = URL_SAFE_NO_PAD.decode(sig).unwrap();
    let hex: String = raw.iter().map(|b| format!("{b:02x}")).collect();
    format!("sha256={hex}")
}

#[tokio::test]
async fn agent_github_app_routes_and_intake_work_through_the_binary() {
    // Use the same built-in crypto library as the Teams test in the offline image.
    let key_output = Command::new("node")
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .args(["-e", r#"const {privateKey} = require('node:crypto').generateKeyPairSync('rsa', {modulusLength: 2048});
process.stdout.write(privateKey.export({type: 'pkcs8', format: 'pem'}));"#])
        .output()
        .expect("start the test key generator");
    assert!(key_output.status.success(), "test key generation failed");
    let pem = String::from_utf8(key_output.stdout).unwrap();

    let conversions = Arc::new(AtomicUsize::new(0));
    let (github_api_url, _mock_github) = start_mock_github(pem.clone(), conversions.clone()).await;
    let gateway = Gateway::start(&github_api_url);
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}{path}", gateway.base);

    // Register owner and a second user.
    let register = |name: &'static str, invitation: Option<Value>| {
        let client = client.clone();
        let target = url("/api/auth/register");
        async move {
            let mut body = json!({"username": name, "password": "owner-pass-123"});
            if let Some(invitation) = invitation {
                body["invitation"] = invitation;
            }
            let response = client.post(target).json(&body).send().await.unwrap();
            assert_eq!(response.status(), 200);
            response.json::<Value>().await.unwrap()["access_token"]
                .as_str()
                .unwrap()
                .to_owned()
        }
    };
    let owner = register("owner", None).await;
    let invite = client
        .post(url("/api/auth/invitations"))
        .bearer_auth(&owner)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let other = register("other", Some(invite["invitation"].clone())).await;

    // Create an assistant profile owned by `owner`.
    let created = client
        .post(url("/api/assistants/profiles"))
        .bearer_auth(&owner)
        .json(&json!({"name": "Release Bot", "role": "release"}))
        .send()
        .await
        .unwrap();
    assert!(created.status().is_success(), "status={}", created.status());
    let created_json: Value = created.json().await.unwrap();
    let agent_id = created_json["profile"]["id"]
        .as_str()
        .or_else(|| created_json["id"].as_str())
        .unwrap_or_else(|| panic!("missing agent id in {created_json}"))
        .to_owned();

    // Unauthenticated & cross-user ownership checks.
    assert_eq!(
        client
            .get(url("/api/github-apps"))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert_eq!(
        client
            .get(url(&format!("/api/agents/{agent_id}/github-app")))
            .bearer_auth(&other)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );

    // 1. GET /api/github-apps (empty initially).
    let list = client
        .get(url("/api/github-apps"))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap();
    assert_eq!(list.status(), 200);
    assert_eq!(list.headers()["cache-control"], "no-store");
    let list_json: Value = list.json().await.unwrap();
    assert_eq!(list_json["configured"], 0);
    assert_eq!(list_json["connections"], json!([]));

    // 2. GET /api/agents/:agent/github-app (not configured yet).
    let get_empty = client
        .get(url(&format!("/api/agents/{agent_id}/github-app")))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap();
    assert_eq!(get_empty.status(), 200);
    assert_eq!(get_empty.headers()["cache-control"], "no-store");
    assert_eq!(
        get_empty.json::<Value>().await.unwrap(),
        json!({"connection":null,"webhookSecretAvailable":false})
    );

    // 3. POST /api/agents/:agent/github-app/setup -> manifest + state.
    let setup_url = url(&format!("/api/agents/{agent_id}/github-app/setup"));
    for (token, name, status) in [
        (None, "Jait Test Bot", 401),
        (Some(&other), "Jait Test Bot", 404),
        (Some(&owner), "  ", 400),
    ] {
        let mut request = client.post(&setup_url);
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        let denied = request.json(&json!({"appName":name})).send().await.unwrap();
        assert_eq!(denied.status(), status);
        let body: Value = denied.json().await.unwrap();
        assert!(body.get("state").is_none());
        assert!(body.get("manifest").is_none());
    }
    let setup = client
        .post(&setup_url)
        .bearer_auth(&owner)
        .json(&json!({"appName": "Jait Test Bot"}))
        .send()
        .await
        .unwrap();
    assert_eq!(setup.status(), 200);
    assert_eq!(setup.headers()["cache-control"], "no-store");
    let setup_json: Value = setup.json().await.unwrap();
    let state_param = setup_json["state"].as_str().unwrap().to_owned();

    // 4. GET /api/github/apps/callback -> exchanges manifest code with mock GitHub.
    for (query, expected) in [
        (
            "state=bad&code=x".to_owned(),
            "error&reason=invalid_state".to_owned(),
        ),
        (
            format!("state={state_param}"),
            format!("error&agentId={agent_id}&reason=missing_code"),
        ),
    ] {
        let rejected = client
            .get(url(&format!("/api/github/apps/callback?{query}")))
            .send()
            .await
            .unwrap();
        assert_eq!(rejected.status(), 302);
        assert_eq!(
            rejected.headers()["location"],
            format!("https://fixture.invalid/agents?github={expected}")
        );
        assert_eq!(rejected.headers()["cache-control"], "no-store");
        assert_eq!(conversions.load(Ordering::SeqCst), 0);
    }
    let callback = client
        .get(url(&format!(
            "/api/github/apps/callback?code=manifest-code-1&state={state_param}"
        )))
        .send()
        .await
        .unwrap();
    assert_eq!(callback.status(), 302);
    assert_eq!(
        callback.headers()["location"],
        format!("https://fixture.invalid/agents?github=installed&agentId={agent_id}")
    );
    assert_eq!(callback.headers()["cache-control"], "no-store");
    assert_eq!(conversions.load(Ordering::SeqCst), 1);

    // 5. POST /api/agents/:agent/github-app/installation-url
    let install_url = client
        .post(url(&format!(
            "/api/agents/{agent_id}/github-app/installation-url"
        )))
        .bearer_auth(&owner)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(install_url.status(), 200);
    assert!(
        install_url.json::<Value>().await.unwrap()["installUrl"]
            .as_str()
            .unwrap()
            .contains("jait-test-bot")
    );

    // 6. POST /api/agents/:agent/github-app/installation
    let attach = client
        .post(url(&format!(
            "/api/agents/{agent_id}/github-app/installation"
        )))
        .bearer_auth(&owner)
        .json(&json!({"installationId": "67890"}))
        .send()
        .await
        .unwrap();
    assert_eq!(attach.status(), 200);

    // 7. POST /api/agents/:agent/github-app/verify
    let verify = client
        .post(url(&format!("/api/agents/{agent_id}/github-app/verify")))
        .bearer_auth(&owner)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(verify.status(), 200);
    let verify_json: Value = verify.json().await.unwrap();
    assert_eq!(
        verify_json["connection"]["status"], "connected",
        "verify_json={verify_json}"
    );

    // 8. POST /api/agents/:agent/github-app/test
    let test_res = client
        .post(url(&format!("/api/agents/{agent_id}/github-app/test")))
        .bearer_auth(&owner)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(test_res.status(), 200);
    let test_json: Value = test_res.json().await.unwrap();
    assert_eq!(test_json["ok"], true, "test_json={test_json}");

    let connected = client
        .get(url("/api/github-apps"))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap();
    assert_eq!(connected.status(), 200);
    assert_eq!(connected.headers()["cache-control"], "no-store");
    let connected: Value = connected.json().await.unwrap();
    assert_eq!(connected["configured"], 1);
    assert_eq!(connected["connections"].as_array().unwrap().len(), 1);
    assert_eq!(connected["connections"][0]["agentId"], agent_id);

    let empty_intake = client
        .get(url(&format!("/api/agents/{agent_id}/github-app/intake")))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap();
    assert_eq!(empty_intake.status(), 200);
    assert_eq!(empty_intake.headers()["cache-control"], "no-store");
    assert_eq!(
        empty_intake.json::<Value>().await.unwrap(),
        json!({"mode":"observe","rules":[],"decisions":[]})
    );

    // 9 & 10. PUT + GET /api/agents/:agent/github-app/intake
    let rules = json!([{
        "repository": "octocat/hello-world",
        "sender": "octocat",
        "event": "issues",
        "action": "opened"
    }]);
    let put_intake = client
        .put(url(&format!("/api/agents/{agent_id}/github-app/intake")))
        .bearer_auth(&owner)
        .json(&json!({"rules": rules}))
        .send()
        .await
        .unwrap();
    assert_eq!(put_intake.status(), 200);

    // 11. POST /api/github/apps/webhook (invalid signature rejected; valid signature recorded).
    let webhook_payload = serde_json::to_vec(&json!({
        "action": "opened",
        "installation": {"id": 67890},
        "repository": {"full_name": "octocat/hello-world"},
        "sender": {"login": "octocat"},
        "issue": {"body": "private issue body from the fixture"}
    }))
    .unwrap();
    let bad_sig = client
        .post(url("/api/github/apps/webhook"))
        .header("content-type", "application/json")
        .header("x-github-event", "issues")
        .header("x-github-delivery", "delivery-binary-invalid")
        .header("x-hub-signature-256", "sha256=deadbeef")
        .body(webhook_payload.clone())
        .send()
        .await
        .unwrap();
    assert_eq!(bad_sig.status(), 401);

    let good_sig = sign_webhook("whsec-binary-test-1", &webhook_payload);
    for _ in 0..2 {
        let ok_webhook = client
            .post(url("/api/github/apps/webhook"))
            .header("content-type", "application/json")
            .header("x-github-event", "issues")
            .header("x-github-delivery", "delivery-binary-1")
            .header("x-hub-signature-256", good_sig.as_str())
            .body(webhook_payload.clone())
            .send()
            .await
            .unwrap();
        assert_eq!(ok_webhook.status(), 200);
    }

    let get_intake = client
        .get(url(&format!("/api/agents/{agent_id}/github-app/intake")))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap();
    assert_eq!(get_intake.status(), 200);
    assert_eq!(get_intake.headers()["cache-control"], "no-store");
    let intake_json: Value = get_intake.json().await.unwrap();
    assert_eq!(intake_json["mode"], "observe");
    assert_eq!(intake_json["rules"], rules);
    let decisions = intake_json["decisions"].as_array().unwrap();
    assert_eq!(decisions.len(), 1, "{intake_json}");
    assert_eq!(decisions[0]["deliveryId"], "delivery-binary-1");
    assert_eq!(decisions[0]["result"], "would_accept");
    assert!(
        !decisions[0]
            .to_string()
            .contains("private issue body from the fixture")
    );
    let other_intake = client
        .get(url(&format!("/api/agents/{agent_id}/github-app/intake")))
        .bearer_auth(&other)
        .send()
        .await
        .unwrap();
    assert_eq!(other_intake.status(), 404);

    // 12. POST /api/agents/:agent/github-app/manual
    let manual = client
        .post(url(&format!("/api/agents/{agent_id}/github-app/manual")))
        .bearer_auth(&owner)
        .json(&json!({
            "appId": "54321",
            "privateKey": pem,
            "appSlug": "manual-bot",
            "appName": "Manual Bot"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(manual.status(), 200);
    assert_eq!(
        manual.json::<Value>().await.unwrap()["connection"]["appId"],
        "54321"
    );

    // 13. DELETE /api/agents/:agent/github-app
    let deleted = client
        .delete(url(&format!("/api/agents/{agent_id}/github-app")))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap();
    assert_eq!(deleted.status(), 200);
    let after = client
        .get(url("/api/github-apps"))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(after["configured"], 0);
}
