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
        json!({"passkeys":false,"oidc":null})
    );

    let account = url("/api/auth/account-methods");
    let denied = client.get(&account).send().await.unwrap();
    assert_eq!(denied.status(), 401);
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
    assert_eq!(denied.headers()[reqwest::header::CACHE_CONTROL], "no-store");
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
