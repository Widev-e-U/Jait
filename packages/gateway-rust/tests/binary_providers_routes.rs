//! Provider and provider-account routes through the production binary.
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex, mpsc},
    time::Duration,
};

struct Gateway {
    child: Child,
    directory: PathBuf,
    base: String,
}

impl Gateway {
    fn start() -> Self {
        Self::start_with(&[])
    }

    /// Starts the binary with extra environment entries on top of the isolated base.
    fn start_with(extra: &[(&str, String)]) -> Self {
        let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/binary-providers-tests")
            .join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&directory).unwrap();
        let directory = directory.canonicalize().unwrap();
        std::fs::write(directory.join("notes.txt"), "binary-policy-marker").unwrap();
        Self::start_in(directory, extra)
    }

    fn start_in(directory: PathBuf, extra: &[(&str, String)]) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_jait-gateway"))
            .env_clear()
            .env("HOME", &directory)
            .env("JAIT_RUST_APPLICATION", "1")
            .env("JAIT_RUST_PORT", "0")
            .env("JAIT_RUST_PROJECT_ROOT", &directory)
            .env("JAIT_RUST_DB", directory.join("gateway.sqlite"))
            .env("JWT_SECRET", "isolated-repos-secret")
            .envs(extra.iter().map(|(key, value)| (*key, value.as_str())))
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
        if !self.directory.as_os_str().is_empty() {
            let _ = std::fs::remove_dir_all(&self.directory);
        }
    }
}
#[tokio::test]
async fn provider_routes_through_the_binary() {
    let mut gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}{path}", gateway.base);
    let register = |name: &'static str, invitation: Option<Value>| {
        let client = client.clone();
        let target = url("/api/auth/register");
        async move {
            let mut body = json!({"username":name, "password":"owner-pass-123"});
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
    let call = |method: reqwest::Method, path: String, token: String, body: Option<Value>| {
        let client = client.clone();
        let target = url(&path);
        async move {
            let mut request = client.request(method, target).bearer_auth(token);
            if let Some(body) = body {
                request = request.json(&body);
            }
            let response = request.send().await.unwrap();
            let status = response.status().as_u16();
            let text = response.text().await.unwrap();
            (
                status,
                serde_json::from_str::<Value>(&text).unwrap_or(Value::String(text)),
            )
        }
    };
    use reqwest::Method as M;

    let o = owner.clone();
    let x = other.clone();

    let ollama_session = "/api/provider-usage/ollama/session";
    for (token, body, expected) in [
        ("", json!({"session": null}), 401),
        (o.as_str(), json!({}), 400),
        (o.as_str(), json!({"session": "cookie; other=value"}), 400),
        (o.as_str(), json!({"session": null}), 200),
    ] {
        let (status, response) =
            call(M::POST, ollama_session.into(), token.into(), Some(body)).await;
        assert_eq!(status, expected, "{response}");
        if expected == 200 {
            assert_eq!(response, json!({"ok": true}));
        }
    }

    for (m, p) in [
        (M::GET, "/api/providers"),
        (M::GET, "/api/providers/jait/auth/status"),
        (M::GET, "/api/provider-accounts"),
        (M::GET, "/api/provider-usage"),
        (M::GET, "/api/provider-usage/summary"),
    ] {
        let (st, _) = call(m.clone(), p.into(), String::new(), None).await;
        assert_eq!(st, 401, "{m} {p}");
    }

    let ollama_api_key = "/api/provider-usage/ollama/api-key";
    for (token, key, expected, message) in [
        ("", "key", 401, None),
        (o.as_str(), " ", 400, Some("Enter an Ollama Cloud API key.")),
        (
            o.as_str(),
            "invalid\nkey",
            400,
            Some(
                "Could not retrieve usage with this key. Check the key and connection, then try again. Your saved key has not changed.",
            ),
        ),
    ] {
        let (status, response) = call(
            M::POST,
            ollama_api_key.into(),
            token.into(),
            Some(json!({"apiKey": key})),
        )
        .await;
        assert_eq!(status, expected, "{response}");
        if let Some(message) = message {
            assert_eq!(response, json!({"error": message}));
        }
    }

    let (st, b) = call(M::GET, "/api/providers".into(), o.clone(), None).await;
    assert_eq!(st, 200, "{b}");
    assert!(
        b["providers"].as_array().is_some_and(|a| !a.is_empty()),
        "{b}"
    );
    let (st, b) = call(M::GET, "/api/provider-accounts".into(), o.clone(), None).await;
    assert_eq!(st, 200, "{b}");
    assert_eq!(b["accounts"], json!([]));
    // Supported private-account provider types are advertised, while auth-disabled `pi` is not.
    let provider_types: Vec<&str> = b["providerTypes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|item| item["providerType"].as_str())
        .collect();
    assert!(provider_types.contains(&"codex"), "{b}");
    assert!(provider_types.contains(&"opencode"), "{b}");
    assert!(!provider_types.contains(&"pi"), "{b}");
    let (st, b) = call(M::GET, "/api/provider-usage".into(), o.clone(), None).await;
    assert!(st == 200 && b["usage"] == json!([]), "{b}");
    let (st, b) = call(
        M::GET,
        "/api/provider-usage/summary".into(),
        o.clone(),
        None,
    )
    .await;
    assert!(st == 200 && b["profiles"] == json!([]), "{b}");

    let settings = "/api/auth/settings";
    let ollama_session = "/api/provider-usage/ollama/session";
    let ollama_api_key = "/api/provider-usage/ollama/api-key";
    let keys = json!({
        "OLLAMA_SESSION_COOKIE": "saved-cookie",
        "OLLAMA_API_KEY": "saved-api-key"
    });
    for token in [&o, &x] {
        let (status, body) = call(
            M::PATCH,
            settings.into(),
            token.clone(),
            Some(json!({"api_keys": keys})),
        )
        .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["api_keys"], keys);
    }
    for (path, payload, error) in [
        (
            ollama_session,
            json!({"session": "bad;cookie"}),
            "Enter only the Ollama __Secure-session cookie value.",
        ),
        (
            ollama_api_key,
            json!({"apiKey": " "}),
            "Enter an Ollama Cloud API key.",
        ),
    ] {
        let (status, _) = call(M::POST, path.into(), String::new(), Some(payload.clone())).await;
        assert_eq!(status, 401, "{path}");
        let (status, body) = call(M::POST, path.into(), o.clone(), Some(payload)).await;
        assert_eq!(status, 400, "{path}: {body}");
        assert_eq!(body, json!({"error": error}), "{path}");
    }
    let (status, body) = call(M::GET, settings.into(), o.clone(), None).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["api_keys"], keys);

    let (status, body) = call(
        M::POST,
        ollama_session.into(),
        o.clone(),
        Some(json!({"session": null})),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body, json!({"ok": true}));
    let (status, body) = call(M::GET, settings.into(), o.clone(), None).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["api_keys"], json!({"OLLAMA_API_KEY": "saved-api-key"}));
    let (status, body) = call(M::GET, settings.into(), x.clone(), None).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["api_keys"], keys);

    let (st, _) = call(
        M::POST,
        "/api/provider-accounts".into(),
        o.clone(),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, 400);
    let (st, b) = call(
        M::PATCH,
        "/api/provider-accounts/nope".into(),
        o.clone(),
        Some(json!({"label":""})),
    )
    .await;
    assert_eq!(st, 404, "{b}");
    assert_eq!(b, json!({"error": "Provider account not found"}));
    let (st, b) = call(
        M::PATCH,
        "/api/provider-accounts/nope".into(),
        o.clone(),
        Some(json!({"label":"x"})),
    )
    .await;
    assert_eq!(st, 404, "{b}");
    let (st, _) = call(
        M::DELETE,
        "/api/provider-accounts/nope".into(),
        o.clone(),
        None,
    )
    .await;
    assert_eq!(st, 404);
    let (st, _) = call(
        M::POST,
        "/api/provider-accounts/nope/opencode-go".into(),
        o.clone(),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, 404);
    let (st, b) = call(M::GET, "/api/providers/nope/models".into(), o.clone(), None).await;
    assert_eq!(st, 404, "{b}");
    let (st, b) = call(
        M::GET,
        "/api/providers/nope/auth/status".into(),
        o.clone(),
        None,
    )
    .await;
    assert_eq!(st, 404, "{b}");
    assert_eq!(b, json!({"error": "Unknown provider: nope"}));

    let (st, b) = call(
        M::GET,
        "/api/providers/jait/auth/status".into(),
        o.clone(),
        None,
    )
    .await;
    assert_eq!(st, 200, "{b}");
    assert_eq!(
        b,
        json!({
            "login": false,
            "logout": false,
            "deviceCode": false,
            "authenticated": null,
            "detail": "Jait uses API keys configured in Jait settings rather than a CLI login.",
        }),
    );
    let (st, b) = call(
        M::GET,
        "/api/providers/pi/auth/status".into(),
        o.clone(),
        None,
    )
    .await;
    assert_eq!(st, 200, "{b}");
    assert_eq!(
        b,
        json!({
            "login": false,
            "logout": false,
            "deviceCode": false,
            "authenticated": null,
            "detail": "Auth is managed by the ACP agent.",
        }),
    );
    let (st, b) = call(
        M::POST,
        "/api/providers/omniroute/test".into(),
        o.clone(),
        Some(json!({"baseUrl":"file:///x"})),
    )
    .await;
    assert_eq!(st, 400, "{b}");
    let (st, b) = call(
        M::POST,
        "/api/providers/backend/test".into(),
        o.clone(),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, 400, "{b}");
    let (st, b) = call(
        M::POST,
        "/api/providers/nope/auth/logout".into(),
        o.clone(),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, 404, "{b}");
    // Providers with auth disabled (`pi`) refuse account creation and leave both
    // users' account lists empty.
    let (st, body) = call(
        M::POST,
        "/api/provider-accounts".into(),
        o.clone(),
        Some(json!({"providerType":"pi", "label":"Original"})),
    )
    .await;
    assert_eq!(st, 400, "{body}");
    assert!(body["error"].as_str().unwrap().contains("not supported"));
    let (st, body) = call(M::GET, "/api/provider-accounts".into(), o.clone(), None).await;
    assert_eq!(st, 200, "{body}");
    assert_eq!(body["accounts"], json!([]));
    // Another user sees an empty account list and cannot touch accounts.
    let (st, b) = call(M::GET, "/api/provider-accounts".into(), x.clone(), None).await;
    assert!(st == 200 && b["accounts"] == json!([]), "{b}");

    // Load a persisted account as an upgrade would, without requiring private
    // provider launch or starting a provider process.
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    assert_eq!(
        db.execute(
            "INSERT INTO provider_accounts (id, user_id, provider_type, label, created_at, updated_at)
             SELECT 'saved-account', id, 'codex', 'Original', '2026-01-01', '2026-01-01'
             FROM users WHERE username = 'owner'",
            [],
        )
        .unwrap(),
        1
    );
    assert_eq!(
        db.execute(
            "INSERT INTO provider_accounts (id, user_id, provider_type, label, created_at, updated_at)
             SELECT 'other-account', id, 'codex', 'Taken', '2026-01-01', '2026-01-01'
             FROM users WHERE username = 'owner'",
            [],
        )
        .unwrap(),
        1
    );
    assert_eq!(
        db.execute(
            "INSERT INTO provider_accounts (id, user_id, provider_type, node_id, label, created_at, updated_at)
             SELECT 'remote-account', id, 'codex', 'remote-node', 'On a node', '2026-01-01', '2026-01-01'
             FROM users WHERE username = 'owner'",
            [],
        )
        .unwrap(),
        1
    );
    let profile = |body: &Value, id: &str| {
        body["profiles"]
            .as_array()
            .unwrap()
            .iter()
            .find(|profile| profile["id"] == id)
            .unwrap()
            .clone()
    };
    let mut refresh_timestamp = None;
    for (mode, expected_error) in [
        ("0", Value::Null),
        ("force", json!("Codex usage refresh failed")),
        ("1", json!("Codex usage refresh failed")),
        ("0", Value::Null),
    ] {
        let (status, body) = call(
            M::GET,
            format!("/api/provider-usage/summary?refresh={mode}"),
            o.clone(),
            None,
        )
        .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(profile(&body, "saved-account")["error"], expected_error);
        assert!(profile(&body, "remote-account")["error"].is_null());
        if mode == "force" {
            refresh_timestamp = body["generatedAt"].as_str().map(str::to_owned);
            assert!(refresh_timestamp.is_some());
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        } else if let Some(refreshed_at) = &refresh_timestamp {
            if mode == "1" {
                assert_eq!(body["generatedAt"].as_str(), Some(refreshed_at.as_str()));
            } else {
                assert_ne!(body["generatedAt"].as_str(), Some(refreshed_at.as_str()));
            }
        }
    }
    let (status, body) = call(
        M::GET,
        "/api/provider-usage/summary?refresh=force".into(),
        x.clone(),
        None,
    )
    .await;
    assert!(status == 200 && body["profiles"] == json!([]), "{body}");
    let account_path = "/api/provider-accounts/saved-account";
    let (status, _) = call(
        M::PATCH,
        account_path.into(),
        String::new(),
        Some(json!({"label":"Anonymous"})),
    )
    .await;
    assert_eq!(status, 401);
    let (status, body) = call(
        M::PATCH,
        account_path.into(),
        x,
        Some(json!({"label":"Other user's label"})),
    )
    .await;
    assert_eq!(status, 404, "{body}");
    for (label, status, error) in [
        ("  ".to_owned(), 400, "Account label is required"),
        (
            "🎵".repeat(41),
            400,
            "Account label must be 80 characters or fewer",
        ),
        (
            "Taken".to_owned(),
            409,
            "An account with this label already exists",
        ),
    ] {
        let (actual_status, body) = call(
            M::PATCH,
            account_path.into(),
            o.clone(),
            Some(json!({"label": label})),
        )
        .await;
        assert_eq!(actual_status, status, "{body}");
        assert_eq!(body, json!({"error": error}));
    }
    let (status, body) = call(M::GET, "/api/provider-accounts".into(), o.clone(), None).await;
    assert_eq!(status, 200, "{body}");
    let saved = |body: Value| {
        body["accounts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|account| account["id"] == "saved-account")
            .unwrap()
            .clone()
    };
    assert_eq!(saved(body)["label"], "Original");

    let (status, body) = call(
        M::PATCH,
        account_path.into(),
        o.clone(),
        Some(json!({"label":"  Renamed account  "})),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["account"]["id"], "saved-account");
    assert_eq!(body["account"]["label"], "Renamed account");
    let (status, body) = call(M::GET, "/api/provider-accounts".into(), o, None).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(saved(body)["label"], "Renamed account");

    // Persisted records must be re-registered on restart, not just returned
    // by the accounts table. A conflicting id must not replace Jait.
    db.execute("INSERT INTO provider_accounts(id,user_id,provider_type,node_id,label,created_at,updated_at)
                SELECT 'jait',id,'codex','remote-node','Collision','2026-01-01','2026-01-01'
                FROM users WHERE username='owner'", []).unwrap();
    drop(db);
    gateway.child.kill().unwrap();
    gateway.child.wait().unwrap();
    let restarted = Gateway::start_in(std::mem::take(&mut gateway.directory), &[]);
    for (token, visible) in [(&owner, true), (&other, false)] {
        let body: Value = client
            .get(format!("{}/api/providers", restarted.base))
            .bearer_auth(token)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        let providers = body["providers"].as_array().unwrap();
        assert!(
            providers
                .iter()
                .any(|entry| entry["id"] == "jait" && entry["providerType"] != "codex")
        );
        assert_eq!(
            providers
                .iter()
                .any(|entry| entry["id"] == "saved-account" && entry["nodeId"] == "gateway"),
            visible,
            "{body}"
        );
        // A disconnected account remains manageable, but it cannot run here.
        assert!(
            !providers
                .iter()
                .any(|entry| entry["id"] == "remote-account")
        );
        assert_eq!(
            body["accounts"]
                .as_array()
                .unwrap()
                .iter()
                .any(|entry| entry["id"] == "remote-account"),
            visible,
            "{body}"
        );
        let response = client
            .get(format!(
                "{}/api/providers/remote-account/models?nodeId=gateway",
                restarted.base
            ))
            .bearer_auth(token)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 404);
        assert!(!providers.iter().any(|entry| {
            entry["name"]
                .as_str()
                .is_some_and(|name| name.contains("Collision"))
        }));
    }
}

/// Writes an executable `/bin/sh` script.
#[cfg(unix)]
fn script(path: &std::path::Path, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn local_provider_cli_update_through_the_binary() {
    assert_local_provider_cli_update(true).await;
}

#[cfg(unix)]
#[tokio::test]
async fn local_provider_cli_update_with_background_checks_disabled() {
    assert_local_provider_cli_update(false).await;
}

#[cfg(unix)]
async fn assert_local_provider_cli_update(checks_enabled: bool) {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../.jait/artifacts/disposable")
        .join(format!("provider-update-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root).unwrap();
    let root = root.canonicalize().unwrap();
    script(
        &root.join("npm"),
        r#"[ "$#" = 3 ] && [ "$1" = install ] && [ "$2" = --global ] && [ "$3" = '@openai/codex@latest' ] || exit 9
[ -z "$JWT_SECRET" ] || exit 8
printf '%s' "$3" > "$HOME/installed-package""#,
    );
    script(
        &root.join("codex"),
        r#"[ "$1" = --version ] && [ -f "$HOME/installed-package" ] || exit 9
printf 'codex-cli 1.2.3\n'"#,
    );
    let latest_version = std::sync::Arc::new(std::sync::Mutex::new("1.2.3"));
    let registry_version = latest_version.clone();
    let registry = axum::Router::new().route(
        "/{package}/latest",
        axum::routing::get(
            move |axum::extract::Path(package): axum::extract::Path<String>| {
                assert_eq!(package, "@openai/codex");
                let version = *registry_version.lock().unwrap();
                async move { axum::Json(json!({"version":version})) }
            },
        ),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let registry = tokio::spawn(async move { axum::serve(listener, registry).await.unwrap() });
    let gateway = Gateway::start_with(&[
        ("PATH", root.to_string_lossy().into_owned()),
        ("JAIT_RUST_PROVIDER_REGISTRY_TEST_ORIGIN", origin),
        (
            "JAIT_DISABLE_PROVIDER_UPDATE_CHECKS",
            if checks_enabled { "0" } else { "1" }.into(),
        ),
        (
            "JAIT_ACP_PROVIDERS",
            json!([{"id":"codex-test","providerType":"codex","command":"codex"}]).to_string(),
        ),
    ]);
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let url = format!("{}/api/providers/codex-test/update", gateway.base);
    assert_eq!(client.post(&url).send().await.unwrap().status(), 401);
    assert!(!gateway.directory.join("installed-package").exists());
    let signup: Value = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username":"update-owner","password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let token = signup["access_token"].as_str().unwrap();
    let unsupported = client
        .post(format!("{}/api/providers/jait/update", gateway.base))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(unsupported.status(), 404);
    assert!(!gateway.directory.join("installed-package").exists());
    let response = client.post(&url).bearer_auth(token).send().await.unwrap();
    let status = response.status();
    let result: Value = response.json().await.unwrap();
    assert_eq!(status, 200, "{result}");
    assert_eq!(result["ok"], true);
    assert_eq!(result["currentVersion"], "1.2.3");
    assert_eq!(result["latestVersion"], "1.2.3");
    assert_eq!(result["updateAvailable"], false);
    assert_eq!(
        std::fs::read_to_string(gateway.directory.join("installed-package")).unwrap(),
        "@openai/codex@latest"
    );

    *latest_version.lock().unwrap() = "2.0.0";
    for query in ["", "?fresh=1", "?fresh=true"] {
        let body: Value = client
            .get(format!("{}/api/providers{query}", gateway.base))
            .bearer_auth(token)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        let codex = body["providers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|provider| provider["id"] == "codex-test")
            .unwrap();
        if checks_enabled {
            assert_eq!(codex["update"]["latestVersion"], "1.2.3", "{query}");
        } else {
            assert!(codex.get("update").is_none(), "{query}: {codex}");
        }
    }
    registry.abort();
    std::fs::remove_dir_all(root).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn provider_update_checks_background_service_populates_and_refreshes_provider_updates() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../.jait/artifacts/disposable")
        .join(format!("provider-update-bg-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root).unwrap();
    let root = root.canonicalize().unwrap();
    script(
        &root.join("codex"),
        r#"[ "$1" = --version ] && [ -z "$JWT_SECRET" ] || exit 9
printf 'codex-cli 1.0.0\n'"#,
    );
    let latest_version = std::sync::Arc::new(std::sync::Mutex::new("1.2.0".to_owned()));
    let state_version = latest_version.clone();
    let registry = axum::Router::new().route(
        "/{package}/latest",
        axum::routing::get(
            move |axum::extract::Path(package): axum::extract::Path<String>| {
                let state_version = state_version.clone();
                async move {
                    assert_eq!(package, "@openai/codex");
                    let version = state_version.lock().unwrap().clone();
                    axum::Json(json!({"version": version}))
                }
            },
        ),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let registry = tokio::spawn(async move { axum::serve(listener, registry).await.unwrap() });
    let gateway = Gateway::start_with(&[
        ("PATH", root.to_string_lossy().into_owned()),
        ("JAIT_RUST_PROVIDER_REGISTRY_TEST_ORIGIN", origin),
        ("JAIT_PROVIDER_UPDATE_CHECK_INTERVAL_MS", "150".into()),
        (
            "JAIT_ACP_PROVIDERS",
            json!([{"id":"codex-bg","providerType":"codex","command":"codex"}]).to_string(),
        ),
    ]);
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let signup: Value = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username":"bg-update-owner","password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let token = signup["access_token"].as_str().unwrap().to_owned();

    let wait_for_latest = |expected: &'static str| {
        let client = client.clone();
        let base = gateway.base.clone();
        let token = token.clone();
        async move {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
            loop {
                let body: Value = client
                    .get(format!("{base}/api/providers"))
                    .bearer_auth(&token)
                    .send()
                    .await
                    .unwrap()
                    .error_for_status()
                    .unwrap()
                    .json()
                    .await
                    .unwrap();
                if let Some(provider) = body["providers"]
                    .as_array()
                    .and_then(|list| list.iter().find(|p| p["id"] == "codex-bg"))
                    && provider["update"]["latestVersion"] == expected
                {
                    return provider["update"].clone();
                }
                assert!(
                    tokio::time::Instant::now() < deadline,
                    "timed out waiting for background providerUpdateChecks version {expected}"
                );
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }
    };

    // Startup background check populates cached update metadata on GET /api/providers.
    let first = wait_for_latest("1.2.0").await;
    assert_eq!(first["currentVersion"], "1.0.0");
    assert_eq!(first["updateAvailable"], true);

    // Periodic timer re-checks in the background and observes the new version.
    *latest_version.lock().unwrap() = "1.3.0".to_owned();
    let refreshed = wait_for_latest("1.3.0").await;
    assert_eq!(refreshed["currentVersion"], "1.0.0");
    assert_eq!(refreshed["updateAvailable"], true);

    registry.abort();
    std::fs::remove_dir_all(root).unwrap();
}

/// A fake ACP agent that answers the first `initialize` request with `result`.
#[cfg(unix)]
fn fake_acp_agent(path: &std::path::Path, result: Value) {
    let reply = json!({"jsonrpc":"2.0","id":1,"result":result}).to_string();
    script(
        path,
        // Blocks on stdin (a builtin, as PATH holds only fakes) until the probe shuts it down.
        &format!("IFS= read -r request\nprintf '%s\\n' '{reply}'\nIFS= read -r more"),
    );
}

#[cfg(unix)]
#[tokio::test]
async fn configured_acp_agent_managed_auth_status_through_the_binary() {
    let bin = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../.jait/artifacts/binary-providers-tests")
        .join(format!("fake-bin-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&bin).unwrap();
    let bin = bin.canonicalize().unwrap();
    // Provider CLIs: Codex reports a signed-in user, Claude Code does not.
    script(
        &bin.join("codex"),
        r#"[ "$1 $2" = "login status" ] || exit 9"#,
    );
    script(&bin.join("claude"), "exit 1");
    let signed_in_agent = bin.join("signed-in-acp");
    fake_acp_agent(
        &signed_in_agent,
        json!({"protocolVersion":1,"authMethods":[{"id":"chatgpt","name":"ChatGPT"}],
               "agentCapabilities":{"auth":{"logout":true}}}),
    );
    let plain_agent = bin.join("plain-acp");
    fake_acp_agent(&plain_agent, json!({"protocolVersion":1,"authMethods":[]}));
    let definitions = json!([
        {"id":"agent-auth", "command":"missing-acp-agent-for-auth-test", "auth":false},
        {"id":"gateway-auth", "command":"missing-acp-agent-for-auth-test"},
        {"id":"codex-account", "name":"Codex", "providerType":"codex",
         "command":signed_in_agent.to_string_lossy()},
        {"id":"claude-account", "name":"Claude Code", "providerType":"claude-code",
         "command":plain_agent.to_string_lossy()},
    ]);
    let gateway = Gateway::start_with(&[
        ("JAIT_ACP_PROVIDERS", definitions.to_string()),
        ("PATH", bin.to_string_lossy().into_owned()),
    ]);
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let registration = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username":"acp-auth-owner","password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let token = registration["access_token"].as_str().unwrap();
    let snapshot = client
        .get(format!("{}/api/providers", gateway.base))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let providers = snapshot["providers"].as_array().unwrap();
    for (id, authenticated) in [("codex-account", true), ("claude-account", false)] {
        let row = providers.iter().find(|row| row["id"] == id).unwrap();
        assert_eq!(row["auth"]["authenticated"], authenticated, "{row}");
        assert_eq!(row["installed"], true, "{row}");
        assert_eq!(row["available"], authenticated, "{row}");
    }
    for (provider, expected_status, expected_body) in [
        (
            "agent-auth",
            200,
            json!({
                "login": false,
                "logout": false,
                "deviceCode": false,
                "authenticated": null,
                "detail": "Auth is managed by the ACP agent.",
            }),
        ),
        (
            "gateway-auth",
            200,
            json!({
                "login": false,
                "logout": false,
                "deviceCode": false,
                "authenticated": null,
                "detail": "Unable to start gateway-auth: ACP spawn failed: No such file or directory (os error 2)",
            }),
        ),
        (
            "codex-account",
            200,
            json!({
                "login": true,
                "logout": true,
                "deviceCode": false,
                "authenticated": true,
                "detail": "Codex credentials are configured. Login and logout are managed through ACP.",
            }),
        ),
        (
            "claude-account",
            200,
            json!({
                "login": false,
                "logout": false,
                "deviceCode": false,
                "authenticated": false,
                "detail": "Claude Code credentials are not configured. Login and logout are managed through ACP.",
            }),
        ),
    ] {
        let url = format!("{}/api/providers/{provider}/auth/status", gateway.base);
        let unauthenticated = client.get(&url).send().await.unwrap();
        assert_eq!(unauthenticated.status(), 401, "{provider}");
        // The second read is served from the cached probe and must not change.
        for _ in 0..2 {
            let response = client.get(&url).bearer_auth(token).send().await.unwrap();
            assert_eq!(response.status(), expected_status, "{provider}");
            assert_eq!(response.json::<Value>().await.unwrap(), expected_body);
        }
    }

    for operation in ["login", "logout"] {
        for (provider, detail) in [
            ("agent-auth", "Auth is managed by the ACP agent."),
            (
                "jait",
                "Jait uses API keys configured in Jait settings rather than a CLI login.",
            ),
        ] {
            let response = client
                .post(format!(
                    "{}/api/providers/{provider}/auth/{operation}",
                    gateway.base
                ))
                .bearer_auth(token)
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), 501, "{provider} {operation}");
            assert_eq!(
                response.json::<Value>().await.unwrap(),
                json!({
                    "ok": false, "status": "unsupported", "providerId": provider, "message": detail,
                })
            );
        }
        let url = format!("{}/api/providers/unknown/auth/{operation}", gateway.base);
        let unauthenticated = client.post(&url).send().await.unwrap();
        assert_eq!(unauthenticated.status(), 401);
        let response = client.post(url).bearer_auth(token).send().await.unwrap();
        assert_eq!(response.status(), 404);
        assert_eq!(
            response.json::<Value>().await.unwrap(),
            json!({"error": "Unknown provider: unknown"})
        );
    }
    // A gateway-managed agent that cannot start: login fails, logout reports why.
    let url = format!("{}/api/providers/gateway-auth/auth/login", gateway.base);
    assert_eq!(client.post(&url).send().await.unwrap().status(), 401);
    let response = client.post(url).bearer_auth(token).send().await.unwrap();
    assert_eq!(response.status(), 500);
    assert_eq!(
        response.json::<Value>().await.unwrap(),
        json!({"error": "Provider login failed"})
    );
    let url = format!("{}/api/providers/gateway-auth/auth/logout", gateway.base);
    assert_eq!(client.post(&url).send().await.unwrap().status(), 401);
    let response = client.post(url).bearer_auth(token).send().await.unwrap();
    assert_eq!(response.status(), 501);
    assert_eq!(
        response.json::<Value>().await.unwrap(),
        json!({"ok": false, "status": "unsupported", "providerId": "gateway-auth",
               "message": "Could not connect to ACP agent."})
    );
}

/// A fake ACP agent: replies to `initialize` (id 1) with `init`, then answers one more
/// request (id 2) with `{}` and records its method as `<state>/<name>-<method>`.
#[cfg(unix)]
fn recording_acp_agent(path: &std::path::Path, init: Value, state: &std::path::Path, name: &str) {
    let reply = json!({"jsonrpc":"2.0","id":1,"result":init}).to_string();
    let state = state.to_string_lossy();
    script(
        path,
        &format!(
            r#"IFS= read -r request
printf '%s\n' '{reply}'
IFS= read -r second || exit 0
case "$second" in
  *'"authenticate"'*) : > "{state}/{name}-authenticate" ;;
  *'"logout"'*) : > "{state}/{name}-logout" ;;
esac
printf '%s\n' '{{"jsonrpc":"2.0","id":2,"result":{{}}}}'
IFS= read -r more"#
        ),
    );
}

#[cfg(unix)]
async fn wait_for_file(path: &std::path::Path) -> String {
    for _ in 0..100 {
        if let Ok(text) = std::fs::read_to_string(path) {
            return text;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{} was never written", path.display());
}

#[cfg(unix)]
#[tokio::test]
async fn acp_provider_login_and_logout_through_the_binary() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../.jait/artifacts/binary-providers-tests")
        .join(format!("acp-login-{}", uuid::Uuid::new_v4()));
    let bin = root.join("bin");
    let state = root.join("state");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::create_dir_all(&state).unwrap();
    let (bin, state) = (bin.canonicalize().unwrap(), state.canonicalize().unwrap());
    let s = state.to_string_lossy();
    // Codex: a device login that waits until it is killed; logout leaves a marker.
    script(
        &bin.join("codex"),
        &format!(
            r#"case "$1 $2" in
  "login status") exit 1 ;;
  "login --device-auth") printf 'Open https://auth.example.test/device\nEnter code ABCD-EFGH\n'; IFS= read -r never; exit 0 ;;
  "logout ") : > "{s}/codex-cli-logout"; exit 0 ;;
esac
exit 9"#
        ),
    );
    // Claude Code: a terminal login that reads a pasted code; logout leaves a marker.
    script(
        &bin.join("claude"),
        &format!(
            r#"[ "$LOGIN_FIXTURE" = "only-claude" ] && [ -z "${{JAIT_ACP_PROVIDERS+x}}" ] || exit 47
case "$1 $2" in
  "auth status") exit 1 ;;
  "auth login") printf 'Paste the authorization code:\n'; IFS= read -r code; printf '%s' "$code" > "{s}/claude-code"; exit 0 ;;
  "auth logout") : > "{s}/claude-cli-logout"; exit 0 ;;
esac
exit 9"#
        ),
    );
    let agent = |name: &str, init: Value| {
        let path = bin.join(format!("{name}-acp"));
        recording_acp_agent(&path, init, &state, name);
        path.to_string_lossy().into_owned()
    };
    let definitions = json!([
        {"id":"codex-account", "name":"Codex", "providerType":"codex",
         "command": agent("codex", json!({"protocolVersion":1,
            "authMethods":[{"id":"chat-gpt","name":"ChatGPT"}],
            "agentCapabilities":{"auth":{"logout":true}}}))},
        {"id":"claude-account", "name":"Claude Code", "providerType":"claude-code", "env":{"LOGIN_FIXTURE":"only-claude"},
         "command": agent("claude", json!({"protocolVersion":1,
            "authMethods":[{"id":"claude-login","name":"Claude login",
              "_meta":{"terminal-auth":{"command":"claude","args":["auth","login"],"label":"Claude Code"}}}]}))},
        {"id":"browser-account", "name":"Browser Agent", "providerType":"custom",
         "command": agent("browser", json!({"protocolVersion":1,
            "authMethods":[{"id":"other","name":"Other"},{"id":"chat-gpt","name":"ChatGPT"}],
            "agentCapabilities":{"auth":{"logout":true}}}))},
        {"id":"plain-account", "name":"Plain Agent", "providerType":"custom",
         "command": agent("plain", json!({"protocolVersion":1,"authMethods":[]}))},
    ]);
    let gateway = Gateway::start_with(&[
        ("JAIT_ACP_PROVIDERS", definitions.to_string()),
        ("PATH", bin.to_string_lossy().into_owned()),
    ]);
    let codex_auth = gateway.directory.join(".codex").join("auth.json");
    std::fs::create_dir_all(codex_auth.parent().unwrap()).unwrap();
    std::fs::write(&codex_auth, r#"{"OPENAI_API_KEY":"sk-test"}"#).unwrap();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let token = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username":"acp-login-owner","password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap()["access_token"]
        .as_str()
        .unwrap()
        .to_owned();
    let invite = client
        .post(format!("{}/api/auth/invitations", gateway.base))
        .bearer_auth(&token)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let other_token = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username":"acp-login-other","password":"other-pass-123","invitation":invite["invitation"]}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap()["access_token"]
        .as_str()
        .unwrap()
        .to_owned();
    let socket = |token: &str| {
        tokio_tungstenite::connect_async(format!(
            "{}/ws?token={token}",
            gateway.base.replacen("http://", "ws://", 1)
        ))
    };
    let (mut owner_socket, _) = socket(&token).await.unwrap();
    let (mut other_socket, _) = socket(&other_token).await.unwrap();
    let post = |provider: &str, operation: &str, body: Option<Value>| {
        let request = client
            .post(format!(
                "{}/api/providers/{provider}/auth/{operation}",
                gateway.base
            ))
            .bearer_auth(&token);
        let request = match body {
            Some(body) => request.json(&body),
            None => request,
        };
        async move {
            let response = request.send().await.unwrap();
            let status = response.status().as_u16();
            (status, response.json::<Value>().await.unwrap())
        }
    };
    let auth_status = |provider: &str| {
        let request = client
            .get(format!(
                "{}/api/providers/{provider}/auth/status",
                gateway.base
            ))
            .bearer_auth(&token);
        async move { request.send().await.unwrap().json::<Value>().await.unwrap() }
    };

    // Codex: device login, then logout kills it, runs the CLI, the ACP RPC and clears auth.json.
    assert_eq!(auth_status("codex-account").await["authenticated"], true);
    let (status, body) = post("codex-account", "login", None).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["status"], "started");
    assert_eq!(body["providerId"], "codex-account");
    assert_eq!(body["message"], "ChatGPT login started.");
    assert_eq!(body["verificationUri"], "https://auth.example.test/device");
    assert!(body["userCode"].as_str().is_some(), "{body}");
    let (status, body) = post("codex-account", "logout", None).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        body,
        json!({"ok":true,"status":"completed","providerId":"codex-account",
               "message":"Codex logout completed."})
    );
    assert!(state.join("codex-cli-logout").exists());
    assert!(state.join("codex-logout").exists(), "ACP logout RPC");
    assert!(!codex_auth.exists());
    assert_eq!(auth_status("codex-account").await["authenticated"], false);

    // Claude Code: the agent's terminal-auth login reads the pasted code.
    let (status, body) = post(
        "claude-account",
        "login/input",
        Some(json!({"code":"early"})),
    )
    .await;
    assert_eq!(status, 400, "no login is waiting yet: {body}");
    let (status, body) = post("claude-account", "login", None).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["status"], "started");
    assert_eq!(body["message"], "Claude Code login started.");
    assert_eq!(body["requiresCodeInput"], true, "{body}");
    assert_eq!(
        body["inputPrompt"], "Paste the authorization code",
        "{body}"
    );
    let other = client
        .post(format!(
            "{}/api/providers/claude-account/auth/login/input",
            gateway.base
        ))
        .bearer_auth(&other_token)
        .json(&json!({"code":"wrong-owner"}))
        .send()
        .await
        .unwrap();
    assert_eq!(other.status(), 400);
    assert!(!state.join("claude-code").exists());
    let (status, body) = post(
        "claude-account",
        "login/input",
        Some(json!({"code":"  pasted-code  "})),
    )
    .await;
    assert_eq!((status, body), (200, json!({"ok": true})));
    assert_eq!(
        wait_for_file(&state.join("claude-code")).await,
        "pasted-code"
    );
    // Without ACP logout support, Claude Code falls back to its CLI.
    let (status, body) = post("claude-account", "logout", None).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["message"], "Claude Code logout completed.");
    assert!(state.join("claude-cli-logout").exists());

    // A browser-style ACP method runs `authenticate` in the background.
    assert_eq!(
        auth_status("browser-account").await["authenticated"],
        Value::Null
    );
    let (status, body) = post("browser-account", "login", None).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        body,
        json!({"ok":true,"status":"started","providerId":"browser-account",
               "message":"ChatGPT login started through ACP."})
    );
    wait_for_file(&state.join("browser-authenticate")).await;
    let mut authenticated = Value::Null;
    for _ in 0..100 {
        authenticated = auth_status("browser-account").await["authenticated"].clone();
        if authenticated == true {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(authenticated, true);

    async fn next_auth_event(
        socket: &mut tokio_tungstenite::WebSocketStream<
            tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
        >,
        provider_id: Option<&str>,
        timeout: Duration,
    ) -> Option<Value> {
        use futures_util::StreamExt;
        tokio::time::timeout(timeout, async {
            while let Some(frame) = socket.next().await {
                let frame = frame.unwrap();
                if let Ok(value) = serde_json::from_slice::<Value>(&frame.into_data())
                    && value["type"] == "provider.auth.changed"
                    && provider_id.is_none_or(|id| value["payload"]["providerId"] == id)
                {
                    return Some(value);
                }
            }
            None
        })
        .await
        .ok()
        .flatten()
    }

    let event = next_auth_event(
        &mut owner_socket,
        Some("browser-account"),
        Duration::from_secs(8),
    )
    .await
    .expect("successful browser login must refresh the owner's connected clients");
    assert_eq!(event["sessionId"], "");
    assert_eq!(event["payload"], json!({"providerId":"browser-account"}));
    assert!(
        next_auth_event(&mut other_socket, None, Duration::from_millis(250))
            .await
            .is_none()
    );

    let (status, body) = post("browser-account", "logout", None).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["message"], "Browser Agent logout completed.");
    assert!(state.join("browser-logout").exists());
    let after = auth_status("browser-account").await;
    assert_eq!(
        (after["authenticated"].clone(), after["logout"].clone()),
        (json!(false), json!(false))
    );

    // An agent with no methods and no logout capability fails closed with Node's messages.
    for (operation, message) in [
        ("login", "ACP agent did not advertise a login method."),
        ("logout", "ACP agent did not advertise logout support."),
    ] {
        let (status, body) = post("plain-account", operation, None).await;
        assert_eq!(status, 501, "{body}");
        assert_eq!(
            body,
            json!({"ok":false,"status":"unsupported","providerId":"plain-account","message":message})
        );
    }
    drop(gateway);
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn builtin_provider_models_and_reset_through_the_binary() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let register = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username":"catalogue-owner","password":"owner-pass-123"}))
        .send()
        .await
        .unwrap();
    assert_eq!(register.status(), 200);
    let token = register.json::<Value>().await.unwrap()["access_token"]
        .as_str()
        .unwrap()
        .to_owned();

    let unauthenticated = client
        .get(format!("{}/api/providers/jait/models", gateway.base))
        .send()
        .await
        .unwrap();
    assert_eq!(unauthenticated.status(), 401);

    // The built-in provider needs no account and serves its static model catalogue.
    let models = client
        .get(format!("{}/api/providers/jait/models", gateway.base))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(models.status(), 200);
    let models = models.json::<Value>().await.unwrap();
    let default = models["models"]
        .as_array()
        .expect("models array")
        .iter()
        .find(|model| model["id"] == "gpt-4o")
        .unwrap_or_else(|| panic!("gpt-4o missing from {models}"));
    assert_eq!(default["isDefault"], json!(true));
    assert_eq!(models["currentBackend"], "openai");
    assert!(models.get("recentModels").is_none());

    let saved = client
        .patch(format!("{}/api/auth/settings", gateway.base))
        .bearer_auth(&token)
        .json(&json!({
            "jait_backend": "openrouter",
            "recent_models": [
                "gpt-4o-mini", "missing-model", "gpt-4o", "gpt-4.1", "gpt-4.1-mini",
                "gpt-4.1-nano", "o4-mini"
            ]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(saved.status(), 200);

    let refreshed = client
        .get(format!(
            "{}/api/providers/jait/models?refresh=true",
            gateway.base
        ))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(refreshed.status(), 200);
    assert_eq!(
        refreshed.headers()[reqwest::header::CACHE_CONTROL],
        "no-store"
    );
    let refreshed = refreshed.json::<Value>().await.unwrap();
    assert_eq!(refreshed["currentBackend"], "openrouter");
    assert_eq!(
        refreshed["recentModels"],
        json!([
            "gpt-4o-mini",
            "gpt-4o",
            "gpt-4.1",
            "gpt-4.1-mini",
            "gpt-4.1-nano"
        ])
    );
    assert_eq!(refreshed["models"], models["models"]);

    let reset = client
        .post(format!("{}/api/providers/models/reset", gateway.base))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(reset.status(), 200);
    assert_eq!(reset.json::<Value>().await.unwrap(), json!({"ok": true}));
}

/// The scope a request was filed under and the bearer token it carried.
type Seen = (String, Option<String>);

/// A local stand-in for the model catalogues the settings page probes. Each request is filed under
/// the first path segment (its "scope") with the bearer token it carried, so a test can tell which
/// configured key reached which endpoint.
#[derive(Clone, Default)]
struct Catalogue {
    seen: Arc<Mutex<Vec<Seen>>>,
}

impl Catalogue {
    fn note(&self, scope: &str, headers: &axum::http::HeaderMap) {
        let bearer = headers
            .get("authorization")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        self.seen.lock().unwrap().push((scope.to_owned(), bearer));
    }

    fn bearers(&self, scope: &str) -> Vec<Option<String>> {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .filter(|(seen, _)| seen == scope)
            .map(|(_, bearer)| bearer.clone())
            .collect()
    }
}

/// Serves `/{scope}/v1/models` (OpenAI shape), `/{scope}/api/tags` (Ollama) and the OpenCode Go
/// catalogue plus completion under `/{scope}/zen/go/v1`. A bearer of `wrong-key` is refused.
async fn serve_catalogue(catalogue: Catalogue) -> String {
    use axum::{
        Json, Router,
        extract::Path,
        http::{HeaderMap, StatusCode},
        response::{IntoResponse, Response},
        routing::{get, post},
    };
    fn listed(headers: &HeaderMap, body: Value) -> Response {
        let refused = headers
            .get("authorization")
            .and_then(|value| value.to_str().ok())
            == Some("Bearer wrong-key");
        if refused {
            StatusCode::UNAUTHORIZED.into_response()
        } else {
            Json(body).into_response()
        }
    }
    let models = Json(json!({"data": [
        {"id": "auto/coding"}, {"id": "openai/gpt-4o"}, {"id": "x/y"}, {"id": "a/b"}
    ]}));
    let openai = {
        let (catalogue, models) = (catalogue.clone(), models.0.clone());
        move |Path(scope): Path<String>, headers: HeaderMap| {
            catalogue.note(&scope, &headers);
            let models = models.clone();
            async move {
                if scope == "redirect" {
                    return (
                        StatusCode::FOUND,
                        [(axum::http::header::LOCATION, "/destination/v1/models")],
                    )
                        .into_response();
                }
                listed(&headers, models)
            }
        }
    };
    let rooted = {
        let (catalogue, models) = (catalogue.clone(), models.0.clone());
        move |headers: HeaderMap| {
            catalogue.note("root", &headers);
            let models = models.clone();
            async move { listed(&headers, models) }
        }
    };
    let ollama = {
        let catalogue = catalogue.clone();
        move |Path(scope): Path<String>, headers: HeaderMap| {
            catalogue.note(&scope, &headers);
            async move {
                listed(
                    &headers,
                    json!({"models": [{"name": "llama3:8b"}, {"name": "qwen3:4b"}]}),
                )
            }
        }
    };
    let go_models = {
        let catalogue = catalogue.clone();
        move |Path(scope): Path<String>, headers: HeaderMap| {
            catalogue.note(&format!("{scope}-catalogue"), &headers);
            async move {
                listed(
                    &headers,
                    json!({"data": [{"id": "glm-5.2"}, {"id": "kimi-k2"}]}),
                )
            }
        }
    };
    let go_completion = {
        let catalogue = catalogue.clone();
        move |Path(scope): Path<String>, headers: HeaderMap, Json(_): Json<Value>| {
            catalogue.note(&format!("{scope}-completion"), &headers);
            async move { Json(json!({"choices": [{"message": {"content": "OK"}}]})) }
        }
    };
    let router = Router::new()
        .route("/v1/models", get(rooted))
        .route("/{scope}/v1/models", get(openai))
        .route("/{scope}/api/tags", get(ollama))
        .route("/{scope}/zen/go/v1/models", get(go_models))
        .route("/{scope}/zen/go/v1/chat/completions", post(go_completion));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    base
}

/// A loopback address nothing listens on.
async fn closed_port() -> u16 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    listener.local_addr().unwrap().port()
}

async fn probe_call(
    client: &reqwest::Client,
    base: &str,
    token: Option<&str>,
    path: &str,
    body: Value,
) -> (u16, Value) {
    let mut request = client.post(format!("{base}{path}")).json(&body);
    if let Some(token) = token {
        request = request.bearer_auth(token);
    }
    let response = request.send().await.unwrap();
    let status = response.status().as_u16();
    (
        status,
        response.json::<Value>().await.unwrap_or(Value::Null),
    )
}

#[tokio::test]
async fn omniroute_probe_prefers_the_draft_then_saved_settings_then_the_gateway_config() {
    let catalogue = Catalogue::default();
    let mock = serve_catalogue(catalogue.clone()).await;
    let gateway = Gateway::start_with(&[
        ("OMNIROUTE_BASE_URL", format!("{mock}/env/v1")),
        ("OMNIROUTE_API_KEY", "env-key".into()),
    ]);
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let registered = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username": "probe-owner", "password": "owner-pass-123"}))
        .send()
        .await
        .unwrap();
    assert_eq!(registered.status(), 200);
    let token = registered.json::<Value>().await.unwrap()["access_token"]
        .as_str()
        .unwrap()
        .to_owned();
    let path = "/api/providers/omniroute/test";
    // Every response body, so the final check covers all of them and not only the last.
    let mut transcript = String::new();

    let (status, body) = probe_call(&client, &gateway.base, None, path, json!({})).await;
    assert_eq!(
        status, 401,
        "the probe sends the caller's saved keys outward"
    );
    transcript.push_str(&body.to_string());

    // Nothing in the request or the saved settings: the gateway's own configuration answers.
    let (status, body) = probe_call(&client, &gateway.base, Some(&token), path, json!({})).await;
    transcript.push_str(&body.to_string());
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["ok"], true, "{body}");
    assert_eq!(body["modelCount"], 4);
    assert_eq!(
        body["sampleModels"],
        json!(["auto/coding", "openai/gpt-4o", "x/y"])
    );
    assert_eq!(body["authenticated"], true);
    assert_eq!(body["baseUrl"], format!("{mock}/env/v1"));
    assert!(body["latencyMs"].is_u64(), "{body}");
    let env_bearer = Some("Bearer env-key".to_owned());
    assert!(catalogue.bearers("env").contains(&env_bearer));
    let env_requests = catalogue.bearers("env").len();

    // Saved settings beat the gateway configuration.
    let saved = client
        .patch(format!("{}/api/auth/settings", gateway.base))
        .bearer_auth(&token)
        .json(&json!({"api_keys": {
            "OMNIROUTE_BASE_URL": format!("{mock}/saved/v1"),
            "OMNIROUTE_API_KEY": "saved-key",
        }}))
        .send()
        .await
        .unwrap();
    assert_eq!(saved.status(), 200);
    let (status, body) = probe_call(&client, &gateway.base, Some(&token), path, json!({})).await;
    transcript.push_str(&body.to_string());
    assert_eq!((status, &body["ok"]), (200, &json!(true)), "{body}");
    assert_eq!(
        catalogue.bearers("saved"),
        [Some("Bearer saved-key".to_owned())]
    );
    assert_eq!(
        catalogue.bearers("env").len(),
        env_requests,
        "saved settings win"
    );

    // The draft in the request beats both, so a URL can be checked before it is saved.
    let draft = json!({"base_url": format!("{mock}/draft/v1"), "api_key": "draft-key"});
    let (status, body) = probe_call(&client, &gateway.base, Some(&token), path, draft).await;
    transcript.push_str(&body.to_string());
    assert_eq!((status, &body["ok"]), (200, &json!(true)), "{body}");
    assert_eq!(
        catalogue.bearers("draft"),
        [Some("Bearer draft-key".to_owned())]
    );
    assert_eq!(catalogue.bearers("saved").len(), 1, "the draft wins");

    // As in the reference, a blank draft key falls back to the saved key rather than going keyless.
    let blank = json!({"base_url": format!("{mock}/blank/v1"), "api_key": "  "});
    let (_, body) = probe_call(&client, &gateway.base, Some(&token), path, blank).await;
    transcript.push_str(&body.to_string());
    assert_eq!(body["ok"], true, "{body}");
    assert_eq!(body["authenticated"], true);
    assert_eq!(
        catalogue.bearers("blank"),
        [Some("Bearer saved-key".to_owned())]
    );

    // A rejected key is explained rather than echoed as a bare status.
    let wrong = json!({"base_url": format!("{mock}/wrong/v1"), "api_key": "wrong-key"});
    let (status, body) = probe_call(&client, &gateway.base, Some(&token), path, wrong).await;
    transcript.push_str(&body.to_string());
    assert_eq!(
        status, 200,
        "an unhealthy router is data, not an error status"
    );
    assert_eq!(body["ok"], false);
    let error = body["error"].as_str().unwrap();
    assert!(
        error.contains("401") && error.contains("keyless free tier"),
        "{error}"
    );

    // A router that is down names the next step.
    let down = json!({"base_url": format!("http://127.0.0.1:{}/v1", closed_port().await)});
    let (status, body) = probe_call(&client, &gateway.base, Some(&token), path, down).await;
    transcript.push_str(&body.to_string());
    assert_eq!(status, 200);
    assert_eq!(body["ok"], false);
    let error = body["error"].as_str().unwrap();
    assert!(
        error.starts_with("Could not reach the router — start it, or correct the base URL."),
        "{error}"
    );

    // Requests that could never reach a router are refused before any connection.
    for (draft, message) in [
        ("file:///etc/passwd", "Base URL must be an http(s) URL"),
        (
            "http://user:pass@host/v1",
            "Base URL must not contain credentials",
        ),
        ("not a url", "Not a valid URL: http://not a url"),
    ] {
        let (status, body) = probe_call(
            &client,
            &gateway.base,
            Some(&token),
            path,
            json!({"base_url": draft}),
        )
        .await;
        transcript.push_str(&body.to_string());
        assert_eq!(status, 400, "{draft}: {body}");
        assert_eq!(body, json!({"ok": false, "error": message}), "{draft}");
    }

    // No key from any source ever comes back in a response.
    for key in ["env-key", "saved-key", "draft-key", "wrong-key"] {
        assert!(!transcript.contains(key), "{key} leaked into: {transcript}");
    }
}

#[tokio::test]
async fn backend_probe_reads_each_backend_catalogue_through_the_binary() {
    let catalogue = Catalogue::default();
    let mock = serve_catalogue(catalogue.clone()).await;
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let registered = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username": "backend-owner", "password": "owner-pass-123"}))
        .send()
        .await
        .unwrap();
    assert_eq!(registered.status(), 200);
    let token = registered.json::<Value>().await.unwrap()["access_token"]
        .as_str()
        .unwrap()
        .to_owned();
    let path = "/api/providers/backend/test";
    let call = |body: Value| {
        let (client, base, token) = (client.clone(), gateway.base.clone(), token.clone());
        async move { probe_call(&client, &base, Some(&token), path, body).await }
    };

    let (status, _) = probe_call(&client, &gateway.base, None, path, json!({})).await;
    assert_eq!(status, 401);

    // The settings page sends `backend`, and an unknown or missing one is named.
    for (body, message) in [
        (json!({"backend": "nope"}), "Unknown backend type: nope"),
        (json!({}), "Unknown backend type: (empty)"),
        (json!({"backend": 7}), "Unknown backend type: (empty)"),
    ] {
        let (status, answer) = call(body.clone()).await;
        assert_eq!(status, 400, "{body}");
        assert_eq!(answer, json!({"ok": false, "error": message}), "{body}");
    }

    // An OpenAI-compatible backend: the key is sent as a bearer and the default model is checked.
    let openai = json!({
        "backend": "openai", "base_url": format!("{mock}/openai/v1"),
        "api_key": "openai-secret", "model": "x/y",
    });
    let (status, body) = call(openai).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["ok"], true, "{body}");
    assert_eq!(body["backend"], "openai");
    assert_eq!(body["baseUrl"], format!("{mock}/openai/v1"));
    assert_eq!(body["modelCount"], 4);
    assert_eq!(body["authenticated"], true);
    assert_eq!(body["modelPresent"], true);
    assert_eq!(
        catalogue.bearers("openai"),
        [Some("Bearer openai-secret".to_owned())]
    );
    assert!(!body.to_string().contains("openai-secret"));
    let absent =
        json!({"backend": "openai", "base_url": format!("{mock}/openai/v1"), "model": "gone"});
    let (_, body) = call(absent).await;
    assert_eq!(
        (body["ok"].clone(), body["modelPresent"].clone()),
        (json!(true), json!(false))
    );
    assert_eq!(body["authenticated"], false);

    // Ollama lists its models at /api/tags by name.
    let (_, body) = call(json!({"backend": "ollama", "base_url": format!("{mock}/ollama")})).await;
    assert_eq!(body["ok"], true, "{body}");
    assert_eq!(body["sampleModels"], json!(["llama3:8b", "qwen3:4b"]));
    assert_eq!(body["modelCount"], 2);

    // A bare host is given a scheme, and a vLLM root gets its /v1 suffix.
    let bare = mock.trim_start_matches("http://").to_owned();
    let (_, body) = call(json!({"backend": "vllm", "base_url": bare})).await;
    assert_eq!(body["ok"], true, "{body}");
    assert_eq!(body["baseUrl"], format!("{mock}/v1"));

    // A wrong key and a missing catalogue each say what to fix.
    let (_, body) = call(json!({"backend": "openai", "base_url": format!("{mock}/wrong/v1"), "api_key": "wrong-key"})).await;
    assert_eq!(body["ok"], false);
    assert_eq!(
        body["error"],
        "The endpoint answered with an auth error — the API key was rejected or missing."
    );
    let (_, body) = call(json!({"backend": "openai", "base_url": format!("{mock}/nowhere")})).await;
    assert_eq!(body["ok"], false);
    let error = body["error"].as_str().unwrap();
    assert!(
        error.contains(&format!("HTTP 404 for {mock}/nowhere/models")),
        "{error}"
    );
    assert!(error.contains("usually serve it under /v1"), "{error}");
    let down = format!("http://127.0.0.1:{}/v1", closed_port().await);
    let (status, body) = call(json!({"backend": "openai", "base_url": down})).await;
    assert_eq!(status, 200);
    assert!(
        body["error"]
            .as_str()
            .unwrap()
            .starts_with("Could not reach the service."),
        "{body}"
    );

    // Requests that could never reach a service are refused before any connection.
    let (status, body) = call(json!({"backend": "openai", "base_url": "file:///etc/passwd"})).await;
    assert_eq!(status, 400);
    assert_eq!(
        body,
        json!({"ok": false, "error": "Base URL must be an http(s) URL"})
    );

    // OpenCode Go needs a key, and the key is proven by a real completion, not the public catalogue.
    let go = format!("{mock}/go/zen/go/v1");
    let (status, body) = call(json!({"backend": "opencode-go", "base_url": go})).await;
    assert_eq!(status, 400);
    assert_eq!(
        body,
        json!({"ok": false, "error": "Enter your OpenCode Go API key before testing."})
    );
    assert!(
        catalogue.bearers("go-catalogue").is_empty(),
        "no request without a key"
    );
    let (status, body) =
        call(json!({"backend": "opencode-go", "base_url": go, "api_key": "go-key"})).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["ok"], true, "{body}");
    assert_eq!(body["authenticated"], true);
    assert_eq!(body["modelCount"], 2);
    assert_eq!(
        catalogue.bearers("go-catalogue"),
        [Some("Bearer go-key".to_owned())]
    );
    assert_eq!(
        catalogue.bearers("go-completion"),
        [Some("Bearer go-key".to_owned())]
    );
    assert!(!body.to_string().contains("go-key"));
    let missing =
        json!({"backend": "opencode-go", "base_url": go, "api_key": "go-key", "model": "nope"});
    let (_, body) = call(missing).await;
    assert_eq!(
        body,
        json!({"ok": false, "error": "OpenCode Go does not offer model \"nope\"."})
    );
    assert_eq!(
        catalogue.bearers("go-completion").len(),
        1,
        "a model the service does not offer costs no completion"
    );
}

#[tokio::test]
async fn jait_models_include_the_authenticated_users_configured_instance() {
    let catalogue = Catalogue::default();
    let mock = serve_catalogue(catalogue.clone()).await;
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let registered = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username":"catalogue-owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap();
    assert_eq!(registered.status(), 200);
    let token = registered.json::<Value>().await.unwrap()["access_token"]
        .as_str()
        .unwrap()
        .to_owned();
    let instances = json!([
        { "id":"smoke", "type":"openai", "name":"Local model", "baseUrl":format!("{mock}/openai/v1"), "apiKey":"catalogue-secret", "model":"x/y" },
        { "id":"redirect", "type":"openai", "name":"Redirecting model", "baseUrl":format!("{mock}/redirect/v1"), "apiKey":"redirect-secret" }
    ]).to_string();
    let saved = client
        .patch(format!("{}/api/auth/settings", gateway.base))
        .bearer_auth(&token)
        .json(&json!({"api_keys":{"JAIT_BACKEND_INSTANCES":instances}}))
        .send()
        .await
        .unwrap();
    assert_eq!(saved.status(), 200);
    let response = client
        .get(format!("{}/api/providers/jait/models", gateway.base))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(
        response.headers()[reqwest::header::CACHE_CONTROL],
        "no-store"
    );
    let body = response.json::<Value>().await.unwrap();
    let ids: Vec<&str> = body["models"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|m| m["id"].as_str())
        .collect();
    assert!(
        ids.contains(&"jait://openai/smoke/x%2Fy"),
        "configured model missing; actual ids: {ids:?}"
    );
    assert!(!body.to_string().contains("catalogue-secret"));
    assert!(!body.to_string().contains("redirect-secret"));
    assert_eq!(
        catalogue.bearers("redirect"),
        vec![Some("Bearer redirect-secret".to_owned())]
    );
    assert!(
        catalogue.bearers("destination").is_empty(),
        "catalogue redirects must not be followed"
    );
    assert!(
        catalogue
            .bearers("openai")
            .contains(&Some("Bearer catalogue-secret".to_owned()))
    );

    let invitation = client
        .post(format!("{}/api/auth/invitations", gateway.base))
        .bearer_auth(&token)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(invitation.status(), 200);
    let invitation = invitation.json::<Value>().await.unwrap()["invitation"].clone();
    let other = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username":"catalogue-other", "password":"owner-pass-123", "invitation":invitation}))
        .send()
        .await
        .unwrap();
    assert_eq!(other.status(), 200);
    let other_token = other.json::<Value>().await.unwrap()["access_token"]
        .as_str()
        .unwrap()
        .to_owned();
    let other_models = client
        .get(format!("{}/api/providers/jait/models", gateway.base))
        .bearer_auth(other_token)
        .send()
        .await
        .unwrap();
    assert_eq!(other_models.status(), 200);
    let other_body = other_models.json::<Value>().await.unwrap();
    assert!(
        !other_body.to_string().contains("jait://openai/smoke/x%2Fy"),
        "another user must not see the owner's configured instance"
    );
    assert!(!other_body.to_string().contains("catalogue-secret"));
}

#[cfg(target_os = "linux")]
async fn serve_ollama_cloud_proxy() -> (String, Arc<Mutex<Vec<String>>>) {
    use axum::{body::Body, http::StatusCode};
    use hyper::{Request, Response, body::Incoming, server::conn::http1, service::service_fn};
    use hyper_util::rt::TokioIo;
    use std::convert::Infallible;
    use tokio::io::AsyncWriteExt;
    use tokio_rustls::{
        TlsAcceptor,
        rustls::{
            ServerConfig,
            pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
        },
    };

    let identity = include_bytes!("fixtures/ollama-tls/server.pem");
    let chain = CertificateDer::pem_slice_iter(identity)
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    let key = PrivateKeyDer::from_pem_slice(identity).unwrap();
    let tls = TlsAcceptor::from(Arc::new(
        ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(chain, key)
            .unwrap(),
    ));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy_url = format!("http://{}", listener.local_addr().unwrap());
    let paths = Arc::new(Mutex::new(Vec::new()));
    let observed = Arc::clone(&paths);
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let tls = tls.clone();
            let observed = Arc::clone(&observed);
            let proxy = service_fn(move |mut request: Request<Incoming>| {
                let tls = tls.clone();
                let observed = Arc::clone(&observed);
                async move {
                    if request.method() != reqwest::Method::CONNECT
                        || request.uri().authority().map(|value| value.as_str())
                            != Some("ollama.com:443")
                    {
                        return Ok::<_, Infallible>(
                            Response::builder().status(403).body(Body::empty()).unwrap(),
                        );
                    }
                    let upgrade = hyper::upgrade::on(&mut request);
                    tokio::spawn(async move {
                        let Ok(upgraded) = upgrade.await else { return };
                        let Ok(mut stream) = tls.accept(TokioIo::new(upgraded)).await else {
                            return;
                        };
                        let fixture = service_fn(move |request: Request<Incoming>| {
                            let path = request.uri().path();
                            observed.lock().unwrap().push(path.to_owned());
                            let header = |name| {
                                request
                                    .headers()
                                    .get(name)
                                    .and_then(|value| value.to_str().ok())
                            };
                            let (status, body) = match (
                                request.method().as_str(),
                                path,
                                header("authorization"),
                                header("cookie"),
                            ) {
                                ("GET", "/api/usage", Some("Bearer accepted"), None) => (
                                    StatusCode::OK,
                                    r#"{"limits":{"session":{"usage":0.1,"models":[]}}}"#,
                                ),
                                ("GET", "/api/usage", Some("Bearer malformed"), None) => {
                                    (StatusCode::OK, r#"{"limits":{}}"#)
                                }
                                ("GET", "/api/usage", Some("Bearer rejected"), None) => {
                                    (StatusCode::FORBIDDEN, "")
                                }
                                ("GET", "/settings", None, Some("__Secure-session=valid")) => (
                                    StatusCode::OK,
                                    concat!(
                                        "<div data-usage-meter><div data-usage-track aria-label='Session usage: 20%'></div></div>",
                                        "<div data-usage-meter><div data-usage-track aria-label='Weekly usage: 35%'></div></div>",
                                    ),
                                ),
                                ("GET", "/api/usage", Some("Bearer redirected"), None)
                                | ("GET", "/settings", None, Some("__Secure-session=expired")) => {
                                    (StatusCode::SEE_OTHER, "")
                                }
                                _ => (StatusCode::BAD_REQUEST, "unexpected fixture request"),
                            };
                            let mut response = Response::builder().status(status);
                            if status.is_redirection() {
                                response = response.header("location", "/unexpected-redirect");
                            }
                            std::future::ready(Ok::<_, Infallible>(
                                response.body(Body::from(body)).unwrap(),
                            ))
                        });
                        let _ = http1::Builder::new()
                            .serve_connection(TokioIo::new(&mut stream), fixture)
                            .await;
                        let _ = stream.shutdown().await;
                    });
                    Ok(Response::new(Body::empty()))
                }
            });
            tokio::spawn(async move {
                let _ = http1::Builder::new()
                    .serve_connection(TokioIo::new(stream), proxy)
                    .with_upgrades()
                    .await;
            });
        }
    });
    (proxy_url, paths)
}

// Reqwest's platform verifier reads SSL_CERT_FILE on Linux. Keep other system
// trust stores untouched and send all child HTTPS traffic to the loopback fixture.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn ollama_cloud_credentials_are_verified_before_saving_through_the_binary() {
    let (proxy_url, paths) = serve_ollama_cloud_proxy().await;
    let gateway = Gateway::start_with(&[
        ("HTTPS_PROXY", proxy_url),
        (
            "SSL_CERT_FILE",
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/fixtures/ollama-tls/ca.pem"
            )
            .into(),
        ),
    ]);
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let owner = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let token = owner["access_token"].as_str().unwrap();
    let save = |kind, body: Value| {
        client
            .post(format!("{}/api/provider-usage/ollama/{kind}", gateway.base))
            .bearer_auth(token)
            .json(&body)
            .send()
    };
    let saved_keys = || async {
        client
            .get(format!("{}/api/auth/settings", gateway.base))
            .bearer_auth(token)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()["api_keys"]
            .clone()
    };
    for (kind, body) in [
        ("api-key", json!({"apiKey":" accepted "})),
        ("session", json!({"session":"valid"})),
    ] {
        let response = save(kind, body).await.unwrap();
        let status = response.status();
        let body = response.json::<Value>().await.unwrap();
        assert_eq!(status, 200, "{kind}: {body}");
        assert_eq!(body, json!({"ok": true}));
    }
    let expected = json!({"OLLAMA_API_KEY":"accepted", "OLLAMA_SESSION_COOKIE":"valid"});
    assert_eq!(saved_keys().await, expected);

    for api_key in ["malformed", "rejected", "redirected"] {
        let response = save("api-key", json!({"apiKey":api_key})).await.unwrap();
        assert_eq!(response.status(), 400, "{api_key}");
        assert_eq!(
            response.json::<Value>().await.unwrap(),
            json!({"error":"Could not retrieve usage with this key. Check the key and connection, then try again. Your saved key has not changed."})
        );
        assert_eq!(saved_keys().await, expected);
    }
    let response = save("session", json!({"session":"expired"})).await.unwrap();
    assert_eq!(response.status(), 400);
    assert_eq!(saved_keys().await, expected);
    assert_eq!(
        *paths.lock().unwrap(),
        [
            "/api/usage",
            "/settings",
            "/api/usage",
            "/api/usage",
            "/api/usage",
            "/settings"
        ]
    );
}

#[tokio::test]
async fn ollama_credentials_require_a_successful_cloud_check_through_the_binary() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    let proxy = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy_url = format!("http://{}", proxy.local_addr().unwrap());
    let gateway = Gateway::start_with(&[("HTTPS_PROXY", proxy_url)]);
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let owner = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let token = owner["access_token"].as_str().unwrap();
    let fixture = "offline-verification-fixture";
    for (route, body) in [
        ("session", json!({"session": fixture})),
        ("api-key", json!({"apiKey": fixture})),
    ] {
        let verify_upstream = async {
            let (stream, _) = proxy.accept().await.unwrap();
            let mut stream = BufReader::new(stream);
            let mut line = String::new();
            stream.read_line(&mut line).await.unwrap();
            assert_eq!(line.trim_end(), "CONNECT ollama.com:443 HTTP/1.1");
            loop {
                line.clear();
                let size = stream.read_line(&mut line).await.unwrap();
                assert!(size > 0);
                assert!(!line.contains(fixture));
                if line == "\r\n" {
                    break;
                }
            }
            stream
                .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n")
                .await
                .unwrap();
        };
        let response = client
            .post(format!(
                "{}/api/provider-usage/ollama/{route}",
                gateway.base
            ))
            .bearer_auth(token)
            .json(&body)
            .send();
        let (response, ()) = tokio::time::timeout(Duration::from_secs(15), async {
            tokio::join!(response, verify_upstream)
        })
        .await
        .unwrap();
        let response = response.unwrap();
        assert_eq!(response.status(), 400);
        assert!(!response.text().await.unwrap().contains(fixture));
    }
}

/// The OpenCode login terminal is served by the composed binary on one path that
/// accepts GET (poll), POST (keystrokes or resize) and DELETE (close).
///
/// A live terminal can only exist after a successful provider login start, which
/// needs the provider CLI on the host, so this test drives the reachable states:
/// unauthenticated refusal, a missing or foreign terminal, and a wrong method.
/// The PTY itself is unit-tested in `providers::login_terminal`.
#[tokio::test]
async fn login_terminal_routes_through_the_binary() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let register = |username: &'static str, invitation: Option<Value>| {
        let client = client.clone();
        let target = format!("{}/api/auth/register", gateway.base);
        async move {
            let mut body = json!({"username": username, "password": "owner-pass-123"});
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
    let owner = register("login-owner", None).await;
    let invite = client
        .post(format!("{}/api/auth/invitations", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let other = register("login-other", Some(invite["invitation"].clone())).await;

    let target = format!(
        "{}/api/providers/opencode/auth/login/terminal/login-opencode-1",
        gateway.base
    );
    use reqwest::Method as M;
    let missing =
        json!({"error": "OpenCode login is no longer available. Start a new login to try again."});

    // No token: refused before the terminal is resolved, for every method.
    for method in [M::GET, M::POST, M::DELETE] {
        let response = client
            .request(method.clone(), &target)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 401, "{method} without a token");
    }

    // Unknown terminal, and a terminal that belongs to somebody else, are one
    // answer: the request never reveals whether the id exists.
    for token in [&owner, &other] {
        for (method, body) in [
            (M::GET, None),
            (M::POST, Some(json!({"data": "x"}))),
            (M::DELETE, None),
        ] {
            let mut request = client.request(method.clone(), &target).bearer_auth(token);
            if let Some(body) = body {
                request = request.json(&body);
            }
            let response = request.send().await.unwrap();
            assert_eq!(response.status(), 404, "{method} on a missing terminal");
            assert_eq!(
                response
                    .headers()
                    .get(reqwest::header::CACHE_CONTROL)
                    .and_then(|value| value.to_str().ok()),
                Some("no-store"),
                "{method} must not be cached"
            );
            assert_eq!(
                response.json::<Value>().await.unwrap(),
                missing,
                "{method} on a missing terminal"
            );
        }
    }

    // Only GET, POST and DELETE are mounted on this path.
    let response = client
        .request(M::PUT, &target)
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 405);
}

#[cfg(unix)]
#[tokio::test]
async fn acp_models_are_discovered_without_a_prompt_or_a_tool_grant() {
    // The provider observes only its own configured environment. It rejects
    // discovery with terminal or filesystem capabilities or a real tool server.
    let agent = r#"
import json, os, sys
from pathlib import Path
assert os.environ.get('MODEL_FIXTURE') == 'only-this-agent'
assert 'JAIT_ACP_PROVIDERS' not in os.environ
root = Path.home()
for line in sys.stdin:
    req = json.loads(line)
    method = req['method']
    p = req['params']
    with (root / 'catalogue.log').open('a') as log:
        print(method, file=log)
    if method == 'initialize':
        c = p['clientCapabilities']
        assert not c.get('terminal') and not any(c.get('fs', {}).values())
        result = {'protocolVersion':1, 'agentCapabilities':{'sessionCapabilities':{'close':{}}}}
    elif method == 'session/new':
        assert not p.get('mcpServers')
        choice = {'id':'vendor.model','type':'select','category':'model','currentValue':'a',
                  'options':[{'name':'group','options':[{'value':'a','name':' A '}, {'value':'  '}, {'value':'b','name':'','description':' B model '}]}]}
        effort = {'id':'depth','category':'thought_level','type':'select','options':[{'value':'low'}]}
        result = {'sessionId':'discovery', 'configOptions':[choice, effort]}
        if (root / 'empty-once').exists():
            (root / 'empty-once').unlink()
            result = {'sessionId':'discovery'}
    elif method == 'session/set_config_option':
        assert p['sessionId']=='discovery' and p['configId']=='vendor.model' and p['value']=='b'
        choice['currentValue'] = 'b'
        effort['options'] = [{'options':[{'value':'high','description':' Deeper '}]}]
        result = {'configOptions':[choice,effort]}
    elif method == 'session/close':
        assert p['sessionId']=='discovery'
        result = {}
    else:
        raise AssertionError('no prompt or tools allowed')
    print(json.dumps({'jsonrpc':'2.0','id':req['id'],'result':result}),flush=True)
"#;
    let gateway = Gateway::start_with(&[("JAIT_ACP_PROVIDERS", json!([
        {"id":"catalogue","auth":false,"command":"/usr/bin/python3","args":["-c", agent],"env":{"MODEL_FIXTURE":"only-this-agent"}},
        {"id":"other","command":"/bin/false","env":{"PRIVATE_MARKER":"other-agent-only"}}
    ]).to_string())]);
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(45))
        .build()
        .unwrap();
    let url = format!("{}/api/providers/catalogue/models", gateway.base);
    assert_eq!(client.get(&url).send().await.unwrap().status(), 401);
    assert!(!gateway.directory.join("catalogue.log").exists());
    let owner: Value = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username":"catalogue-owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let token = owner["access_token"].as_str().unwrap();
    let get = || async {
        client
            .get(&url)
            .bearer_auth(token)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()
    };
    let listing: Value = client
        .get(format!("{}/api/providers?fresh=1", gateway.base))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let catalogue = listing["providers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == "catalogue")
        .unwrap();
    assert_eq!(catalogue["available"], true);
    assert_eq!(catalogue["installed"], true);
    assert_eq!(catalogue["recentReplies"], 0);
    assert!(!listing.to_string().contains("only-this-agent"));
    assert!(!listing.to_string().contains("other-agent-only"));
    assert!(!gateway.directory.join("catalogue.log").exists());
    std::fs::write(gateway.directory.join("empty-once"), b"").unwrap();
    assert_eq!(get().await, json!({"models":[]}));
    let expected = json!({"models":[
        {"id":"a","name":"A","isDefault":true,"reasoningEffortSupported":true,"supportedReasoningEfforts":[{"reasoningEffort":"low"}]},
        {"id":"b","name":"b","description":"B model","isDefault":false,"reasoningEffortSupported":true,"supportedReasoningEfforts":[{"reasoningEffort":"high","description":"Deeper"}]}
    ]});
    let (a, b) = tokio::join!(get(), get());
    assert_eq!(a, expected);
    assert_eq!(b, expected);
    let log = || std::fs::read_to_string(gateway.directory.join("catalogue.log")).unwrap();
    let first = "initialize\nsession/new\nsession/close\n";
    let probe = "initialize\nsession/new\nsession/set_config_option\nsession/close\n";
    assert_eq!(log(), format!("{first}{probe}"));
    client
        .post(format!("{}/api/providers/models/reset", gateway.base))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    assert_eq!(get().await, expected);
    assert_eq!(log(), format!("{first}{probe}{probe}"));
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn owned_acp_account_binds_only_its_original_home_or_refuses_to_launch() {
    // This fixture fails if an account ever falls back to the gateway process
    // environment. Deliberately do not put credentials in the test command.
    let fixture = r#"
import json, os, sys
from pathlib import Path
assert str(Path.home()) == '/home/agent' and os.getcwd() == '/work'
assert os.environ.get('FIXTURE_ACCOUNT_ENV') == 'owner-only'
assert 'JWT_SECRET' not in os.environ and 'JAIT_ACP_PROVIDERS' not in os.environ
for line in sys.stdin:
    req=json.loads(line)
    if req['method']=='initialize':
        reply={'protocolVersion':1}
    elif req['method']=='session/new':
        assert req['params']['cwd']=='/work'
        Path.home().joinpath('opened').write_text('private')
        reply={'sessionId':'probe','configOptions':[{'id':'model','type':'select','category':'model','currentValue':'demo','options':[{'value':'demo','name':'Demo'}]}]}
    else:
        raise AssertionError('unexpected request')
    print(json.dumps({'jsonrpc':'2.0','id':req['id'],'result':reply}),flush=True)
"#;
    let gateway=Gateway::start_with(&[("JAIT_ACP_PROVIDERS",json!([{"id":"bound","command":"/usr/bin/python3","args":["-c",fixture],"env":{"FIXTURE_ACCOUNT_ENV":"owner-only"}}]).to_string())]);
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let token = http
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username":"bound-user","password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap()["access_token"]
        .as_str()
        .unwrap()
        .to_owned();
    let create = http
        .post(format!("{}/api/provider-accounts", gateway.base))
        .bearer_auth(&token)
        .json(&json!({"providerType":"bound","label":"Mine"}))
        .send()
        .await
        .unwrap();
    let status = create.status();
    let body = create.json::<Value>().await.unwrap();
    assert_eq!(status, 201, "{body}");
    let account = body["account"]["id"].as_str().unwrap();
    let home = gateway.directory.join("provider-accounts").join(account);
    assert!(home.is_dir());
    let list = http
        .get(format!("{}/api/providers?fresh=1", gateway.base))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let row = list["providers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == account)
        .unwrap();
    assert_eq!(row["nodeId"], "gateway");
    assert!(!list.to_string().contains("owner-only"));
    let models = || {
        http.get(format!("{}/api/providers/{account}/models", gateway.base))
            .bearer_auth(&token)
            .send()
    };
    let response = models().await.unwrap();
    let supports_namespace = std::process::Command::new("/usr/bin/bwrap")
        .args([
            "--unshare-user",
            "--unshare-pid",
            "--ro-bind",
            "/usr",
            "/usr",
            "--ro-bind-try",
            "/lib",
            "/lib",
            "--ro-bind-try",
            "/lib64",
            "/lib64",
            "--",
            "/usr/bin/true",
        ])
        .output()
        .is_ok_and(|output| output.status.success());
    if supports_namespace {
        assert_eq!(row["available"], true, "{row}");
        assert_eq!(response.status(), 200);
        assert_eq!(
            response.json::<Value>().await.unwrap()["models"][0]["id"],
            "demo"
        );
        assert_eq!(
            std::fs::read_to_string(home.join("opened")).unwrap(),
            "private"
        );
    } else {
        assert_eq!(row["available"], false, "{row}");
        assert_eq!(response.status(), 502);
        assert!(!home.join("opened").exists());
    }
    assert!(!gateway.directory.join("opened").exists());
    // Even cached models must be fenced on directory substitution. Restore the
    // fixture before exercising the normal account delete path.
    let saved = home.with_extension("saved");
    std::fs::rename(&home, &saved).unwrap();
    std::fs::create_dir(&home).unwrap();
    assert_eq!(models().await.unwrap().status(), 502);
    assert!(!home.join("opened").exists());
    std::fs::remove_dir(&home).unwrap();
    std::fs::rename(saved, &home).unwrap();
    let removed = http
        .delete(format!("{}/api/provider-accounts/{account}", gateway.base))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert!(
        removed.status().is_success(),
        "{}",
        removed.text().await.unwrap()
    );
    assert!(!home.exists());
    assert_eq!(models().await.unwrap().status(), 404);
}
