//! End-to-end binary verification of startup/maintenance background services
//! (`pluginBootstrap`, `graphifyBootstrap`, `sandboxMaintenance`, `mcpConfiguredConnections`)
//! and owner-scoped session WS frames (`chat.deleted`, `message.delta`, `tool.call`).
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::{
    net::TcpListener,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::net::TcpStream;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async, tungstenite::Message};

#[path = "boot/external_mcp.rs"]
mod external_mcp;

#[path = "boot/private_turns.rs"]
mod private_turns;

#[path = "boot/utcp.rs"]
mod utcp;

type WsStream = WebSocketStream<MaybeTlsStream<TcpStream>>;

fn reserve_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn scratch_dir(prefix: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../.jait/artifacts/disposable")
        .join(format!("{prefix}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.canonicalize().unwrap()
}

#[tokio::test]
async fn binary_startup_requires_an_absolute_rust_database_path() {
    let directory = scratch_dir("boot-database-path");
    let legacy_database = directory.join("legacy.sqlite");
    let legacy_state = directory.join("legacy-state");
    let relative_database = "relative/gateway.sqlite";
    for (explicit, expected) in [
        (None, "JAIT_RUST_DB"),
        (
            Some(relative_database),
            "JAIT_RUST_DB must be an absolute path",
        ),
    ] {
        let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_jait-gateway"));
        command
            .current_dir(&directory)
            .env_clear()
            .env("JAIT_RUST_APPLICATION", "1")
            .env("JAIT_RUST_PORT", "0")
            .env("JAIT_RUST_PROJECT_ROOT", &directory)
            .env("JWT_SECRET", "boot-database-path-fixture-secret")
            .env("JAIT_DB_PATH", &legacy_database)
            .env("JAIT_STATE_DIR", &legacy_state)
            .kill_on_drop(true);
        if let Some(path) = explicit {
            command.env("JAIT_RUST_DB", path);
        }
        let output = tokio::time::timeout(Duration::from_secs(10), command.output())
            .await
            .expect("invalid database configuration did not stop gateway startup")
            .expect("spawn jait-gateway");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{stderr}");
        let diagnostic = stderr
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .find(|diagnostic| diagnostic["event"] == "gateway.error")
            .unwrap_or_else(|| panic!("missing startup error: {stderr}"));
        assert_eq!(diagnostic["error"], expected);
        assert!(!std::fs::exists(&legacy_database).unwrap());
        assert!(!std::fs::exists(legacy_state.join("data/jait.db")).unwrap());
        assert!(!std::fs::exists(directory.join(relative_database)).unwrap());
    }
    std::fs::remove_dir_all(directory).unwrap();
}

struct Gateway {
    child: Child,
    base: String,
    directory: PathBuf,
    state_dir: PathBuf,
}

impl Gateway {
    async fn spawn_in(directory: PathBuf, state_dir: PathBuf, extra_env: &[(&str, &str)]) -> Self {
        Self::spawn_with_stderr(directory, state_dir, extra_env, Stdio::inherit()).await
    }

    async fn spawn_with_stderr(
        directory: PathBuf,
        state_dir: PathBuf,
        extra_env: &[(&str, &str)],
        stderr: Stdio,
    ) -> Self {
        let port = reserve_port();
        let base = format!("http://127.0.0.1:{port}");
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_jait-gateway"));
        cmd.env_clear()
            .env("HOME", &directory)
            .env("JAIT_STATE_DIR", &state_dir)
            .env("JAIT_RUST_APPLICATION", "1")
            .env("JAIT_RUST_PORT", port.to_string())
            .env("JWT_SECRET", "boot-services-test-secret-0123456789")
            .env("JAIT_RUST_DB", state_dir.join("gateway.sqlite"))
            .env("JAIT_RUST_PROJECT_ROOT", &directory)
            .stdout(Stdio::null())
            .stderr(stderr);
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        let mut child = cmd.spawn().expect("spawn jait-gateway");
        let deadline = Instant::now() + Duration::from_secs(15);
        let client = reqwest::Client::builder()
            .timeout(Duration::from_millis(500))
            .build()
            .unwrap();
        while Instant::now() < deadline {
            if let Some(status) = child.try_wait().unwrap() {
                panic!("jait-gateway exited early with {status}");
            }
            if client
                .get(format!("{base}/health"))
                .send()
                .await
                .is_ok_and(|res| res.status().is_success())
            {
                return Self {
                    child,
                    base,
                    directory,
                    state_dir,
                };
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let _ = child.kill();
        let _ = child.wait();
        panic!("jait-gateway failed to become healthy within 15s");
    }
}

impl Drop for Gateway {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

async fn ws_connect(base: &str, token: &str) -> WsStream {
    let ws_base = base.replacen("http://", "ws://", 1);
    let (stream, _) = connect_async(format!("{ws_base}/ws?token={token}"))
        .await
        .unwrap();
    stream
}

async fn ws_send(stream: &mut WsStream, value: Value) {
    stream
        .send(Message::Text(value.to_string().into()))
        .await
        .unwrap();
}

async fn ws_recv_json(stream: &mut WsStream) -> Value {
    tokio::time::timeout(Duration::from_secs(10), async {
        while let Some(msg) = stream.next().await {
            if let Ok(Message::Text(text)) = msg {
                return serde_json::from_str::<Value>(&text).unwrap();
            }
        }
        panic!("websocket closed before message");
    })
    .await
    .expect("timed out waiting for ws json")
}

async fn ws_wait_type(stream: &mut WsStream, expected: &str) -> Value {
    let mut seen = Vec::new();
    let res = tokio::time::timeout(Duration::from_secs(10), async {
        while let Some(msg) = stream.next().await {
            if let Ok(Message::Text(text)) = msg {
                let parsed = serde_json::from_str::<Value>(&text).unwrap();
                if parsed["type"].as_str() == Some(expected) {
                    return parsed;
                }
                seen.push(parsed);
            }
        }
        panic!("websocket closed before {expected}; seen={seen:?}");
    })
    .await;
    res.unwrap_or_else(|_| panic!("timed out waiting for ws frame type {expected}; seen={seen:?}"))
}

async fn register_owner_and_foreign(http: &reqwest::Client, base: &str) -> (String, String) {
    let owner: Value = http
        .post(format!("{base}/api/auth/register"))
        .json(&json!({"username": "boot-owner", "password": "StrongPass123!"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let owner_token = owner["access_token"].as_str().unwrap().to_owned();

    let inv: Value = http
        .post(format!("{base}/api/auth/invitations"))
        .bearer_auth(&owner_token)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let foreign: Value = http
        .post(format!("{base}/api/auth/register"))
        .json(&json!({
            "username": "boot-foreign",
            "password": "StrongPass123!",
            "invitation": inv["invitation"]
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let foreign_token = foreign["access_token"].as_str().unwrap().to_owned();
    (owner_token, foreign_token)
}

#[tokio::test(flavor = "multi_thread")]
async fn boot_services_plugins_graphify_sandbox_and_mcp_run_through_the_binary() {
    let dir = scratch_dir("boot-services");
    let state_dir = dir.join(".jait");
    std::fs::create_dir_all(&state_dir).unwrap();

    // 1. Seed a valid plugin manifest under <state_dir>/extensions/boot-ext/jait.plugin.json.
    let ext_dir = state_dir.join("extensions/boot-ext");
    std::fs::create_dir_all(&ext_dir).unwrap();
    std::fs::write(
        ext_dir.join("jait.plugin.json"),
        serde_json::to_vec(&json!({
            "id": "boot-ext",
            "displayName": "Boot Extension",
            "version": "1.0.0",
            "main": "index.js"
        }))
        .unwrap(),
    )
    .unwrap();

    std::fs::write(ext_dir.join("index.js"), "export default {};\n").unwrap();

    // 2. Seed an executable stub for JAIT_GRAPHIFY_COMMAND printing pinned version.
    let script = include_bytes!("fixtures/offline-commands/graphify");
    let graphify_stub = if let Some(path) = std::env::var_os("JAIT_TEST_GRAPHIFY") {
        let path = PathBuf::from(path);
        assert_eq!(
            path,
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/offline-commands/graphify")
        );
        assert_eq!(std::fs::read(&path).unwrap(), script.as_slice());
        path
    } else {
        let path = dir.join("fake-graphify.sh");
        std::fs::write(&path, script).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        path
    };

    // 3. Seed an expired sandbox directory and an active (fresh) sandbox directory.
    let stale_sandbox = state_dir.join("sandboxes/stale-sandbox");
    let keep_sandbox = state_dir.join("sandboxes/keep-sandbox");
    std::fs::create_dir_all(&stale_sandbox).unwrap();
    std::fs::create_dir_all(&keep_sandbox).unwrap();
    std::fs::write(stale_sandbox.join(".expired"), b"1").unwrap();
    std::fs::write(keep_sandbox.join("active.txt"), b"keep").unwrap();

    // 4. Start a local mock HTTP JSON-RPC MCP server and write <state_dir>/mcp-servers.json.
    let mcp_methods: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let mcp_log = mcp_methods.clone();
    let disabled_hits = Arc::new(AtomicUsize::new(0));
    let disabled_hits_route = disabled_hits.clone();
    let mcp_app = axum::Router::new()
        .route(
            "/mcp",
            axum::routing::post(move |axum::Json(body): axum::Json<Value>| {
                let mcp_log = mcp_log.clone();
                async move {
                    let method = body["method"].as_str().unwrap_or("").to_owned();
                    mcp_log.lock().unwrap().push(method.clone());
                    external_mcp::reply(&body, false)
                }
            }),
        )
        .route(
            "/disabled-mcp",
            axum::routing::post(move || {
                disabled_hits_route.fetch_add(1, Ordering::SeqCst);
                async { axum::Json(json!({ "jsonrpc": "2.0", "id": 1, "result": {} })) }
            }),
        );
    let mcp_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mcp_addr = mcp_listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(mcp_listener, mcp_app).await.unwrap() });

    std::fs::write(
        state_dir.join("mcp-servers.json"),
        serde_json::to_vec(&json!({
            "servers": [
                {
                    "id": "boot-mcp",
                    "name": "Boot MCP",
                    "transport": "http",
                    "url": format!("http://{mcp_addr}/mcp")
                },
                {
                    "id": "disabled-mcp",
                    "name": "Disabled MCP",
                    "transport": "http",
                    "enabled": false,
                    "url": format!("http://{mcp_addr}/disabled-mcp")
                }
            ]
        }))
        .unwrap(),
    )
    .unwrap();

    // A group-writable file is intentionally rejected even with a permissive umask.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(
            state_dir.join("mcp-servers.json"),
            std::fs::Permissions::from_mode(0o600),
        )
        .unwrap();
    }
    let graphify_str = graphify_stub.to_string_lossy().into_owned();
    let gw = Gateway::spawn_in(
        dir,
        state_dir,
        &[
            ("JAIT_GRAPHIFY_COMMAND", &graphify_str),
            ("JAIT_SANDBOX_MAINTENANCE_INTERVAL_MS", "100"),
            ("JAIT_SANDBOX_MAX_AGE_SECS", "3600"),
        ],
    )
    .await;

    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let (owner_token, _foreign_token) = register_owner_and_foreign(&http, &gw.base).await;

    // Poll up to 5s for all 4 background services to finish their boot/maintenance work.
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut plugin_found = false;
    let mut graphify_ready = false;
    let mut sandbox_swept = false;
    let mut mcp_connected = false;
    while Instant::now() < deadline {
        if !plugin_found {
            let res: Value = http
                .get(format!("{}/api/plugins", gw.base))
                .bearer_auth(&owner_token)
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json()
                .await
                .unwrap();
            if res
                .as_array()
                .is_some_and(|arr| arr.iter().any(|p| p["id"] == "boot-ext"))
            {
                plugin_found = true;
            }
        }
        if !graphify_ready
            && let Ok(bytes) = std::fs::read(gw.state_dir.join("runtime/graphify/runtime.json"))
            && let Ok(meta) = serde_json::from_slice::<Value>(&bytes)
            && meta["ready"] == true
            && meta["version"] == "graphify 0.9.30"
        {
            graphify_ready = true;
        }
        if !sandbox_swept && !stale_sandbox.exists() && keep_sandbox.exists() {
            sandbox_swept = true;
        }
        if !mcp_connected
            && let Ok(bytes) = std::fs::read(gw.state_dir.join("mcp-connections-status.json"))
            && let Ok(status) = serde_json::from_slice::<Value>(&bytes)
            && status["servers"].as_array().is_some_and(|arr| {
                arr.iter().any(|s| {
                    s["id"] == "boot-mcp"
                        && s["status"] == "connected"
                        && s["toolCount"] == 1
                        && s["publishedToolCount"] == 0
                        && s["reviewRequired"] == true
                })
            })
        {
            mcp_connected = true;
        }
        if plugin_found && graphify_ready && sandbox_swept && mcp_connected {
            break;
        }
        tokio::time::sleep(Duration::from_millis(80)).await;
    }

    assert!(
        plugin_found,
        "pluginBootstrap did not auto-discover boot-ext"
    );
    assert!(
        graphify_ready,
        "graphifyBootstrap did not probe and write runtime.json"
    );
    assert!(
        sandbox_swept,
        "sandboxMaintenance did not sweep expired sandbox while preserving active sandbox"
    );
    assert!(
        mcp_connected,
        "mcpConfiguredConnections did not connect boot-mcp"
    );
    let methods = mcp_methods.lock().unwrap().clone();
    assert!(
        methods.iter().any(|m| m == "notifications/initialized"),
        "methods={methods:?}"
    );
    assert!(
        methods.iter().any(|m| m == "initialize"),
        "methods={methods:?}"
    );
    assert!(
        methods.iter().any(|m| m == "tools/list"),
        "methods={methods:?}"
    );
    assert_eq!(
        disabled_hits.load(Ordering::SeqCst),
        0,
        "disabled MCP server must not be contacted on boot"
    );
}

fn persona_profile() -> Value {
    json!({
        "name": "Helper", "persona": "Help the owner", "avatar": "Nova", "providerId": "jait",
        "requiresApproval": false, "paused": false, "repositoryIds": [], "skillIds": [],
        "allowedTools": [], "schedule": { "kind": "adaptive", "rules": "" },
        "notificationChannels": [], "notificationEvents": []
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn persona_profile_validates_and_cleans_up_reporting_lines_through_the_binary() {
    let dir = scratch_dir("persona-reporting-line");
    let state_dir = dir.join(".jait");
    std::fs::create_dir_all(&state_dir).unwrap();
    let gw = Gateway::spawn_in(dir, state_dir, &[]).await;
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap();
    let (owner, foreign) = register_owner_and_foreign(&http, &gw.base).await;
    let base = format!("{}/api/persona-agents", gw.base);
    let put = |token, id, fields: Value| {
        http.put(format!("{base}/{id}"))
            .bearer_auth(token)
            .json(&fields)
            .send()
    };
    for (fields, error) in [
        (json!({"name": "Partial"}), "Invalid agent profile"),
        (
            {
                let mut profile = persona_profile();
                profile["providerId"] = json!("missing-provider");
                profile
            },
            "Invalid agent profile",
        ),
    ] {
        let response = put(owner.as_str(), "member", fields).await.unwrap();
        assert_eq!(response.status(), 400);
        assert_eq!(
            response.json::<Value>().await.unwrap(),
            json!({"error": error})
        );
    }
    let mut profile = persona_profile();
    profile["activeTasks"] = json!(99);
    profile["liveState"] = json!("running");
    let saved = put(owner.as_str(), "manager", profile)
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert!(saved.get("activeTasks").is_none());
    assert!(saved.get("liveState").is_none());
    assert_eq!(
        put(foreign.as_str(), "foreign-manager", persona_profile())
            .await
            .unwrap()
            .status(),
        200
    );

    for (agent, manager) in [
        ("member", "member"),
        ("member", "missing"),
        ("member", "foreign-manager"),
        ("member", "manager"),
        ("manager", "member"),
    ] {
        let mut profile = persona_profile();
        profile["reportsToId"] = json!(manager);
        let response = put(owner.as_str(), agent, profile).await.unwrap();
        if manager == "manager" {
            assert_eq!(response.status(), 200);
            assert_eq!(
                response.json::<Value>().await.unwrap()["reportsToId"],
                "manager"
            );
        } else {
            assert_eq!(response.status(), 400);
            assert_eq!(
                response.json::<Value>().await.unwrap(),
                json!({"error": "Invalid reporting line"})
            );
        }
    }

    let threads_url = format!("{}/api/threads", gw.base);
    let thread = http
        .post(&threads_url)
        .bearer_auth(&owner)
        .json(&json!({"title": "Research", "providerId": "jait", "personaAgentId": "manager"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(thread["personaAgentId"], "manager");
    assert_eq!(
        http.delete(format!("{base}/manager"))
            .bearer_auth(&owner)
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    let profiles = http
        .get(&base)
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let agents = profiles["agents"].as_array().unwrap();
    assert_eq!(agents.len(), 1);
    assert_eq!(agents[0]["id"], "member");
    assert_eq!(agents[0].get("reportsToId"), Some(&Value::Null));
    assert_eq!(agents[0]["activeTasks"], 0);
    assert_eq!(agents[0]["liveState"], "idle");
    let thread = http
        .get(format!("{threads_url}/{}", thread["id"].as_str().unwrap()))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(thread.get("personaAgentId"), Some(&Value::Null));
}

#[tokio::test(flavor = "multi_thread")]
async fn persona_profile_runtime_aggregates_owned_threads_through_the_binary() {
    let dir = scratch_dir("persona-runtime");
    let state_dir = dir.join(".jait");
    std::fs::create_dir_all(&state_dir).unwrap();
    let gw = Gateway::spawn_in(dir, state_dir, &[]).await;
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap();
    let (owner, foreign) = register_owner_and_foreign(&http, &gw.base).await;
    let profiles_url = format!("{}/api/persona-agents", gw.base);
    for (token, agent, legacy) in [
        (&owner, "member", "legacy"),
        (&owner, "unrelated", "foreign-active"),
        (&foreign, "foreign-member", "modern"),
    ] {
        let mut profile = persona_profile();
        profile["chatThreadId"] = json!(legacy);
        http.put(format!("{profiles_url}/{agent}"))
            .bearer_auth(token)
            .json(&profile)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
    }

    // Seed saved TypeScript thread activities and runtime rows while the gateway is running.
    let db = rusqlite::Connection::open(gw.state_dir.join("gateway.sqlite")).unwrap();
    db.busy_timeout(Duration::from_secs(5)).unwrap();
    db.execute_batch(
        "INSERT INTO agent_threads
            (id, user_id, persona_agent_id, title, provider_id, status, created_at, updated_at)
         SELECT 'modern', user_id, 'member', 'Modern', 'codex', 'error', '2026-01-02', '2026-01-02'
           FROM persona_agents WHERE id = 'member';
         INSERT INTO agent_threads
            (id, user_id, persona_agent_id, title, provider_id, status, created_at, updated_at)
         SELECT 'foreign-active', user_id, 'member', 'Foreign', 'codex', 'running', '2026-01-03', '2026-01-03'
           FROM persona_agents WHERE id = 'foreign-member';
         INSERT INTO agent_threads
            (id, user_id, title, provider_id, status, created_at, updated_at)
         SELECT 'legacy', user_id, 'Legacy', 'codex', 'completed', '2026-01-01', '2026-01-01'
           FROM persona_agents WHERE id = 'member';",
    )
    .unwrap();

    let list = |token: &str| http.get(&profiles_url).bearer_auth(token).send();
    let assert_member = |active, state| {
        let request = list(&owner);
        async move {
            let response = request.await.unwrap().error_for_status().unwrap();
            let profiles: Value = response.json().await.unwrap();
            let agents = profiles["agents"].as_array().unwrap();
            assert_eq!(agents.len(), 2);
            let member = agents.iter().find(|agent| agent["id"] == "member").unwrap();
            assert_eq!(member["activeTasks"], active);
            assert_eq!(member["liveState"], state);
            let unrelated = agents
                .iter()
                .find(|agent| agent["id"] == "unrelated")
                .unwrap();
            assert_eq!(unrelated["activeTasks"], 0);
            assert_eq!(unrelated["liveState"], "idle");
        }
    };
    assert_member(0, "failed").await;
    let foreign_profiles: Value = list(&foreign)
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(foreign_profiles["agents"].as_array().unwrap().len(), 1);
    assert_eq!(foreign_profiles["agents"][0]["id"], "foreign-member");
    assert_eq!(foreign_profiles["agents"][0]["activeTasks"], 0);
    assert_eq!(foreign_profiles["agents"][0]["liveState"], "idle");

    db.execute_batch(
        "UPDATE agent_threads SET status = 'interrupted' WHERE id = 'modern';
         INSERT INTO thread_recovery (thread_id) VALUES ('modern');",
    )
    .unwrap();
    assert_member(0, "queued").await;
    db.execute_batch(
        "UPDATE thread_recovery SET pending = 0 WHERE thread_id = 'modern';
         INSERT INTO team_room_deliveries (id, room_id, message_id, agent_id, session_id, status)
         VALUES ('delivery', 'room', 'message', 'member', 'legacy', 'queued');",
    )
    .unwrap();
    assert_member(0, "queued").await;

    db.execute_batch("UPDATE agent_threads SET status = 'running' WHERE id = 'legacy';")
        .unwrap();
    assert_member(1, "running").await;
    db.execute_batch(
        r#"UPDATE agent_threads SET persona_agent_id = 'member' WHERE id = 'legacy';
         UPDATE agent_threads SET status = 'running' WHERE id = 'modern';
         INSERT INTO agent_thread_activities (id, thread_id, kind, summary, payload, created_at) VALUES
         ('old-approval', 'modern', 'tool.approval', '', '{"tool":"Old tool"}', '2026-01-01'),
         ('user-message', 'modern', 'message', '', '{"role":"user"}', '2026-01-02'),
         ('approval', 'modern', 'tool.approval', '', '{"requestId":"action","tool":"Tool"}', '2026-01-03'),
         ('unrelated-response', 'modern', 'tool.approval-response', '', '{"requestId":"other"}', '2026-01-04');"#,
    ).unwrap();
    assert_member(2, "waiting").await;
    let runtime: Value = http
        .get(format!("{}/api/threads/modern/runtime", gw.base))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        runtime,
        json!({"running": true, "startedAt": "2026-01-02", "state": "waiting"})
    );
    db.execute(
        "UPDATE agent_thread_activities SET payload = ?1 WHERE id = 'unrelated-response'",
        [r#"{"requestId":"action"}"#],
    )
    .unwrap();
    assert_member(2, "running").await;
    db.execute_batch(
        "UPDATE team_room_deliveries SET status = 'completed' WHERE id = 'delivery';
         UPDATE agent_threads SET status = 'completed', updated_at = '2026-01-05' WHERE id = 'legacy';
         UPDATE agent_threads SET status = 'blocked' WHERE id = 'modern';",
    ).unwrap();
    assert_member(0, "completed").await;
    db.execute_batch("UPDATE agent_threads SET updated_at = '2026-01-06' WHERE id = 'modern';")
        .unwrap();
    assert_member(0, "blocked").await;
    db.execute_batch("UPDATE agent_threads SET status = 'interrupted' WHERE id = 'modern';")
        .unwrap();
    assert_member(0, "interrupted").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn ws_persona_profile_changes_are_owner_scoped_through_the_binary() {
    let dir = scratch_dir("ws-persona-profile");
    let state_dir = dir.join(".jait");
    std::fs::create_dir_all(&state_dir).unwrap();
    let gw = Gateway::spawn_in(dir, state_dir, &[]).await;
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap();
    let (owner, foreign) = register_owner_and_foreign(&http, &gw.base).await;
    let mut owner_ws = ws_connect(&gw.base, &owner).await;
    let mut foreign_ws = ws_connect(&gw.base, &foreign).await;
    for stream in [&mut owner_ws, &mut foreign_ws] {
        assert_eq!(ws_recv_json(stream).await["payload"]["authenticated"], true);
    }

    let url = format!("{}/api/persona-agents/helper", gw.base);
    let profile = persona_profile();
    let put = |token| http.put(&url).bearer_auth(token).json(&profile).send();
    let delete = |token| http.delete(&url).bearer_auth(token).send();
    assert_eq!(put(owner.as_str()).await.unwrap().status(), 200);
    assert_profile_changed(&mut owner_ws).await;

    for denied in [put(foreign.as_str()).await, delete(foreign.as_str()).await] {
        let denied = denied.unwrap();
        assert_eq!(denied.status(), 404);
        assert_eq!(
            denied.json::<Value>().await.unwrap(),
            json!({"error": "Agent profile not found"})
        );
    }
    assert_no_profile_change(&mut owner_ws).await;

    let db = rusqlite::Connection::open(gw.state_dir.join("gateway.sqlite")).unwrap();
    db.execute_batch(
        "CREATE TRIGGER keep_removed_profile AFTER DELETE ON persona_agents
         WHEN OLD.id = 'helper'
         BEGIN INSERT INTO persona_agents (id, user_id, data, updated_at)
             VALUES (OLD.id, OLD.user_id, OLD.data, OLD.updated_at); END;",
    )
    .unwrap();
    let unconfirmed = delete(owner.as_str()).await.unwrap();
    assert_eq!(unconfirmed.status(), 500);
    assert_eq!(
        unconfirmed.json::<Value>().await.unwrap(),
        json!({"error":"Internal Server Error"})
    );
    assert_no_profile_change(&mut owner_ws).await;
    db.execute_batch("DROP TRIGGER keep_removed_profile")
        .unwrap();

    assert_eq!(delete(owner.as_str()).await.unwrap().status(), 200);
    assert_profile_changed(&mut owner_ws).await;
    assert_eq!(delete(owner.as_str()).await.unwrap().status(), 404);
    assert_no_profile_change(&mut owner_ws).await;
    assert_no_profile_change(&mut foreign_ws).await;
}

async fn assert_no_profile_change(stream: &mut WsStream) {
    // Drain frames through an acknowledgement of a command sent after the mutations.
    ws_send(stream, json!({"type": "subscribe"})).await;
    loop {
        let frame = ws_recv_json(stream).await;
        assert_ne!(
            frame["type"], "agent.profile.changed",
            "unexpected profile event: {frame}"
        );
        if frame["type"] == "session.created" && frame["payload"]["subscribed"] == true {
            break;
        }
    }
}

async fn assert_profile_changed(stream: &mut WsStream) {
    let frame = ws_wait_type(stream, "agent.profile.changed").await;
    assert_eq!(frame["sessionId"], "");
    assert_eq!(frame["payload"], json!({}));
    let timestamp = frame["timestamp"].as_str().unwrap();
    let time = chrono::DateTime::parse_from_rfc3339(timestamp).unwrap();
    assert_eq!(
        timestamp,
        time.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn ws_chat_deleted_message_delta_and_tool_call_stream_through_the_binary() {
    // Mock OpenAI server: first request emits a `file_list` tool call, second emits a text delta.
    let turn_counter = Arc::new(AtomicUsize::new(0));
    let counter_clone = turn_counter.clone();
    let openai_app = axum::Router::new().route(
        "/v1/chat/completions",
        axum::routing::post(move |axum::Json(request): axum::Json<Value>| {
            let count = counter_clone.fetch_add(1, Ordering::SeqCst);
            async move {
                let sse = if count == 0 {
                    assert!(request["tools"].as_array().is_some_and(|tools|
                        tools.iter().any(|tool| tool["function"]["name"] == "file_list")
                    ), "the fixture must only request an advertised tool");
                    concat!(
                        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_ws_1\",\"type\":\"function\",\"function\":{\"name\":\"file_list\",\"arguments\":\"{\\\"path\\\":\\\".\\\"}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n",
                        "data: [DONE]\n\n"
                    )
                } else {
                    concat!(
                        "data: {\"choices\":[{\"delta\":{\"content\":\"streamed delta ok\"},\"finish_reason\":\"stop\"}]}\n\n",
                        "data: [DONE]\n\n"
                    )
                };
                ([("content-type", "text/event-stream")], sse)
            }
        }),
    );
    let openai_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let model_base = format!("http://{}/v1", openai_listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(openai_listener, openai_app).await.unwrap() });

    let dir = scratch_dir("ws-chat-frames");
    let state_dir = dir.join(".jait");
    std::fs::create_dir_all(&state_dir).unwrap();
    let gw = Gateway::spawn_in(dir, state_dir, &[]).await;

    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap();
    let (owner_token, foreign_token) = register_owner_and_foreign(&http, &gw.base).await;

    // Configure owner's OpenAI-compatible provider settings.
    let saved = http
        .patch(format!("{}/api/auth/settings", gw.base))
        .bearer_auth(&owner_token)
        .json(&json!({
            "api_keys": { "OPENAI_BASE_URL": model_base, "OPENAI_API_KEY": "test-key" },
            "selected_model": "test-model"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(saved.status().as_u16(), 200);

    // Create an owned session.
    let session: Value = http
        .post(format!("{}/api/sessions", gw.base))
        .bearer_auth(&owner_token)
        .json(&json!({ "name": "WS Stream Session" }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let session_id = session["id"].as_str().unwrap().to_owned();

    // Connect owner and foreign WS sockets and subscribe owner to the session.
    let mut owner_ws = ws_connect(&gw.base, &owner_token).await;
    assert_eq!(
        ws_recv_json(&mut owner_ws).await["payload"]["authenticated"],
        true
    );
    let mut foreign_ws = ws_connect(&gw.base, &foreign_token).await;
    assert_eq!(
        ws_recv_json(&mut foreign_ws).await["payload"]["authenticated"],
        true
    );
    ws_send(
        &mut owner_ws,
        json!({ "type": "subscribe", "sessionId": session_id }),
    )
    .await;

    let subscribed = ws_wait_type(&mut owner_ws, "session.created").await;
    assert_eq!(subscribed["payload"]["subscribed"], true);

    // Ask exposes file.list directly without enabling write tools.
    let http_chat = http.clone();
    let base_chat = gw.base.clone();
    let tok_chat = owner_token.clone();
    let sid_chat = session_id.clone();
    let chat_task = tokio::spawn(async move {
        let res = http_chat
            .post(format!("{base_chat}/api/chat"))
            .bearer_auth(&tok_chat)
            .json(&json!({ "sessionId": sid_chat, "mode":"ask", "content": "list project files" }))
            .send()
            .await
            .unwrap();
        assert_eq!(res.status().as_u16(), 200);
        res.text().await.unwrap()
    });

    let mut saw_tool_call = false;
    let mut saw_delta = false;
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline && !(saw_tool_call && saw_delta) {
        let frame = tokio::time::timeout(Duration::from_secs(5), ws_recv_json(&mut owner_ws))
            .await
            .expect("timed out waiting for chat WS frames");
        match frame["type"].as_str() {
            Some("tool.call") => {
                assert_eq!(frame["sessionId"], session_id);
                assert_eq!(frame["payload"]["tool"], "file.list");
                saw_tool_call = true;
            }
            Some("message.delta") => {
                assert_eq!(frame["sessionId"], session_id);
                if frame["payload"]["content"]
                    .as_str()
                    .is_some_and(|c| c.contains("streamed delta ok"))
                {
                    saw_delta = true;
                }
            }
            _ => {}
        }
    }
    let sse_body = chat_task.await.unwrap();
    assert!(sse_body.contains("streamed delta ok"), "sse={sse_body}");
    assert!(saw_tool_call, "expected tool.call WS frame");
    assert!(saw_delta, "expected message.delta WS frame");

    // Delete the session and verify owner receives `chat.deleted`.
    let del = http
        .delete(format!("{}/api/sessions/{session_id}", gw.base))
        .bearer_auth(&owner_token)
        .send()
        .await
        .unwrap();
    assert_eq!(del.status().as_u16(), 200);
    let deleted = ws_wait_type(&mut owner_ws, "chat.deleted").await;
    assert_eq!(
        deleted["payload"],
        json!({"sessionId":session_id,"projectId":null})
    );

    // Foreign user must not receive any of owner's private chat/session frames.
    while let Ok(Some(Ok(Message::Text(text)))) =
        tokio::time::timeout(Duration::from_millis(250), foreign_ws.next()).await
    {
        let frame: Value = serde_json::from_str(&text).unwrap();
        let kind = frame["type"].as_str().unwrap_or("");
        assert!(
            !matches!(kind, "tool.call" | "message.delta" | "chat.deleted"),
            "private frame leaked to foreign client: {frame}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn persona_subscriptions_through_the_binary() {
    let dir = scratch_dir("persona-subscriptions");
    let state = dir.join(".jait");
    std::fs::create_dir_all(&state).unwrap();
    let gw = Gateway::spawn_in(dir, state, &[("JAIT_AGENT_AUTONOMY", "1")]).await;
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap();
    let (owner, foreign) = register_owner_and_foreign(&http, &gw.base).await;
    let agent = format!("{}/api/persona-agents/lead", gw.base);
    let mut profile = persona_profile();
    profile["providerId"] = json!("jait");
    http.put(&agent)
        .bearer_auth(&owner)
        .json(&profile)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let url = format!("{agent}/subscriptions");
    let get = |token: &str| http.get(&url).bearer_auth(token).send();
    let post = |token: &str, body: Value| http.post(&url).bearer_auth(token).json(&body).send();
    let rule = json!({"source":"webhook","purpose":"  Prepare brief  "});
    let create = json!({"action":"create","rule":rule});
    assert_eq!(http.get(&url).send().await.unwrap().status(), 401);
    assert_eq!(get(&foreign).await.unwrap().status(), 404);
    assert_eq!(post(&foreign, create.clone()).await.unwrap().status(), 404);
    let preview = post(&owner, json!({"action":"preview","rule":rule}))
        .await
        .unwrap();
    assert_eq!(preview.status(), 200);
    assert_eq!(
        preview.json::<Value>().await.unwrap(),
        json!({"workspace":"general","audience":["lead"],"rule":{"purpose":"Prepare brief","source":"webhook","peers":[],"dailyRuns":8,"leadMinutes":30}})
    );
    for body in [
        json!({"action":"create","rule":rule,"extra":true}),
        json!({"action":"create","rule":{"source":"webhook","purpose":"Brief","accountId":""}}),
    ] {
        let invalid = post(&owner, body).await.unwrap();
        assert_eq!(invalid.status(), 400);
        assert_eq!(
            invalid.json::<Value>().await.unwrap(),
            json!({"error":"Invalid responsibility"})
        );
    }
    for body in ["{".to_owned(), " ".repeat(65_537)] {
        let response = http
            .post(&url)
            .bearer_auth(&owner)
            .header("content-type", "application/json")
            .body(body)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 400);
        assert_eq!(response.headers()["cache-control"], "no-store");
        assert_eq!(
            response.json::<Value>().await.unwrap(),
            json!({"error":"Invalid body"})
        );
    }
    for action in ["preview", "create"] {
        let response = post(
            &owner,
            json!({"action":action,"rule":{
                "purpose":"Private room summary","source":"messenger",
                "accountId":"@absent:example.invalid","resource":"!not-joined:example.invalid"
            }}),
        )
        .await
        .unwrap();
        assert_eq!(response.status(), 403);
        assert_eq!(response.headers()["cache-control"], "no-store");
    }
    let empty = get(&owner).await.unwrap();
    assert_eq!(empty.status(), 200);
    assert_eq!(empty.headers()["cache-control"], "no-store");
    let data = empty.json::<Value>().await.unwrap();
    assert_eq!(data["subscriptions"], json!([]));
    assert_eq!(data["work"], json!([]));
    assert_eq!(
        data["sources"],
        json!([
            "manual",
            "webhook",
            "memory",
            "reminder",
            "job",
            "messenger",
            "email",
            "calendar"
        ])
    );
    let response = post(&owner, create).await.unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()["cache-control"], "no-store");
    let created = response.json::<Value>().await.unwrap();
    assert_eq!(created["revision"], 1);
    let secret = created["secret"].as_str().unwrap();
    assert_eq!(secret.len(), 64);
    let pause = json!({"action":"pause","paused":true,"id":created["id"],"revision":1});
    let mut invalid = pause.clone();
    invalid["extra"] = json!(true);
    assert_eq!(post(&owner, invalid).await.unwrap().status(), 400);
    assert_eq!(post(&owner, pause.clone()).await.unwrap().status(), 200);
    assert_eq!(post(&owner, pause).await.unwrap().status(), 409);
    let list = get(&owner).await.unwrap().json::<Value>().await.unwrap();
    assert!(!list.to_string().contains(secret));
    let item = &list["subscriptions"][0];
    assert_eq!(item["id"], created["id"]);
    assert_eq!(item["rule"]["purpose"], "Prepare brief");
    assert_eq!(item["paused"], true);
    assert_eq!(item["revision"], 2);
    assert_eq!(
        post(
            &owner,
            json!({"action":"remove","id":created["id"],"revision":2})
        )
        .await
        .unwrap()
        .status(),
        200
    );
    assert_eq!(
        get(&owner).await.unwrap().json::<Value>().await.unwrap()["subscriptions"],
        json!([])
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn manual_persona_self_checks_through_the_binary() {
    let dir = scratch_dir("manual-persona-checks");
    let state = dir.join(".jait");
    std::fs::create_dir_all(&state).unwrap();
    let gw = Gateway::spawn_in(dir, state, &[]).await;
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap();
    let (owner, foreign) = register_owner_and_foreign(&http, &gw.base).await;
    let base = format!("{}/api/persona-agents", gw.base);
    let post = |token: &str, path: &str| {
        http.post(format!("{base}/{path}self-check"))
            .bearer_auth(token)
            .json(&json!({}))
            .send()
    };
    for path in ["self-check", "ready/self-check"] {
        assert_eq!(
            http.post(format!("{base}/{path}"))
                .send()
                .await
                .unwrap()
                .status(),
            401
        );
    }
    http.put(format!("{base}/self-check"))
        .bearer_auth(&owner)
        .json(&persona_profile())
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    http.delete(format!("{base}/self-check"))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    for id in ["paused", "busy", "ready"] {
        let mut profile = persona_profile();
        profile["paused"] = json!(id == "paused");
        http.put(format!("{base}/{id}"))
            .bearer_auth(&owner)
            .json(&profile)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
    }
    let db = rusqlite::Connection::open(gw.state_dir.join("gateway.sqlite")).unwrap();
    db.busy_timeout(Duration::from_secs(5)).unwrap();
    db.execute_batch("INSERT INTO agent_threads (id,user_id,persona_agent_id,title,provider_id,status,created_at,updated_at)
        SELECT 'occupied',user_id,id,'Active','codex','running','2026-01-01','2026-01-01' FROM persona_agents WHERE id='busy'").unwrap();
    let other = post(&foreign, "ready/").await.unwrap();
    assert_eq!(other.status(), 404);
    assert_eq!(
        other.json::<Value>().await.unwrap(),
        json!({"error":"Agent profile not found"})
    );
    let empty = post(&foreign, "").await.unwrap();
    assert_eq!(empty.status(), 202);
    assert_eq!(
        empty.json::<Value>().await.unwrap(),
        json!({"status":"started","queued":0,"skippedPaused":0,"skippedBusy":0,"skippedInProgress":0})
    );
    assert_eq!(post(&owner, "ready/").await.unwrap().status(), 502);
    let (send, mut decisions) = tokio::sync::mpsc::unbounded_channel();
    let app = axum::Router::new().route("/decision/chat/completions", axum::routing::post(move || {
        let send = send.clone();
        async move {
            let (reply, choice) = tokio::sync::oneshot::channel::<String>();
            send.send(reply).unwrap();
            let answer = choice.await.unwrap_or_default();
            axum::Json(json!({"choices":[{"message":{"content":{"answers":{"next":{"type":"choice","choice":answer}}}}}]}))
        }
    }));
    let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/decision", socket.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(socket, app).await.unwrap() });
    http.patch(format!("{}/api/auth/settings", gw.base))
        .bearer_auth(&owner)
        .json(
            &json!({"api_keys":{"SYSTEM_ONE_MODEL":"decision-fixture","SYSTEM_ONE_BASE_URL":url}}),
        )
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    for (path, expected) in [
        ("paused/", json!({"status":"paused"})),
        ("busy/", json!({"status":"busy"})),
    ] {
        let response = post(&owner, path).await.unwrap();
        assert_eq!(response.status(), 200, "{path}");
        assert_eq!(response.json::<Value>().await.unwrap(), expected);
    }
    for (choice, status) in [("idle", 200), ("update", 502)] {
        let (response, ()) = tokio::join!(post(&owner, "ready/"), async {
            tokio::time::timeout(Duration::from_secs(5), decisions.recv())
                .await
                .unwrap()
                .unwrap()
                .send(choice.into())
                .unwrap();
        });
        let response = response.unwrap();
        assert_eq!(response.status(), status);
        if status == 200 {
            assert_eq!(
                response.json::<Value>().await.unwrap(),
                json!({"status":"idle","choice":"idle"})
            );
        }
    }
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM agent_threads WHERE persona_agent_id='ready'",
            [],
            |row| row.get::<_, i64>(0)
        )
        .unwrap(),
        0
    );
    let batch = post(&owner, "").await.unwrap();
    assert_eq!(batch.status(), 202);
    assert_eq!(
        batch.json::<Value>().await.unwrap(),
        json!({"status":"started","queued":1,"skippedPaused":1,"skippedBusy":1,"skippedInProgress":0})
    );
    let pending = tokio::time::timeout(Duration::from_secs(5), decisions.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        post(&owner, "ready/")
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap(),
        json!({"status":"in_progress"})
    );
    assert_eq!(
        post(&owner, "")
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap(),
        json!({"status":"started","queued":0,"skippedPaused":1,"skippedBusy":1,"skippedInProgress":1})
    );
    http.post(format!("{}/api/agent-control/halt", gw.base))
        .bearer_auth(&owner)
        .json(&json!({"reason":"test"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    for path in ["", "ready/"] {
        let response = post(&owner, path).await.unwrap();
        assert_eq!(response.status(), 409);
        let body = response.json::<Value>().await.unwrap();
        assert_eq!(body["action"], "agent-self-check");
        assert_eq!(body["halted"], true);
    }
    assert_eq!(post(&foreign, "").await.unwrap().status(), 202);
    drop(pending);
    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn responsibility_webhook_and_private_runner_through_the_binary() {
    let dir = scratch_dir("responsibility-hook");
    let state = dir.join(".jait");
    std::fs::create_dir_all(&state).unwrap();
    let gw = Gateway::spawn_in(dir, state, &[("JAIT_AGENT_AUTONOMY", "1")]).await;
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap();
    let (owner, foreign) = register_owner_and_foreign(&http, &gw.base).await;
    let (sender, mut requests) = tokio::sync::mpsc::unbounded_channel();
    let replies = Arc::new(AtomicUsize::new(0));
    let app = axum::Router::new().route(
        "/v1/chat/completions",
        axum::routing::post(move |axum::Json(body): axum::Json<Value>| {
            let tx = sender.clone();
            let reply = replies.fetch_add(1, Ordering::Relaxed);
            async move {
                tx.send(body).unwrap();
                let (answer, refusal) = match reply {
                    0 => (json!({"result":"Brief ready","note":"Reviewed once"}), None),
                    1 => (
                        json!({"result":"Refused result","note":"Refused checkpoint"}),
                        Some("Private provider refusal"),
                    ),
                    2 => (json!({"result":"Visible result\0hidden suffix","note":"New checkpoint"}), None),
                    3 => (json!({"result":"Another result","note":"Visible checkpoint\0hidden suffix"}), None),
                    4 => (
                        json!({
                            "result":"Uncommitted result","note":"Uncommitted checkpoint",
                            "questions":[
                                {"agentId":"peer-a","question":"Which brief?"},
                                {"agentId":"peer-b","question":"Which meeting?\0hidden suffix"}
                            ]
                        }),
                        None,
                    ),
                    5 => (
                        json!({
                            "result":"Brief ready\n✓","note":"Reviewed again\n✓",
                            "questions":[{"agentId":"peer-a","question":"Which brief?\n✓"}]
                        }),
                        None,
                    ),
                    _ => panic!("unexpected private model request"),
                };
                let message = json!({"content":answer.to_string(),"refusal":refusal});
                axum::Json(json!({"choices":[{"finish_reason":"stop","message":message}]}))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let model_url = format!("http://{}/v1", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    http.patch(format!("{}/api/auth/settings", gw.base))
        .bearer_auth(&owner)
        .json(&json!({"api_keys":{"OPENAI_API_KEY":"fixture-key","OPENAI_MODEL":"different-default","OPENAI_BASE_URL":model_url}}))
        .send().await.unwrap().error_for_status().unwrap();
    let agent = format!("{}/api/persona-agents/lead", gw.base);
    let mut profile = persona_profile();
    profile["model"] = json!("private-test");
    http.put(&agent)
        .bearer_auth(&owner)
        .json(&profile)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    for peer in ["peer-a", "peer-b"] {
        let mut profile = persona_profile();
        profile["name"] = json!(peer);
        profile["reportsToId"] = json!("lead");
        http.put(format!("{}/api/persona-agents/{peer}", gw.base))
            .bearer_auth(&owner)
            .json(&profile)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
    }
    let room: Value = http
        .post(format!("{}/api/team-rooms", gw.base))
        .bearer_auth(&owner)
        .json(&json!({"agentId":"lead"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let room_id = room["room"]["id"].as_str().unwrap();
    let url = format!("{agent}/subscriptions");
    let created: Value = http
        .post(&url)
        .bearer_auth(&owner)
        .json(&json!({
            "action":"create",
            "rule":{"source":"webhook","purpose":"Prepare brief","roomId":room_id,"peers":["peer-a","peer-b"]}
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let secret = created["secret"].as_str().unwrap();
    let id = created["id"].as_str().unwrap();
    let hook = format!("{}/hooks/responsibilities/{id}", gw.base);
    let send = |token: &str, body: &Value| {
        http.post(&hook)
            .header("x-hook-token", token)
            .json(body)
            .send()
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    let event = json!({"item":"ticket","revision":"r1✓","timestamp":now});
    for invalid in [
        json!({}),
        json!({"item":"ticket","revision":"r1","timestamp":now,"extra":false}),
        json!({"item":"ticket","revision":"","timestamp":now}),
        json!({"item":"😀".repeat(257),"revision":"r1","timestamp":now}),
        json!({"item":"ticket","revision":"r1","timestamp":now-310_000}),
        json!({"item":"ticket","revision":"r1","timestamp":now+600_000}),
    ] {
        let response = http.post(&hook).json(&invalid).send().await.unwrap();
        assert_eq!(response.status(), 400);
        assert_eq!(
            response.json::<Value>().await.unwrap(),
            json!({"error":"Invalid event"})
        );
    }
    let too_large = http
        .post(&hook)
        .json(&json!({"item":"x".repeat(8192)}))
        .send()
        .await
        .unwrap();
    assert_eq!(too_large.status(), 413);
    assert_eq!(
        too_large.json::<Value>().await.unwrap()["code"],
        "FST_ERR_CTP_BODY_TOO_LARGE"
    );
    for response in [
        http.post(&hook).json(&event).send().await.unwrap(),
        send("wrong", &event).await.unwrap(),
        http.post(&hook)
            .header("x-hook-token", secret)
            .header("x-hook-token", "other")
            .json(&event)
            .send()
            .await
            .unwrap(),
    ] {
        assert_eq!(response.status(), 401);
        assert_eq!(
            response.json::<Value>().await.unwrap(),
            json!({"error":"Unauthorized"})
        );
    }
    for invalid in [
        json!({"item":"ticket\0suffix","revision":"r1✓","timestamp":now}),
        json!({"item":"ticket","revision":"r1✓\0suffix","timestamp":now}),
    ] {
        let response = send(secret, &invalid).await.unwrap();
        assert_eq!(response.status(), 400);
        assert_eq!(
            response.json::<Value>().await.unwrap(),
            json!({"error":"Invalid event"})
        );
    }
    let db = rusqlite::Connection::open(gw.state_dir.join("gateway.sqlite")).unwrap();
    db.busy_timeout(Duration::from_secs(3)).unwrap();
    let event_count = || -> i64 {
        db.query_row(
            "SELECT count(*) FROM agent_events WHERE resource=?1",
            [id],
            |row| row.get(0),
        )
        .unwrap()
    };
    assert_eq!(event_count(), 0);
    let list = |token: &str| http.get(&url).bearer_auth(token).send();
    assert_eq!(
        list(&owner).await.unwrap().json::<Value>().await.unwrap()["work"],
        json!([])
    );
    let (first, duplicate) = tokio::join!(send(secret, &event), send(secret, &event));
    for response in [first.unwrap(), duplicate.unwrap()] {
        assert_eq!(response.status(), 200);
        assert_eq!(response.json::<Value>().await.unwrap(), json!({"ok":true}));
    }
    assert_eq!(event_count(), 1);
    let model = tokio::time::timeout(Duration::from_secs(12), requests.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(model["model"], "private-test");
    assert_eq!(model["stream"], false);
    assert!(model.get("tools").is_none());
    assert!(model.to_string().contains("Prepare brief"));
    assert!(!model.to_string().contains(secret));
    assert!(!model.to_string().contains("fixture-key"));
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            let page: Value = list(&owner)
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json()
                .await
                .unwrap();
            let work = page["work"].as_array().unwrap();
            assert_eq!(work.len(), 1);
            if work[0]["state"] == "done" {
                assert_eq!(work[0]["subscriptionId"], id);
                assert_eq!(work[0]["item"], "ticket");
                assert_eq!(work[0]["result"], "Brief ready");
                assert_eq!(work[0]["note"], "Reviewed once");
                assert_eq!(work[0]["noteRevision"], 1);
                break;
            }
            tokio::time::sleep(Duration::from_millis(80)).await;
        }
    })
    .await
    .expect("private runner did not complete");

    for revision in [
        "refused",
        "nul-result",
        "nul-checkpoint",
        "nul-question",
        "valid",
    ] {
        let event = json!({"item":"ticket","revision":revision,"timestamp":now});
        assert_eq!(send(secret, &event).await.unwrap().status(), 200);
        let request = tokio::time::timeout(Duration::from_secs(12), requests.recv())
            .await
            .unwrap()
            .unwrap();
        let prompt: Value =
            serde_json::from_str(request["messages"][1]["content"].as_str().unwrap()).unwrap();
        assert_eq!(prompt["checkpoint"], "Reviewed once");
        tokio::time::timeout(Duration::from_secs(8), async {
            loop {
                let page: Value = list(&owner)
                    .await
                    .unwrap()
                    .error_for_status()
                    .unwrap()
                    .json()
                    .await
                    .unwrap();
                let work = page["work"].as_array().unwrap();
                let parent = work
                    .iter()
                    .find(|row| row["agentId"] == "lead")
                    .expect("responsibility work is missing");
                if revision == "valid" {
                    if parent["state"] == "waiting" {
                        assert_eq!(work.len(), 2);
                        assert_eq!(parent["result"], "Brief ready\n✓");
                        assert_eq!(parent["note"], "Reviewed again\n✓");
                        assert_eq!(parent["noteRevision"], 2);
                        break;
                    }
                } else {
                    assert_eq!(work.len(), 1, "{revision}");
                    assert_eq!(parent["noteRevision"], 1, "{revision}");
                    assert_eq!(parent["result"], "Brief ready");
                    assert_eq!(parent["note"], "Reviewed once");
                    if let Some(blocker) = parent["blocker"].as_str() {
                        assert_eq!(
                            blocker,
                            "Source, model or checkpoint unavailable. Check access and retry."
                        );
                        assert_eq!(parent["state"], "ready");
                        break;
                    }
                }
                tokio::time::sleep(Duration::from_millis(80)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("private runner did not settle {revision}"));
        let mut statement = db.prepare(
            "SELECT agent_id,request FROM agent_work WHERE subscription_id=? AND parent_id IS NOT NULL",
        ).unwrap();
        let children = statement
            .query_map([id], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        if revision == "valid" {
            assert_eq!(children, vec![("peer-a".into(), "Which brief?\n✓".into())]);
        } else {
            assert!(children.is_empty(), "{revision}: {children:?}");
        }
    }

    assert_eq!(list(&foreign).await.unwrap().status(), 404);
    http.post(&url)
        .bearer_auth(&owner)
        .json(&json!({"action":"pause","id":id,"revision":1,"paused":true}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let next = json!({"item":"ticket","revision":"r2","timestamp":now});
    assert_eq!(send(secret, &next).await.unwrap().status(), 401);
    assert_eq!(event_count(), 6);
    assert!(requests.try_recv().is_err());
    server.abort();
}

#[tokio::test]
async fn utcp_intake_through_the_binary_stays_offline() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}/private-manual", listener.local_addr().unwrap());
    let mixed = json!({"manuals":[
        {"id":"fixture","ownerId":"owner-canary","vaultVariables":{},
         "callTemplate":{"name":"fixture","url":url,"call_template_type":"http",
            "http_method":"GET","allowed_communication_protocols":["http"]}},
        {"enabled":false,"id":"disabled"},
        {"id":"unknown","callTemplate":{"auth":{"api_key":"secret-canary"}}}
    ]});
    let fixtures: Value = serde_json::from_str(include_str!("fixtures/utcp-digests.json")).unwrap();
    let saved = fixtures[0]["digest"].as_str().unwrap();
    let mut reviewed = mixed.clone();
    reviewed["manuals"][0]["approvedToolDigest"] = json!(saved);
    let header: Value = serde_json::from_str(include_str!("fixtures/utcp-header.json")).unwrap();
    let mut authenticated = header["config"].clone();
    authenticated["callTemplate"]["url"] = json!(url);
    authenticated["approvedToolDigest"] = header["digest"].clone();
    let authenticated = json!({"manuals":[authenticated]});
    let collision: Value =
        serde_json::from_str(include_str!("fixtures/utcp-collision.json")).unwrap();
    let mut persisted = reviewed.clone();
    persisted["manuals"][0]["approvedToolDigest"] = collision["digest"].clone();
    persisted["manuals"][0]["tools"] = collision["tools"].clone();
    let mut localhost = reviewed.clone();
    localhost["manuals"][0]["callTemplate"]["url"] = json!(format!(
        "http://localhost:{}/private-manual",
        listener.local_addr().unwrap().port()
    ));
    let mut named = localhost.clone();
    named["manuals"][0]["callTemplate"]["url"] = json!(format!(
        "http://tools.localhost:{}/private-manual",
        listener.local_addr().unwrap().port()
    ));
    let mut lookalike = named["manuals"][0].clone();
    lookalike["id"] = json!("lookalike");
    lookalike["callTemplate"]["name"] = json!("lookalike");
    lookalike["callTemplate"]["url"] = json!("http://tools.localhost.example/manual");
    named["manuals"].as_array_mut().unwrap().push(lookalike);
    let mut embedded = reviewed.clone();
    for field in ["manual", "tools", "pendingToolDigest", "digest"] {
        let mut row = reviewed["manuals"][0].clone();
        row["id"] = json!(field);
        row["callTemplate"]["name"] = json!(field);
        row[field] = json!([{"name":"secret-canary"}]);
        embedded["manuals"].as_array_mut().unwrap().push(row);
    }
    let mut mapped = mixed.clone();
    mapped["manuals"][0]["vaultVariables"] =
        json!({"A":"secret-canary","fixture_B":"secret-canary"});
    mapped["manuals"][0]["callTemplate"]["headers"] =
        json!({"X":"$A ${B} $MISSING_CANARY $MISSING_CANARY"});
    mapped["manuals"][1]["vaultVariables"] = json!({"MISSING_CANARY":"secret-canary"});
    mapped["manuals"][1]["callTemplate"] = json!({"url":"$OTHER"});
    let mut transports = mapped.clone();
    for id in ["protocol", "auth"] {
        let mut row = mapped["manuals"][0].clone();
        row["id"] = json!(id);
        row["callTemplate"]["name"] = json!(id);
        if id == "protocol" {
            row["callTemplate"]["allowed_communication_protocols"] = json!(["http", "cli"]);
        } else {
            row["callTemplate"]["nested"] = json!([{"authType":"oauth2_client"}]);
        }
        transports["manuals"].as_array_mut().unwrap().push(row);
    }
    let mut isolated = mixed.clone();
    let rows = isolated["manuals"].as_array_mut().unwrap();
    for id in ["bad-id", "missing_owner", "invalid_key"] {
        let mut row = rows[0].clone();
        row["id"] = json!(id);
        row["callTemplate"]["name"] = json!(id);
        if id == "missing_owner" {
            row["ownerId"] = Value::Null;
        } else if id == "invalid_key" {
            row["vaultVariables"] = json!({"A":" secret-canary"});
            row["callTemplate"]["headers"] = json!({"X":"$MISSING_CANARY"});
        }
        rows.push(row);
    }
    let mut disabled = mixed["manuals"][0].clone();
    disabled["enabled"] = json!(false);
    disabled["ownerId"] = json!("second-owner-canary");
    let mut independent = mixed["manuals"][0].clone();
    independent["id"] = json!("independent");
    independent["callTemplate"]["name"] = json!("independent");
    let ambiguous = json!({"manuals":[disabled, mixed["manuals"][0], independent]});
    // Keep the TypeScript writer's bytes except for the ephemeral listener port.
    let stored = include_str!("fixtures/utcp-stored.json").replace(
        "127.0.0.1:19876",
        &listener.local_addr().unwrap().to_string(),
    );
    for (body, expected, _mode) in [
        (
            stored,
            json!({"event":"utcp.offline","offline":1,"unsupported":2,"missingMappings":1}),
            0o600,
        ),
        (
            ambiguous.to_string(),
            json!({"event":"utcp.offline","offline":1,"unsupported":1}),
            0o600,
        ),
        (
            persisted.to_string(),
            json!({"event":"utcp.offline","offline":0,"unsupported":2}),
            0o600,
        ),
        (
            authenticated.to_string(),
            json!({"event":"utcp.offline","offline":0,"unsupported":1}),
            0o600,
        ),
        (
            named.to_string(),
            json!({"event":"utcp.offline","offline":1,"unsupported":2}),
            0o600,
        ),
        (
            localhost.to_string(),
            json!({"event":"utcp.offline","offline":1,"unsupported":1}),
            0o600,
        ),
        (
            embedded.to_string(),
            json!({"event":"utcp.offline","offline":1,"unsupported":5}),
            0o600,
        ),
        (
            transports.to_string(),
            json!({"event":"utcp.offline","offline":0,"unsupported":4,"missingMappings":1}),
            0o600,
        ),
        (
            isolated.to_string(),
            json!({"event":"utcp.offline","offline":1,"unsupported":4}),
            0o600,
        ),
        (
            mapped.to_string(),
            json!({"event":"utcp.offline","offline":0,"unsupported":2,"missingMappings":1}),
            0o600,
        ),
        (
            reviewed.to_string(),
            json!({"event":"utcp.offline","offline":1,"unsupported":1}),
            0o600,
        ),
        (
            mixed.to_string(),
            json!({"event":"utcp.offline","offline":1,"unsupported":1}),
            0o600,
        ),
        (
            "{secret-canary".to_string(),
            json!({"event":"utcp.invalid-config"}),
            0o600,
        ),
        #[cfg(unix)]
        (
            mixed.to_string(),
            json!({"event":"utcp.invalid-config"}),
            0o660,
        ),
    ] {
        let dir = scratch_dir("utcp-intake");
        let state = dir.join("state");
        std::fs::create_dir(&state).unwrap();
        let config = state.join("utcp-manuals.json");
        std::fs::write(&config, &body).unwrap();
        // Match the TypeScript writer regardless of umask, then exercise unsafe permissions.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&config, std::fs::Permissions::from_mode(_mode)).unwrap();
        }
        let log = dir.join("startup.log");
        let stderr = std::fs::File::create(&log).unwrap();
        let _gw = Gateway::spawn_with_stderr(dir, state, &[], stderr.into()).await;
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let output = std::fs::read_to_string(&log).unwrap();
                assert!(
                    ![
                        "owner-canary",
                        "secret-canary",
                        "private-manual",
                        "MISSING_CANARY",
                        "mapping-canary",
                        collision["digest"].as_str().unwrap(),
                        header["digest"].as_str().unwrap(),
                        saved
                    ]
                    .iter()
                    .any(|key| output.contains(key))
                );
                if output.lines().any(|line| {
                    serde_json::from_str::<Value>(line).ok().as_ref() == Some(&expected)
                }) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("missing aggregate UTCP diagnostic");
        assert_eq!(std::fs::read_to_string(config).unwrap(), body);
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn unbound_team_delivery_validates_private_replies_through_the_binary() {
    use axum::response::IntoResponse;

    let dir = scratch_dir("unbound-team-reply");
    let state = dir.join(".jait");
    std::fs::create_dir_all(&state).unwrap();
    let gw = Gateway::spawn_in(dir, state, &[("JAIT_AGENT_AUTONOMY", "1")]).await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap();
    let (owner, _) = register_owner_and_foreign(&client, &gw.base).await;
    let calls = Arc::new(AtomicUsize::new(0));
    let observed_calls = calls.clone();
    let (observed_stall, mut stalled_requests) = tokio::sync::mpsc::unbounded_channel();
    let app = axum::Router::new().route(
        "/v1/chat/completions",
        axum::routing::post(move |axum::Json(body): axum::Json<Value>| {
            let call = observed_calls.fetch_add(1, Ordering::Relaxed);
            let observed_stall = observed_stall.clone();
            async move {
                assert_eq!(body["stream"], false);
                assert_eq!(body["model"], "team-private-fixture");
                assert!(body.get("tools").is_none());
                let content = match call {
                    0 => "Visible answer\0hidden suffix",
                    1 => {
                        let (reply_open, disconnected) = tokio::sync::oneshot::channel::<()>();
                        let stream = futures_util::stream::once(async move {
                            observed_stall.send(disconnected).unwrap();
                            let _reply_open = reply_open;
                            std::future::pending::<Result<axum::body::Bytes, std::io::Error>>()
                                .await
                        });
                        return (
                            [(axum::http::header::CONTENT_TYPE, "application/json")],
                            axum::body::Body::from_stream(stream),
                        )
                            .into_response();
                    }
                    2 => "Brief ready\n✓",
                    _ => panic!("unexpected team completion"),
                };
                axum::Json(json!({
                    "choices": [{"finish_reason": "stop", "message": {"content": content}}]
                }))
                .into_response()
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let provider_url = format!("http://{}/v1", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    client
        .patch(format!("{}/api/auth/settings", gw.base))
        .bearer_auth(&owner)
        .json(&json!({"api_keys": {
            "OPENAI_API_KEY": "fixture-key", "OPENAI_MODEL": "different-default",
            "OPENAI_BASE_URL": provider_url
        }}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let rooms = format!("{}/api/team-rooms", gw.base);
    for (client_key, outcome, expected_calls) in [
        ("malformed", "failed", 1),
        ("superseded", "failed", 2),
        ("valid", "completed", 3),
    ] {
        // A hierarchy has one persistent room, so give each case its own hierarchy.
        let lead = format!("{client_key}-lead");
        let peer = format!("{client_key}-peer");
        let mut profile = persona_profile();
        profile["name"] = json!(lead);
        client
            .put(format!("{}/api/persona-agents/{lead}", gw.base))
            .bearer_auth(&owner)
            .json(&profile)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        profile["name"] = json!(peer);
        profile["model"] = json!("team-private-fixture");
        profile["reportsToId"] = json!(lead);
        client
            .put(format!("{}/api/persona-agents/{peer}", gw.base))
            .bearer_auth(&owner)
            .json(&profile)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        let room: Value = client
            .post(&rooms)
            .bearer_auth(&owner)
            .json(&json!({"agentId": lead}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        let room_id = room["room"]["id"].as_str().unwrap();
        let url = format!("{rooms}/{room_id}");
        let posted = client
            .post(format!("{url}/messages"))
            .bearer_auth(&owner)
            .json(&json!({
                "content": "Prepare a brief", "clientKey": client_key, "recipientIds": [peer]
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(posted.status(), 201);
        if client_key == "superseded" {
            let disconnected =
                tokio::time::timeout(Duration::from_secs(8), stalled_requests.recv())
                    .await
                    .expect("team provider did not start a response")
                    .unwrap();
            profile["persona"] = json!("Prepare invoices instead");
            client
                .put(format!("{}/api/persona-agents/{peer}", gw.base))
                .bearer_auth(&owner)
                .json(&profile)
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap();
            assert!(
                tokio::time::timeout(Duration::from_secs(8), disconnected)
                    .await
                    .expect("gateway kept the superseded provider response open")
                    .is_err()
            );
        }
        let room: Value = tokio::time::timeout(Duration::from_secs(12), async {
            loop {
                let room: Value = client
                    .get(&url)
                    .bearer_auth(&owner)
                    .send()
                    .await
                    .unwrap()
                    .error_for_status()
                    .unwrap()
                    .json()
                    .await
                    .unwrap();
                if matches!(
                    room["deliveries"][0]["status"].as_str(),
                    Some("failed" | "completed")
                ) {
                    break room;
                }
                tokio::time::sleep(Duration::from_millis(60)).await;
            }
        })
        .await
        .expect("team delivery did not settle");
        assert_eq!(calls.load(Ordering::Relaxed), expected_calls, "{room}");
        let deliveries = room["deliveries"].as_array().unwrap();
        assert_eq!(deliveries.len(), 1, "{room}");
        assert_eq!(deliveries[0]["status"], outcome, "{room}");
        let thread = deliveries[0]["sessionId"].as_str().unwrap();
        let db = rusqlite::Connection::open(gw.state_dir.join("gateway.sqlite")).unwrap();
        let unbound: bool = db.query_row(
            "SELECT working_directory IS NULL AND session_id IS NULL AND provider_session_id IS NULL FROM agent_threads WHERE id=?",
            [thread],
            |row| row.get(0),
        ).unwrap();
        assert!(unbound);
        let assistant_messages: i64 = db
            .query_row(
                "SELECT count(*) FROM agent_thread_activities WHERE thread_id=? AND kind='message' AND json_extract(payload,'$.role')='assistant'",
                [thread],
                |row| row.get(0),
            )
            .unwrap();
        let valid = outcome == "completed";
        assert_eq!(assistant_messages, i64::from(valid));
        let messages = room["messages"].as_array().unwrap();
        assert_eq!(
            messages
                .iter()
                .filter(|message| message["kind"] == "result")
                .count(),
            usize::from(valid)
        );
        assert_eq!(
            messages
                .iter()
                .any(|message| message["content"] == "Brief ready\n✓"),
            valid
        );
        assert!(messages.iter().all(|message| {
            !message["content"]
                .as_str()
                .unwrap_or_default()
                .contains("Visible answer")
        }));
    }
    server.abort();
}
