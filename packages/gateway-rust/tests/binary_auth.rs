//! Authentication checks against the actual gateway executable, isolated from user state.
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
    base: String,
}

impl Gateway {
    fn start() -> Self {
        Self::start_with_env(&[])
    }

    fn start_with_env(env: &[(&str, &str)]) -> Self {
        let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/binary-auth-tests")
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
            .env("JWT_SECRET", "isolated-binary-test-secret")
            .envs(env.iter().copied())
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

#[tokio::test]
async fn binary_authentication_and_invitation_enforce_ownership() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(45))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}{path}", gateway.base);
    let response = client.get(url("/api/auth/me")).send().await.unwrap();
    assert_eq!(response.status(), 401);
    let response = client
        .delete(url("/api/auth/passkeys/owner-key"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 404);
    let response = client
        .post(url("/api/auth/register"))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let cookie = response.headers()[reqwest::header::SET_COOKIE]
        .to_str()
        .unwrap();
    assert!(!cookie.split("; ").any(|attribute| attribute == "Secure"));
    let registered: Value = response.json().await.unwrap();
    let token = registered["access_token"].as_str().unwrap();
    let response = client
        .get(url("/api/auth/me"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.json::<Value>().await.unwrap()["username"], "owner");
    let response = client
        .post(url("/api/auth/register"))
        .json(&json!({"username":"other", "password":"other-pass-123"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 403);
    for body in [
        r#"{"username":"other","username":"owner","password":"owner-pass-123"}"#,
        r#"{"username":"owner","password":null,"password":"owner-pass-123"}"#,
        r#"{"username":"owner","password":"owner-pass-123","pa\u0073sword":"owner-pass-123"}"#,
    ] {
        let response = client
            .post(url("/api/auth/login"))
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(body)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 400);
        assert!(
            response
                .headers()
                .get(reqwest::header::SET_COOKIE)
                .is_none()
        );
        let reply: Value = response.json().await.unwrap();
        assert_eq!(reply["code"], "FST_ERR_CTP_INVALID_JSON_BODY");
        assert!(reply.get("access_token").is_none());
    }
    let response = client
        .post(url("/api/auth/login"))
        .json(&json!({"username":"owner", "password":"wrong-password"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 401);
    let response = client
        .post(url("/api/auth/login"))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert!(response.json::<Value>().await.unwrap()["access_token"].is_string());
    let response = client
        .post(url("/api/auth/invitations"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 401);
    let response = client
        .post(url("/api/auth/invitations"))
        .bearer_auth(token)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let invitation = response.json::<Value>().await.unwrap()["invitation"]
        .as_str()
        .unwrap()
        .to_owned();
    let response = client
        .post(url("/api/auth/register"))
        .json(&json!({"username":"other", "password":"other-pass-123", "invitation":invitation}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let other = response.json::<Value>().await.unwrap()["access_token"]
        .as_str()
        .unwrap()
        .to_owned();
    let response = client
        .get(url("/api/auth/me"))
        .bearer_auth(&other)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.json::<Value>().await.unwrap()["username"], "other");
    let response = client
        .post(url("/api/auth/register"))
        .json(&json!({"username":"third", "password":"third-pass-123", "invitation":invitation}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 403);
    let response = client
        .post(url("/api/auth/invitations"))
        .bearer_auth(&other)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 403);
    let response = client.get(url("/api/auth/settings")).send().await.unwrap();
    assert_eq!(response.status(), 401);
    let response = client
        .patch(url("/api/auth/settings"))
        .bearer_auth(token)
        .json(&json!({"theme":"dark", "default_chat_runtime_mode":"full-access"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let updated = response.json::<Value>().await.unwrap();
    assert_eq!(updated["theme"], "dark");
    assert_eq!(updated["default_chat_runtime_mode"], "full-access");
    let persisted = client
        .get(url("/api/auth/settings"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(persisted["default_chat_runtime_mode"], "full-access");
    let response = client
        .get(url("/api/auth/settings"))
        .bearer_auth(&other)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let other_settings = response.json::<Value>().await.unwrap();
    assert_ne!(other_settings["theme"], "dark");
    assert_eq!(other_settings["default_chat_runtime_mode"], "supervised");
    // Exercise the remaining auth subroutes through the same composed executable.
    let env_url = url("/api/auth/settings/env-status");
    assert_eq!(client.get(&env_url).send().await.unwrap().status(), 401);
    let env_status = client
        .get(&env_url)
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(env_status.status(), 200);
    assert!(env_status.json::<Value>().await.unwrap()["env_set"].is_object());

    let tools_url = url("/api/auth/settings/tools");
    assert_eq!(client.get(&tools_url).send().await.unwrap().status(), 401);
    assert_eq!(
        client
            .patch(&tools_url)
            .json(&json!({"disabled_tools":[]}))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    let listed = client
        .get(&tools_url)
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(listed.status(), 200);
    let listed = listed.json::<Value>().await.unwrap();
    let tools = listed["tools"].as_array().unwrap();
    let optional = tools.iter().find(|tool| tool["locked"] == false).unwrap()["name"]
        .as_str()
        .unwrap();
    assert_eq!(
        client
            .patch(&tools_url)
            .bearer_auth(token)
            .json(&json!({"disabled_tools":"bad"}))
            .send()
            .await
            .unwrap()
            .status(),
        400
    );
    let updated = client
        .patch(&tools_url)
        .bearer_auth(token)
        .json(&json!({"disabled_tools":["nonexistent-tool", optional]}))
        .send()
        .await
        .unwrap();
    assert_eq!(updated.status(), 200);
    let disabled = updated.json::<Value>().await.unwrap();
    assert_eq!(disabled["disabled_tools"], json!([optional]));
    let other_tools = client
        .get(&tools_url)
        .bearer_auth(&other)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(other_tools["disabled_count"], 0);

    let bind_url = url("/api/auth/session/bind");
    assert_eq!(
        client
            .post(&bind_url)
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert_eq!(
        client
            .post(&bind_url)
            .bearer_auth(token)
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .status(),
        400
    );
    assert_eq!(
        client
            .post(&bind_url)
            .bearer_auth(token)
            .json(&json!({"session_id":"missing"}))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    let session = client
        .post(url("/api/sessions"))
        .bearer_auth(token)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(session.status(), 201);
    let session = session.json::<Value>().await.unwrap();
    let session_id = session["id"].as_str().unwrap();
    assert_eq!(
        client
            .post(&bind_url)
            .bearer_auth(&other)
            .json(&json!({"session_id":session_id}))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(
        client
            .post(&bind_url)
            .bearer_auth(token)
            .json(&json!({"session_id":session_id}))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );

    let archive_url = url("/api/auth/settings/archive");
    assert_eq!(
        client.delete(&archive_url).send().await.unwrap().status(),
        401
    );
    let archive = client
        .delete(&archive_url)
        .bearer_auth(&other)
        .send()
        .await
        .unwrap();
    assert_eq!(archive.status(), 200);
    assert_eq!(archive.json::<Value>().await.unwrap()["removed"], 0);

    let response = client.post(url("/api/auth/refresh")).send().await.unwrap();
    assert_eq!(response.status(), 204);
    let response = client
        .post(url("/api/auth/refresh"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert!(response.json::<Value>().await.unwrap()["access_token"].is_string());
    let response = client
        .post(url("/api/auth/logout"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert!(
        response
            .headers()
            .get("set-cookie")
            .unwrap()
            .to_str()
            .unwrap()
            .contains("Max-Age=0")
    );
}

#[tokio::test]
async fn configured_https_sign_in_origin_secures_all_session_cookies() {
    let gateway = Gateway::start_with_env(&[("JAIT_AUTH_ORIGIN", "https://jait.example/")]);
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(45))
        .build()
        .unwrap();
    let credentials = json!({"username":"owner", "password":"owner-pass-123"});
    let mut access_token = String::new();
    for route in ["register", "login", "refresh"] {
        let mut request = client.post(format!("{}/api/auth/{route}", gateway.base));
        if route == "refresh" {
            request = request.bearer_auth(&access_token);
        } else {
            request = request.json(&credentials);
        }
        let response = request.send().await.unwrap();
        assert_eq!(response.status(), 200, "{route}");
        let cookie = response.headers()[reqwest::header::SET_COOKIE]
            .to_str()
            .unwrap();
        assert!(cookie.starts_with("jait_token="), "{route}");
        assert!(
            cookie.split("; ").any(|attribute| attribute == "Secure"),
            "{route}"
        );
        access_token = response.json::<Value>().await.unwrap()["access_token"]
            .as_str()
            .unwrap()
            .to_owned();
    }
}

#[test]
fn sign_in_origin_requires_https_or_localhost_and_no_url_components() {
    use jait_gateway::runtime::application::ApplicationConfig;

    let configure = |origin: &str| {
        ApplicationConfig::from_lookup(|key| {
            match key {
                "JAIT_RUST_APPLICATION" => Some("1"),
                "JAIT_RUST_DB" => Some("/state/gateway.sqlite"),
                "JAIT_RUST_PROJECT_ROOT" => Some("/project"),
                "JWT_SECRET" => Some("isolated-config-test-secret"),
                "JAIT_AUTH_ORIGIN" => Some(origin),
                _ => None,
            }
            .map(str::to_owned)
        })
    };
    for origin in ["https://jait.example", "http://localhost:3000/"] {
        assert!(configure(origin).is_ok(), "{origin}");
    }
    for origin in [
        "http://jait.example",
        "http://127.0.0.1:3000",
        "https://jait.example/sign-in",
        "https://jait.example?query=1",
        "https://user@jait.example",
        "https://jait.example/#sign-in",
    ] {
        assert!(configure(origin).is_err(), "{origin}");
    }
}

#[tokio::test]
async fn sign_in_method_reads_advertise_available_methods_and_scope_passkeys() {
    let origin = "https://jait.example.test";
    let gateway = Gateway::start_with_env(&[("JAIT_AUTH_ORIGIN", "https://jait.example.test/")]);
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(45))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}{path}", gateway.base);
    let discovery = client.get(url("/api/auth/methods")).send().await.unwrap();
    assert_eq!(discovery.status(), 200);
    assert_eq!(
        discovery.headers()[reqwest::header::CACHE_CONTROL],
        "no-store"
    );
    assert_eq!(
        discovery.json::<Value>().await.unwrap(),
        json!({"passkeys":true,"oidc":null})
    );

    let account = url("/api/auth/account-methods");
    let denied = client.get(&account).send().await.unwrap();
    assert_eq!(denied.status(), 401);
    assert!(
        !denied
            .headers()
            .contains_key(reqwest::header::CACHE_CONTROL)
    );
    assert_eq!(
        denied.json::<Value>().await.unwrap(),
        json!({"detail":"login_required"})
    );

    let registered = client
        .post(url("/api/auth/register"))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap();
    assert_eq!(registered.status(), 200);
    let registered: Value = registered.json().await.unwrap();
    let token = registered["access_token"].as_str().unwrap();
    {
        let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
        let other = jait_gateway::services::users::UserService::new(&db)
            .create_user("other", "other-pass-123")
            .unwrap();
        let owner_id = registered["user"]["id"].as_str().unwrap();
        for (id, user_id) in [("owner-key", owner_id), ("other-key", other.id.as_str())] {
            db.execute(
                "INSERT INTO auth_passkeys (id, user_id, public_key, counter, label, created_at)\n                 VALUES (?, ?, 'fixture-key', 7, 'Security key', '2026-01-02T03:04:05.000Z')",
                [id, user_id],
            )
            .unwrap();
        }
        db.execute(
            "INSERT INTO auth_oidc_identities (issuer, subject, user_id) VALUES (?, ?, ?)",
            ["https://accounts.example.test", "fixture-subject", owner_id],
        )
        .unwrap();
    }
    let listed = client
        .get(&account)
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(listed.status(), 200);
    assert_eq!(listed.headers()[reqwest::header::CACHE_CONTROL], "no-store");
    assert_eq!(
        listed.json::<Value>().await.unwrap(),
        json!({
            "passkeys":[{"id":"owner-key","label":"Security key","createdAt":"2026-01-02T03:04:05.000Z"}],
            "oidcLinked":false
        })
    );

    let remove = |id: &str| client.delete(url(&format!("/api/auth/passkeys/{id}")));
    let password = json!({"password":"owner-pass-123"});
    let denied = remove("owner-key")
        .header(reqwest::header::ORIGIN, origin)
        .header(reqwest::header::HOST, "jait.example.test")
        .json(&password)
        .send()
        .await
        .unwrap();
    assert_eq!(denied.status(), 401);
    assert!(
        !denied
            .headers()
            .contains_key(reqwest::header::CACHE_CONTROL)
    );
    assert_eq!(
        denied.json::<Value>().await.unwrap(),
        json!({"detail":"login_required"})
    );

    for supplied_origin in [None, Some("https://other.example.test")] {
        let mut request = remove("owner-key").bearer_auth(token).json(&password);
        if let Some(supplied_origin) = supplied_origin {
            request = request.header(reqwest::header::ORIGIN, supplied_origin);
        }
        let denied = request.send().await.unwrap();
        assert_eq!(denied.status(), 403);
        assert_eq!(denied.headers()[reqwest::header::CACHE_CONTROL], "no-store");
        assert_eq!(
            denied.json::<Value>().await.unwrap(),
            json!({"detail":"Invalid sign-in origin"})
        );
    }

    let authenticated_removal = |id: &str| {
        remove(id)
            .header(reqwest::header::ORIGIN, origin)
            .header(reqwest::header::HOST, "jait.example.test")
            .header(reqwest::header::COOKIE, format!("jait_token={token}"))
    };
    let denied = authenticated_removal("owner-key")
        .json(&json!({"password":"wrong-password"}))
        .send()
        .await
        .unwrap();
    assert_eq!(denied.status(), 403);
    assert_eq!(
        denied.json::<Value>().await.unwrap(),
        json!({"detail":"Incorrect password"})
    );

    for (id, status) in [("other-key", 404), ("owner-key", 204), ("owner-key", 404)] {
        let response = authenticated_removal(id)
            .json(&password)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), status);
        assert_eq!(
            response.headers()[reqwest::header::CACHE_CONTROL],
            "no-store"
        );
        if status == 204 {
            assert!(response.bytes().await.unwrap().is_empty());
        } else {
            assert_eq!(
                response.json::<Value>().await.unwrap(),
                json!({"detail":"Passkey not found"})
            );
        }
    }
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    let remaining: String = db
        .query_row("SELECT id FROM auth_passkeys", [], |row| row.get(0))
        .unwrap();
    assert_eq!(remaining, "other-key");
}

#[tokio::test]
async fn passkey_ceremonies_persist_the_credential_and_require_fresh_verified_assertions() {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as b64};
    use ed25519_dalek::{Signer, SigningKey};
    use reqwest::header::{CACHE_CONTROL, COOKIE, ORIGIN, SET_COOKIE};
    use sha2::{Digest, Sha256};
    use webauthn_kit::ciborium::{Value as Cbor, ser::into_writer};

    let origin = "https://jait.example.test";
    let rp_id = "jait.example.test";
    let gateway = Gateway::start_with_env(&[("JAIT_AUTH_ORIGIN", origin), ("CORS_ORIGIN", origin)]);
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(45))
        .build()
        .unwrap();
    let registered: Value = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let token = registered["access_token"].as_str().unwrap();
    let user_handle = b64.encode(registered["user"]["id"].as_str().unwrap());
    let endpoint = |path: &str| client.post(format!("{}/api/auth/passkeys/{path}", gateway.base));
    let post = |path: &str| endpoint(path).header(ORIGIN, origin);
    let register_options = || post("register/options").bearer_auth(token);
    let cookie_pair = |response: &reqwest::Response| {
        assert_eq!(response.headers()[CACHE_CONTROL], "no-store");
        let cookie = response.headers()[SET_COOKIE].to_str().unwrap();
        assert!(cookie.contains("Max-Age=300; Path=/; HttpOnly; SameSite=Lax; Secure"));
        cookie.split(';').next().unwrap().to_string()
    };
    let client_data = |kind: &str, challenge: &Value| {
        serde_json::to_vec(&json!({"type":kind,"challenge":challenge,"origin":origin})).unwrap()
    };

    for path in ["login/options", "login/verify"] {
        let rejected = endpoint(path)
            .header(ORIGIN, "https://other.example.test")
            .send()
            .await
            .unwrap();
        assert_eq!(rejected.status(), 403);
        assert!(!rejected.headers().contains_key(CACHE_CONTROL));
        assert!(!rejected.headers().contains_key(SET_COOKIE));
        assert_eq!(
            rejected.json::<Value>().await.unwrap(),
            json!({"error":"ORIGIN_FORBIDDEN"})
        );
    }
    for path in ["register/options", "register/verify"] {
        let rejected = endpoint(path)
            .header(ORIGIN, "tauri://localhost")
            .send()
            .await
            .unwrap();
        assert_eq!(rejected.status(), 401);
        assert!(!rejected.headers().contains_key(CACHE_CONTROL));
        assert_eq!(
            rejected.json::<Value>().await.unwrap(),
            json!({"detail":"login_required"})
        );
    }
    let rejected = register_options()
        .json(&json!({"password":"incorrect"}))
        .send()
        .await
        .unwrap();
    assert_eq!(rejected.status(), 403);
    assert!(!rejected.headers().contains_key(SET_COOKIE));

    let enrollment = register_options()
        .json(&json!({"password":"owner-pass-123","label":"  Test key  "}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let enrollment_cookie = cookie_pair(&enrollment);
    assert!(enrollment_cookie.starts_with("__Host-jait_auth_registration="));
    let options: Value = enrollment.json().await.unwrap();
    assert_eq!(options["rp"]["id"], rp_id);
    assert_eq!(options["user"]["id"], user_handle);
    assert_eq!(options["authenticatorSelection"]["residentKey"], "required");
    assert_eq!(
        options["authenticatorSelection"]["userVerification"],
        "required"
    );
    assert_eq!(options["excludeCredentials"], json!([]));

    // An isolated Ed25519 authenticator fixture exercises the browser wire format.
    let signer = SigningKey::from_bytes(&[7; 32]);
    let credential_id = [17; 32];
    let id = b64.encode(credential_id);
    let mut cose = Vec::new();
    into_writer(
        &Cbor::Map(vec![
            (Cbor::from(1), Cbor::from(1)),
            (Cbor::from(3), Cbor::from(-8)),
            (Cbor::from(-1), Cbor::from(6)),
            (
                Cbor::from(-2),
                Cbor::Bytes(signer.verifying_key().to_bytes().to_vec()),
            ),
        ]),
        &mut cose,
    )
    .unwrap();
    let rp_hash = Sha256::digest(rp_id.as_bytes());
    let authenticator_data = |flags: u8, counter: u32| {
        let mut data = rp_hash.to_vec();
        data.push(flags);
        data.extend_from_slice(&counter.to_be_bytes());
        data
    };
    // CBOR map {"fixture": true} exercises signed extension data framing.
    let extensions = b"\xa1\x67fixture\xf5";
    let mut registered_data = authenticator_data(0xc5, 7);
    registered_data.extend_from_slice(&[0; 16]);
    registered_data.extend_from_slice(&(credential_id.len() as u16).to_be_bytes());
    registered_data.extend_from_slice(&credential_id);
    registered_data.extend_from_slice(&cose);
    registered_data.extend_from_slice(extensions);
    let mut attestation = Vec::new();
    into_writer(
        &Cbor::Map(vec![
            (Cbor::Text("fmt".into()), Cbor::Text("none".into())),
            (Cbor::Text("attStmt".into()), Cbor::Map(vec![])),
            (Cbor::Text("authData".into()), Cbor::Bytes(registered_data)),
        ]),
        &mut attestation,
    )
    .unwrap();
    let registration = json!({
        "id":id,"rawId":id,"type":"public-key","clientExtensionResults":{},
        "response":{
            "clientDataJSON":b64.encode(client_data("webauthn.create", &options["challenge"])),
            "attestationObject":b64.encode(attestation),
        },
    });
    let verify_registration = || {
        post("register/verify")
            .bearer_auth(token)
            .header(COOKIE, &enrollment_cookie)
            .json(&registration)
    };
    let enrolled = verify_registration().send().await.unwrap();
    assert_eq!(enrolled.status(), 201);
    assert!(
        enrolled.headers()[SET_COOKIE]
            .to_str()
            .unwrap()
            .starts_with("__Host-jait_auth_registration=; Max-Age=0;")
    );
    assert_eq!(enrolled.json::<Value>().await.unwrap(), json!({"id":id}));
    let repeated = verify_registration().send().await.unwrap();
    assert_eq!(repeated.status(), 400);
    assert_eq!(
        repeated.json::<Value>().await.unwrap(),
        json!({"detail":"Start passkey enrollment again"})
    );

    let saved = || {
        let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
        db.query_row(
            "SELECT public_key, counter, label FROM auth_passkeys WHERE id = ?",
            [&id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, u32>(1)?,
                    row.get::<_, String>(2)?,
                ))
            },
        )
        .unwrap()
    };
    assert_eq!(saved(), (b64.encode(cose), 7, "Test key".into()));
    let login = |flags, counter, handle: String, extension_data: &[u8]| {
        let make_request = post("login/options");
        let verify = post("login/verify");
        let cookie_pair = &cookie_pair;
        let mut data = authenticator_data(flags, counter);
        data.extend_from_slice(extension_data);
        let id = &id;
        let signer = &signer;
        async move {
            let response = make_request
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap();
            let cookie = cookie_pair(&response);
            assert!(cookie.starts_with("__Host-jait_auth_passkey="));
            let options: Value = response.json().await.unwrap();
            assert_eq!(options["userVerification"], "required");
            assert!(options.get("allowCredentials").is_none());
            let client = client_data("webauthn.get", &options["challenge"]);
            let mut signed = data.clone();
            signed.extend_from_slice(&Sha256::digest(&client));
            let assertion = json!({
                "id":id,"rawId":id,"type":"public-key","clientExtensionResults":{},
                "response":{
                    "clientDataJSON":b64.encode(client),"authenticatorData":b64.encode(data),
                    "signature":b64.encode(signer.sign(&signed).to_bytes()),"userHandle":handle,
                },
            });
            verify.header(COOKIE, &cookie).json(&assertion)
        }
    };
    for (flags, counter, handle, extension_data) in [
        (0x01, 8, user_handle.clone(), &[][..]), // Missing user verification.
        (0x05, 8, b64.encode("different user"), &[][..]),
        (0x05, 7, user_handle.clone(), &[][..]), // Equal positive counter.
        (0x85, 8, user_handle.clone(), &[][..]), // Missing flagged extensions.
        (0x05, 8, user_handle.clone(), &extensions[..]), // Unflagged extensions.
    ] {
        let failed = login(flags, counter, handle, extension_data)
            .await
            .send()
            .await
            .unwrap();
        assert_eq!(failed.status(), 401);
        assert_eq!(
            failed.json::<Value>().await.unwrap(),
            json!({"detail":"Passkey sign-in failed"})
        );
    }
    assert_eq!(saved().1, 7);

    let first = login(0x85, 8, user_handle.clone(), extensions).await;
    let replay = first.try_clone().unwrap();
    let second = login(0x85, 8, user_handle, extensions).await;
    let (a, b) = tokio::join!(first.send(), second.send());
    let (a, b) = (a.unwrap(), b.unwrap());
    let (accepted, rejected) = if a.status().is_success() {
        (a, b)
    } else {
        (b, a)
    };
    assert_eq!(rejected.status(), 401);
    assert_eq!(accepted.status(), 200);
    assert_eq!(accepted.headers().get_all(SET_COOKIE).iter().count(), 2);
    assert_eq!(
        accepted.json::<Value>().await.unwrap()["user"],
        registered["user"]
    );
    assert_eq!(saved().1, 8);
    assert_eq!(replay.send().await.unwrap().status(), 401);
}

#[tokio::test]
async fn oidc_method_discovery_reports_brand_and_reads_only_the_current_issuer_link() {
    let issuer = "https://login.example.test/tenant";
    let gateway = Gateway::start_with_env(&[
        ("JAIT_AUTH_ORIGIN", "https://jait.example.test"),
        ("JAIT_OIDC_ISSUER", issuer),
        ("JAIT_OIDC_CLIENT_ID", "test-client"),
        ("JAIT_OIDC_CLIENT_SECRET", "test-client-secret"),
        ("JAIT_OIDC_LABEL", " Entra ID "),
    ]);
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(45))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}{path}", gateway.base);
    let discovery = client.get(url("/api/auth/methods")).send().await.unwrap();
    assert_eq!(discovery.status(), 200);
    assert_eq!(
        discovery.headers()[reqwest::header::CACHE_CONTROL],
        "no-store"
    );
    assert_eq!(
        discovery.json::<Value>().await.unwrap(),
        json!({"passkeys":true,"oidc":{"label":"Entra ID","icon":"microsoft"}})
    );
    let registered = client
        .post(url("/api/auth/register"))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let token = registered["access_token"].as_str().unwrap();
    let owner = registered["user"]["id"].as_str().unwrap();
    for (linked_issuer, linked) in [("https://other.example.test", false), (issuer, true)] {
        {
            let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
            db.execute(
                "INSERT INTO auth_oidc_identities (issuer, subject, user_id) VALUES (?, ?, ?)",
                [linked_issuer, "test-subject", owner],
            )
            .unwrap();
        }
        let response = client
            .get(url("/api/auth/account-methods"))
            .bearer_auth(token)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(
            response.headers()[reqwest::header::CACHE_CONTROL],
            "no-store"
        );
        assert_eq!(
            response.json::<Value>().await.unwrap(),
            json!({"passkeys":[],"oidcLinked":linked})
        );
    }
}

#[tokio::test]
async fn oidc_routes_enforce_origin_authentication_and_issuer_scope() {
    let issuer = "https://identity.example.test/tenant";
    let origin = "https://jait.example.test";
    let gateway = Gateway::start_with_env(&[
        ("JAIT_AUTH_ORIGIN", origin),
        ("CORS_ORIGIN", origin),
        ("JAIT_OIDC_ISSUER", issuer),
        ("JAIT_OIDC_CLIENT_ID", "test-client"),
        ("JAIT_OIDC_CLIENT_SECRET", "test-client-secret"),
    ]);
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(45))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let url = |path: &str| format!("{}{path}", gateway.base);
    let callback = client
        .get(url("/api/auth/oidc/callback?code=unsolicited&state=unused"))
        .send()
        .await
        .unwrap();
    assert_eq!(callback.status(), 303);
    assert_eq!(
        callback.headers()[reqwest::header::LOCATION],
        "/?sign-in=failed"
    );
    assert_eq!(
        callback.headers()[reqwest::header::CACHE_CONTROL],
        "no-store"
    );
    assert_eq!(
        callback.headers()[reqwest::header::REFERRER_POLICY],
        "no-referrer"
    );
    assert!(!callback.headers().contains_key(reqwest::header::SET_COOKIE));

    let rejected = client
        .post(url("/api/auth/oidc/start"))
        .header(reqwest::header::ORIGIN, "https://other.example.test")
        .send()
        .await
        .unwrap();
    assert_eq!(rejected.status(), 403);
    assert_eq!(
        rejected.json::<Value>().await.unwrap(),
        json!({"error":"ORIGIN_FORBIDDEN"})
    );
    let wrong_sign_in_origin = client
        .post(url("/api/auth/oidc/start"))
        .header(reqwest::header::ORIGIN, "tauri://localhost")
        .send()
        .await
        .unwrap();
    assert_eq!(wrong_sign_in_origin.status(), 403);
    assert_eq!(
        wrong_sign_in_origin.headers()[reqwest::header::CACHE_CONTROL],
        "no-store"
    );
    assert_eq!(
        wrong_sign_in_origin.json::<Value>().await.unwrap(),
        json!({"detail":"Invalid sign-in origin"})
    );
    let anonymous = client
        .post(url("/api/auth/oidc/link"))
        .header(reqwest::header::ORIGIN, origin)
        .json(&json!({"password":"owner-pass-123"}))
        .send()
        .await
        .unwrap();
    assert_eq!(anonymous.status(), 401);
    assert_eq!(
        anonymous.json::<Value>().await.unwrap(),
        json!({"detail":"login_required"})
    );
    let anonymous_wrong_sign_in_origin = client
        .delete(url("/api/auth/oidc/link"))
        .header(reqwest::header::ORIGIN, "tauri://localhost")
        .send()
        .await
        .unwrap();
    assert_eq!(anonymous_wrong_sign_in_origin.status(), 401);

    let registered = client
        .post(url("/api/auth/register"))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let token = registered["access_token"].as_str().unwrap();
    let owner = registered["user"]["id"].as_str().unwrap();
    for linked_issuer in [issuer, "https://other.example.test"] {
        let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
        db.execute(
            "INSERT INTO auth_oidc_identities (issuer, subject, user_id) VALUES (?, ?, ?)",
            [linked_issuer, "test-subject", owner],
        )
        .unwrap();
    }
    for method in [reqwest::Method::POST, reqwest::Method::DELETE] {
        let incorrect = client
            .request(method, url("/api/auth/oidc/link"))
            .header(reqwest::header::ORIGIN, origin)
            .bearer_auth(token)
            .json(&json!({"password":"incorrect password"}))
            .send()
            .await
            .unwrap();
        assert_eq!(incorrect.status(), 403);
        assert_eq!(
            incorrect.json::<Value>().await.unwrap(),
            json!({"detail":"Incorrect password"})
        );
    }
    for _ in 0..2 {
        let unlinked = client
            .delete(url("/api/auth/oidc/link"))
            .header(reqwest::header::ORIGIN, origin)
            .bearer_auth(token)
            .json(&json!({"password":"owner-pass-123"}))
            .send()
            .await
            .unwrap();
        assert_eq!(unlinked.status(), 204);
        assert_eq!(
            unlinked.headers()[reqwest::header::CACHE_CONTROL],
            "no-store"
        );
    }
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    let still_linked: String = db
        .query_row(
            "SELECT issuer FROM auth_oidc_identities WHERE user_id = ?",
            [owner],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(still_linked, "https://other.example.test");
}
