//! Filesystem, user-question, skills and todo routes through the production binary.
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
        Self::start_with_path(|_| None)
    }

    fn start_with_path(path: impl FnOnce(&std::path::Path) -> Option<&std::ffi::OsStr>) -> Self {
        Self::start_with_env(path, &[])
    }

    fn start_with_env(
        path: impl FnOnce(&std::path::Path) -> Option<&std::ffi::OsStr>,
        extra_env: &[(&str, &str)],
    ) -> Self {
        let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/binary-misc-routes-tests")
            .join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&directory).unwrap();
        let directory = directory.canonicalize().unwrap();
        std::fs::write(directory.join("notes.txt"), "binary-policy-marker").unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_jait-gateway"))
            .env_clear()
            .env("HOME", &directory)
            .env("JAIT_RUST_APPLICATION", "1")
            .env("JAIT_RUST_PORT", "0")
            .env("JAIT_RUST_PROJECT_ROOT", &directory)
            .env("JAIT_RUST_DB", directory.join("gateway.sqlite"))
            .env("JWT_SECRET", "isolated-repos-secret")
            .env("HOOK_SECRET", "isolated-hook-secret")
            .envs(path(&directory).map(|path| ("PATH", path)))
            .envs(extra_env.iter().copied())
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
/// Minimal WebSocket client over the gateway's own frame codec.
struct WsClient(tokio::net::TcpStream);

impl WsClient {
    async fn connect(base: &str, token: &str) -> Self {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let host = base.trim_start_matches("http://");
        let mut stream = tokio::net::TcpStream::connect(host).await.unwrap();
        let request = format!(
            "GET /ws?token={token} HTTP/1.1\r\nHost: {host}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
        );
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            head.push(stream.read_u8().await.unwrap());
        }
        assert!(String::from_utf8_lossy(&head).starts_with("HTTP/1.1 101"));
        Self(stream)
    }

    /// Next text message, or None if nothing arrives within `wait`.
    async fn next(&mut self, wait: Duration) -> Option<serde_json::Value> {
        use jait_gateway::ws::{OpCode, read_frame, write_client_frame};
        tokio::time::timeout(wait, async {
            loop {
                let frame = read_frame(&mut self.0, 1 << 20).await.unwrap()?;
                match frame.opcode {
                    OpCode::Text => return serde_json::from_str(frame.text()?).ok(),
                    OpCode::Ping => {
                        write_client_frame(&mut self.0, OpCode::Pong, &frame.payload, [1, 2, 3, 4])
                            .await
                            .unwrap()
                    }
                    OpCode::Pong => {}
                    _ => return None,
                }
            }
        })
        .await
        .ok()
        .flatten()
    }

    async fn until(&mut self, kind: &str, wait: Duration) -> Option<serde_json::Value> {
        let deadline = tokio::time::Instant::now() + wait;
        while let Some(left) = deadline.checked_duration_since(tokio::time::Instant::now()) {
            let message = self.next(left).await?;
            if message["type"] == kind {
                return Some(message);
            }
        }
        None
    }
}

#[tokio::test]
async fn misc_routes_are_owned_through_the_binary() {
    let gateway = Gateway::start();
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

    // Filesystem browsing.
    let dir = gateway.directory.to_string_lossy().into_owned();
    let (st, b) = call(M::GET, "/api/filesystem/nodes".into(), o_(&owner), None).await;
    assert!(st == 200 && b["nodes"].is_array(), "{b}");
    let (st, b) = call(M::GET, "/api/filesystem/roots".into(), o_(&owner), None).await;
    assert!(
        st == 200 && b["roots"].is_array() && !b["roots"].as_array().unwrap().is_empty(),
        "{b}"
    );
    let (st, b) = call(
        M::GET,
        format!("/api/filesystem/browse?path={dir}"),
        o_(&owner),
        None,
    )
    .await;
    assert_eq!(st, 200, "{b}");
    assert!(
        b["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["name"] == "notes.txt" && e["type"] == "file"),
        "{b}"
    );
    let (st, b) = call(
        M::GET,
        format!("/api/filesystem/browse?path={dir}/missing"),
        o_(&owner),
        None,
    )
    .await;
    assert_eq!((st, &b["error"]), (400, &json!("BROWSE_FAILED")), "{b}");
    let (st, b) = call(
        M::GET,
        format!("/api/filesystem/browse?path={dir}/notes.txt"),
        o_(&owner),
        None,
    )
    .await;
    assert_eq!((st, &b["error"]), (400, &json!("NOT_A_DIRECTORY")), "{b}");
    for p in ["nodes", "roots", "browse"] {
        let r = client
            .get(url(&format!("/api/filesystem/{p}")))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 401, "{p}");
    }

    // User questions: nothing pending, validation, unknown ids.
    let (st, b) = call(
        M::GET,
        "/api/user-questions/requests".into(),
        o_(&owner),
        None,
    )
    .await;
    assert!(st == 200 && b["requests"] == json!([]), "{b}");
    let (st, _) = call(
        M::POST,
        "/api/user-questions/requests/nope/submit".into(),
        o_(&owner),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, 400);
    let (st, body) = call(
        M::POST,
        "/api/user-questions/requests/nope/submit".into(),
        o_(&owner),
        Some(json!({"answers":{}})),
    )
    .await;
    assert_eq!(st, 409);
    assert_eq!(body, json!({"error":"Question request already resolved"}));
    let (st, body) = call(
        M::POST,
        "/api/user-questions/requests/nope/cancel".into(),
        o_(&owner),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, 409);
    assert_eq!(body, json!({"error":"Question request already resolved"}));
    let r = client
        .get(url("/api/user-questions/requests"))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);

    // Skills.
    let (st, b) = call(M::GET, "/api/skills".into(), o_(&owner), None).await;
    assert!(st == 200 && b.is_array(), "{b}");
    let (st, _) = call(
        M::PATCH,
        "/api/skills/nope".into(),
        o_(&owner),
        Some(json!({"enabled":true})),
    )
    .await;
    assert_eq!(st, 404);
    let (st, _) = call(
        M::POST,
        "/api/skills/nope/install-tool".into(),
        o_(&owner),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, 404);
    let r = client.get(url("/api/skills")).send().await.unwrap();
    assert_eq!(r.status(), 401);
    // The web UI API client sets Content-Type: application/json on every
    // request, including bodyless GETs. Node/Fastify ignores the body parser
    // for GET/HEAD/TRACE, so this must succeed, not 400 empty-JSON.
    let r = client
        .get(url("/api/skills"))
        .bearer_auth(&owner)
        .header("content-type", "application/json")
        .body("")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200, "bodyless GET with JSON content-type");
    let b: Value = r.json().await.unwrap();
    assert!(b.is_array(), "{b}");
    // Body methods stay strict: empty JSON body on POST is still a 400.
    let r = client
        .post(url("/api/skills/nope/install-tool"))
        .bearer_auth(&owner)
        .header("content-type", "application/json")
        .body("")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 400, "empty JSON body on POST must stay strict");
    let b: Value = r.json().await.unwrap();
    assert!(
        b["code"].as_str().is_some_and(|c| c.contains("EMPTY_JSON")),
        "{b}"
    );

    // Repository todos: PATCH and DELETE through /api/jait-todos, owner only.
    std::fs::create_dir_all(gateway.directory.join("todo-repo")).unwrap();
    let local = gateway
        .directory
        .join("todo-repo")
        .to_string_lossy()
        .into_owned();
    let (st, b) = call(
        M::POST,
        "/api/repos".into(),
        o_(&owner),
        Some(json!({"name":"T","localPath":local})),
    )
    .await;
    assert_eq!(st, 200, "{b}");
    let repo = b["repo"]["id"].as_str().unwrap().to_owned();
    let (st, b) = call(
        M::POST,
        format!("/api/repos/{repo}/todos"),
        o_(&owner),
        Some(json!({"message":"ship it"})),
    )
    .await;
    assert_eq!(st, 201, "{b}");
    let todo = b["todo"]["id"].as_str().unwrap().to_owned();
    let (st, b) = call(
        M::PATCH,
        format!("/api/jait-todos/{todo}"),
        o_(&other),
        Some(json!({"status":"done"})),
    )
    .await;
    assert_eq!(st, 404, "{b}");
    let (st, _) = call(
        M::DELETE,
        format!("/api/jait-todos/{todo}"),
        o_(&other),
        None,
    )
    .await;
    assert_eq!(st, 404);
    let (st, _) = call(
        M::PATCH,
        format!("/api/jait-todos/{todo}"),
        o_(&owner),
        Some(json!({"status":"bogus"})),
    )
    .await;
    assert_eq!(st, 400);
    let (st, b) = call(
        M::PATCH,
        format!("/api/jait-todos/{todo}"),
        o_(&owner),
        Some(json!({"status":"done","priority":"high"})),
    )
    .await;
    assert!(
        st == 200 && b["todo"]["status"] == "done" && b["todo"]["priority"] == "high",
        "{b}"
    );
    let (st, b) = call(
        M::DELETE,
        format!("/api/jait-todos/{todo}"),
        o_(&owner),
        None,
    )
    .await;
    assert!(st == 200 && b["ok"] == true, "{b}");
    let (st, _) = call(
        M::DELETE,
        format!("/api/jait-todos/{todo}"),
        o_(&owner),
        None,
    )
    .await;
    assert_eq!(st, 404);
    let _ = &other;
}

fn o_(t: &str) -> String {
    t.to_owned()
}

#[tokio::test]
async fn node_credentials_enforce_ownership_and_revocation_through_binary() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let register = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let owner = register["access_token"].as_str().unwrap();
    let invite = client
        .post(format!("{}/api/auth/invitations", gateway.base))
        .bearer_auth(owner)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let other = client.post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username":"other", "password":"owner-pass-123", "invitation":invite["invitation"]}))
        .send().await.unwrap().json::<Value>().await.unwrap();
    let other = other["access_token"].as_str().unwrap();
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    let owner_id: String = db
        .query_row("SELECT id FROM users WHERE username='owner'", [], |row| {
            row.get(0)
        })
        .unwrap();
    db.execute("INSERT INTO nodes(node_id,first_seen_at,last_seen_at,created_at,updated_at,user_id) VALUES ('node-test','now','now','now','now',?1)", [&owner_id]).unwrap();
    let url = format!("{}/api/nodes/node-test/credential", gateway.base);
    assert_eq!(client.post(&url).send().await.unwrap().status(), 401);
    assert_eq!(
        client
            .post(&url)
            .bearer_auth(other)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(
        client
            .delete(&url)
            .bearer_auth(other)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(
        client
            .post(&url)
            .header("Origin", "https://untrusted.example")
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    let issued = client.post(&url).bearer_auth(owner).send().await.unwrap();
    assert_eq!(issued.status(), 200);
    let issued = issued.json::<Value>().await.unwrap();
    let credential = issued["credential"].as_str().unwrap();
    assert!(credential.starts_with("jait-node-"));
    let stored: String = db
        .query_row(
            "SELECT token_hash FROM node_credentials WHERE node_id='node-test'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    use sha2::{Digest, Sha256};
    assert_eq!(stored, hex::encode(Sha256::digest(credential.as_bytes())));
    let second = client.post(&url).bearer_auth(owner).send().await.unwrap();
    assert_eq!(second.status(), 200);
    let second = second.json::<Value>().await.unwrap();
    assert_ne!(second["credential"].as_str().unwrap(), credential);
    assert_eq!(
        client
            .delete(&url)
            .bearer_auth(other)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    let count: i64 = db
        .query_row(
            "SELECT count(*) FROM node_credentials WHERE node_id='node-test'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(count, 2);
    assert_eq!(
        client
            .delete(&url)
            .bearer_auth(owner)
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    let count: i64 = db
        .query_row(
            "SELECT count(*) FROM node_credentials WHERE node_id='node-test'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(count, 0);
}

#[cfg(unix)]
#[tokio::test]
async fn update_check_reads_registry_version_through_the_binary() {
    let gateway = Gateway::start_with_path(|directory| {
        use std::os::unix::fs::PermissionsExt;
        std::fs::write(
            directory.join("published-version"),
            format!("{}\n", jait_gateway::VERSION),
        )
        .unwrap();
        let script = include_str!("fixtures/offline-commands/registry/npm");
        if let Some(path) = std::env::var_os("JAIT_TEST_REGISTRY_NPM") {
            let bin = std::path::Path::new(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/fixtures/offline-commands/registry"
            ));
            let npm = bin.join("npm");
            assert_eq!(PathBuf::from(path), npm);
            assert_eq!(std::fs::read(npm).unwrap(), script.as_bytes());
            return Some(bin.as_os_str());
        }
        let npm = directory.join("npm");
        std::fs::write(&npm, script).unwrap();
        std::fs::set_permissions(npm, std::fs::Permissions::from_mode(0o700)).unwrap();
        Some(directory.as_os_str())
    });
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let register = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap();
    assert_eq!(register.status(), 200);
    let owner = register.json::<Value>().await.unwrap();
    let health = client
        .get(format!("{}/health", gateway.base))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(health["version"], jait_gateway::VERSION);
    let update_check = format!("{}/api/update/check", gateway.base);
    let response = client.get(&update_check).send().await.unwrap();
    assert_eq!(response.status(), 401);
    let response = client
        .get(&update_check)
        .bearer_auth(owner["access_token"].as_str().unwrap())
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(
        response.json::<Value>().await.unwrap(),
        json!({
            "currentVersion": health["version"],
            "latestVersion": jait_gateway::VERSION,
            "hasUpdate": false,
            "canApply": false,
        })
    );
}

#[tokio::test]
async fn streamable_mcp_routes_advertise_the_same_server_metadata() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let register = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username": "owner", "password": "owner-pass-123"}))
        .send()
        .await
        .unwrap();
    assert_eq!(register.status(), 200);
    let owner = register.json::<Value>().await.unwrap();
    let token = owner["access_token"].as_str().unwrap();
    let project: Value = client
        .post(format!("{}/api/projects", gateway.base))
        .bearer_auth(token)
        .json(&json!({"title":"MCP test","rootPath":gateway.directory,"nodeId":"gateway"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let session: Value = client
        .post(format!("{}/api/sessions", gateway.base))
        .bearer_auth(token)
        .json(&json!({"projectId":project["id"],"projectPath":gateway.directory}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let session_id = session["id"].as_str().unwrap();
    let initialize = json!({
        "jsonrpc": "2.0",
        "id": "initialize",
        "method": "initialize",
        "params": {"protocolVersion": "2025-06-18"}
    });

    for path in ["/mcp", "/mcp/sse"] {
        let url = format!("{}{path}", gateway.base);
        let response = client.post(&url).json(&initialize).send().await.unwrap();
        assert_eq!(response.status(), 401, "{path}");

        let response = client
            .post(&url)
            .bearer_auth(token)
            .header("accept", "application/json, text/event-stream")
            .json(&initialize)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200, "{path}");
        assert_eq!(response.headers()["mcp-protocol-version"], "2025-06-18");
        let body = response.json::<Value>().await.unwrap();
        assert_eq!(body["jsonrpc"], "2.0", "{path}");
        assert_eq!(body["id"], "initialize", "{path}");
        assert_eq!(body["result"]["protocolVersion"], "2025-06-18", "{path}");
        assert_eq!(
            body["result"]["serverInfo"],
            json!({"name": "jait-gateway", "version": "1.0.0"}),
            "{path}"
        );

        for (request, expected_tool) in [
            (
                json!({"jsonrpc":"2.0","id":"list","method":"tools/list"}),
                true,
            ),
            (
                json!({"jsonrpc":"2.0","id":"read","method":"tools/call","params":{"name":"file_read","arguments":{"path":"notes.txt"}}}),
                false,
            ),
        ] {
            let response = client
                .post(&url)
                .bearer_auth(token)
                .header("x-jait-session-id", session_id)
                .json(&request)
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), 200, "{path}");
            let rpc: Value = response.json().await.unwrap();
            assert_eq!(rpc["id"], request["id"], "{rpc}");
            if expected_tool {
                assert!(
                    rpc["result"]["tools"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|tool| tool["name"] == "file_read"),
                    "{rpc}"
                );
            } else {
                assert_eq!(rpc["result"]["isError"], false, "{rpc}");
                assert!(
                    rpc["result"]["content"]
                        .to_string()
                        .contains("binary-policy-marker"),
                    "{rpc}"
                );
            }
        }

        for (scope, code, success) in [
            (
                "core",
                r#"let result = call("file.read", #{path: "notes.txt"}); return result.data;"#,
                true,
            ),
            (
                "deferred",
                r#"return call("file.read", #{path: "notes.txt"});"#,
                false,
            ),
            (
                "core",
                r#"return call("tools.execute", #{code: "return 1"});"#,
                false,
            ),
        ] {
            let response = client.post(format!("{url}?toolSet={scope}"))
                .bearer_auth(token).header("x-jait-session-id",session_id)
                .json(&json!({"jsonrpc":"2.0","id":"code","method":"tools/call","params":{"name":"tools_execute","arguments":{"code":code}}}))
                .send().await.unwrap().error_for_status().unwrap().json::<Value>().await.unwrap();
            assert_eq!(response["result"]["isError"], !success, "{response}");
            assert_eq!(
                response["result"]["content"]
                    .to_string()
                    .contains("binary-policy-marker"),
                success,
                "{response}"
            );
            if !success {
                assert!(
                    response["result"]["content"]
                        .to_string()
                        .contains("Unavailable tool"),
                    "{response}"
                );
            }
        }

        let initialized = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
        let response = client.post(&url).json(&initialized).send().await.unwrap();
        assert_eq!(response.status(), 401, "{path}");

        for requested_version in [None, Some("2025-06-18")] {
            let mut request = client.post(&url).bearer_auth(token).json(&initialized);
            if let Some(version) = requested_version {
                request = request.header("mcp-protocol-version", version);
            }
            let response = request.send().await.unwrap();
            assert_eq!(response.status(), 202, "{path}");
            assert_eq!(
                response
                    .headers()
                    .get("mcp-protocol-version")
                    .and_then(|value| value.to_str().ok()),
                Some(requested_version.unwrap_or("2025-03-26")),
                "{path}"
            );
            assert!(response.bytes().await.unwrap().is_empty(), "{path}");
        }
    }
}

#[tokio::test]
async fn update_activation_is_unavailable_through_the_binary() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let register = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap();
    assert_eq!(register.status(), 200);
    let register = register.json::<Value>().await.unwrap();
    let owner = register["access_token"].as_str().unwrap();
    for path in [
        "/api/update/check",
        "/api/update/changelog",
        "/api/mobile-update/check?currentVersion=1.0.0",
    ] {
        let response = client
            .get(format!("{}{path}", gateway.base))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 401, "{path} must require authentication");
    }
    let url = format!("{}/api/update/apply", gateway.base);
    assert_eq!(
        client
            .post(&url)
            .json(&json!({"version":"1.2.3"}))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    let response = client
        .post(&url)
        .bearer_auth(owner)
        .json(&json!({"version":"1.2.3"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 409);
    let body = response.json::<Value>().await.unwrap();
    assert!(body["error"].as_str().unwrap().contains("systemd-managed"));
}

/// The release-note and mobile APK checks read GitHub through the gateway's
/// outbound client. A local proxy that refuses every tunnel keeps the test
/// offline while proving which upstream each route asks for and that a failed
/// upstream maps to the same 502 bodies as the TypeScript routes.
#[tokio::test]
async fn release_routes_report_upstream_failures_through_the_binary() {
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let proxy = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy_url = format!("http://{}", proxy.local_addr().unwrap());
    let tunnels = Arc::new(Mutex::new(Vec::<String>::new()));
    let seen = Arc::clone(&tunnels);
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = proxy.accept().await {
            let seen = Arc::clone(&seen);
            tokio::spawn(async move {
                let mut request = Vec::new();
                let mut buffer = [0_u8; 1024];
                while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                    match stream.read(&mut buffer).await {
                        Ok(0) | Err(_) => return,
                        Ok(read) => request.extend_from_slice(&buffer[..read]),
                    }
                }
                let line = String::from_utf8_lossy(&request)
                    .lines()
                    .next()
                    .unwrap_or("")
                    .to_owned();
                seen.lock().unwrap().push(line);
                let _ = stream
                    .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n")
                    .await;
            });
        }
    });

    let gateway = Gateway::start_with_env(
        |_| None,
        &[("HTTPS_PROXY", &proxy_url), ("https_proxy", &proxy_url)],
    );
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .no_proxy()
        .build()
        .unwrap();
    let owner: Value = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let owner = owner["access_token"].as_str().unwrap();

    for (path, error) in [
        (
            "/api/update/changelog?from=1.0.0&to=1.2.0",
            "Failed to fetch release notes",
        ),
        (
            "/api/update/changelog?limit=15",
            "Failed to fetch release notes",
        ),
        (
            "/api/mobile-update/check?currentVersion=1.0.0",
            "Failed to check for updates",
        ),
    ] {
        let url = format!("{}{path}", gateway.base);
        let before = tunnels.lock().unwrap().len();
        let anonymous = client.get(&url).send().await.unwrap();
        assert_eq!(anonymous.status(), 401, "{path}");
        assert_eq!(
            tunnels.lock().unwrap().len(),
            before,
            "{path} reached GitHub without authentication"
        );

        let response = client.get(&url).bearer_auth(owner).send().await.unwrap();
        assert_eq!(response.status(), 502, "{path}");
        let body = response.json::<Value>().await.unwrap();
        assert_eq!(body["error"], error, "{path}");
        assert!(
            body["detail"]
                .as_str()
                .is_some_and(|detail| !detail.is_empty()),
            "{path}: {body}"
        );
        assert_eq!(
            body.as_object().unwrap().len(),
            2,
            "{path} must only report error and detail: {body}"
        );
        let tunnels = tunnels.lock().unwrap();
        assert!(tunnels.len() > before, "{path} did not reach GitHub");
        assert!(
            tunnels[before..]
                .iter()
                .all(|line| line.starts_with("CONNECT api.github.com:443 ")),
            "{path}: {tunnels:?}"
        );
    }
}

// The real Codex account is absent in the isolated gateway. These cases
// exercise profile ownership without starting a provider or reading credentials.
fn gateway_with_persona_provider() -> Gateway {
    Gateway::start_with_env(
        |_| None,
        &[(
            "JAIT_ACP_PROVIDERS",
            r#"[{"id":"codex","command":"/bin/false","auth":false}]"#,
        )],
    )
}

#[tokio::test]
async fn unconfigured_persona_provider_is_rejected_without_saving_a_profile() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let owner: Value = client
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
    let token = owner["access_token"].as_str().unwrap();
    let profiles = format!("{}/api/persona-agents", gateway.base);
    let response = client
        .put(format!("{profiles}/helper"))
        .bearer_auth(token)
        .json(&json!({
            "name":"Helper", "persona":"Help the owner", "avatar":"Nova", "providerId":"codex",
            "requiresApproval":false, "paused":false, "repositoryIds":[], "skillIds":[],
            "allowedTools":[], "schedule":{"kind":"adaptive", "rules":""},
            "notificationChannels":[], "notificationEvents":[]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 400);
    assert_eq!(
        response.json::<Value>().await.unwrap(),
        json!({"error":"Invalid agent profile"})
    );
    let listing: Value = client
        .get(&profiles)
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(listing["agents"], json!([]));
}

#[tokio::test]
async fn persona_agent_chat_through_the_binary() {
    let gateway = gateway_with_persona_provider();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let base = &gateway.base;
    let open_url = format!("{base}/api/persona-agents/helper/chat");
    let register = |body: Value| {
        client
            .post(format!("{base}/api/auth/register"))
            .json(&body)
            .send()
    };
    let owner: Value = register(json!({"username":"owner", "password":"owner-pass-123"}))
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let owner = owner["access_token"].as_str().unwrap();
    let invitation: Value = client
        .post(format!("{base}/api/auth/invitations"))
        .bearer_auth(owner)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let other: Value = register(json!({
        "username":"other", "password":"other-pass-123", "invitation":invitation["invitation"]
    }))
    .await
    .unwrap()
    .error_for_status()
    .unwrap()
    .json()
    .await
    .unwrap();
    let other = other["access_token"].as_str().unwrap();
    let profile_url = format!("{base}/api/persona-agents/helper");
    let profile = json!({
        "name":"Helper", "persona":"Help the owner", "avatar":"Nova", "providerId":"codex",
        "requiresApproval":false, "paused":false, "repositoryIds":[], "skillIds":[],
        "allowedTools":[], "schedule":{"kind":"adaptive", "rules":""},
        "notificationChannels":[], "notificationEvents":[], "chatThreadId":"legacy",
        "legacyChatThreadIds":["archived", 42], "customField":{"keep":true}
    });
    client
        .put(&profile_url)
        .bearer_auth(owner)
        .json(&profile)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();

    let foreign_save = client
        .put(&profile_url)
        .bearer_auth(other)
        .json(&profile)
        .send()
        .await
        .unwrap();
    assert_eq!(foreign_save.status(), 404);
    assert_eq!(
        foreign_save.json::<Value>().await.unwrap(),
        json!({"error":"Agent profile not found"})
    );

    let unauthorized = client.post(&open_url).send().await.unwrap();
    assert_eq!(unauthorized.status(), 401);
    let open = |token: &str| client.post(&open_url).bearer_auth(token).send();
    let forbidden = open(other).await.unwrap();
    assert_eq!(forbidden.status(), 404);
    assert_eq!(
        forbidden.json::<Value>().await.unwrap(),
        json!({"error":"Agent profile not found"})
    );

    let (first, second) = tokio::join!(open(owner), open(owner));
    let first: Value = first
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let second: Value = second
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(first, second);
    let session_id = first["sessionId"].as_str().unwrap();
    assert_eq!(first, json!({"sessionId":session_id, "projectId":null}));
    let session_url = format!("{base}/api/sessions/{session_id}");
    let session: Value = client
        .get(&session_url)
        .bearer_auth(owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(session["name"], "Chat with Helper");
    let metadata: Value = serde_json::from_str(session["metadata"].as_str().unwrap()).unwrap();
    assert_eq!(metadata["chatPersonaAgentId"], "helper");
    let state: Value = client
        .get(format!("{session_url}/state"))
        .bearer_auth(owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(state["chat.providerRuntimeMode"], "full-access");
    let profiles = || {
        client
            .get(format!("{base}/api/persona-agents"))
            .bearer_auth(owner)
            .send()
    };
    let saved: Value = profiles()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(saved["agents"][0]["chatSessionId"], session_id);
    assert_eq!(saved["agents"][0]["customField"], json!({"keep":true}));
    assert_eq!(
        saved["agents"][0]["legacyChatThreadIds"],
        json!(["archived", "legacy"])
    );

    client
        .post(format!("{session_url}/archive"))
        .bearer_auth(owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let reopened: Value = open(owner)
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_ne!(reopened["sessionId"], first["sessionId"]);
    let saved: Value = profiles()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(saved["agents"][0]["chatSessionId"], reopened["sessionId"]);
    assert_eq!(
        saved["agents"][0]["legacyChatThreadIds"],
        json!(["archived", "legacy"])
    );
}

#[tokio::test]
async fn team_rooms_enforce_thread_ownership_and_persist_messages() {
    let gateway = gateway_with_persona_provider();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let base = &gateway.base;
    assert_eq!(
        client
            .get(format!("{base}/api/team-rooms"))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    let owner: Value = client
        .post(format!("{base}/api/auth/register"))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let owner = owner["access_token"].as_str().unwrap();
    let invitation: Value = client
        .post(format!("{base}/api/auth/invitations"))
        .bearer_auth(owner)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let other: Value = client.post(format!("{base}/api/auth/register"))
        .json(&json!({"username":"other", "password":"owner-pass-123", "invitation":invitation["invitation"]}))
        .send().await.unwrap().json().await.unwrap();
    let other = other["access_token"].as_str().unwrap();
    assert_eq!(
        client
            .put(format!("{base}/api/persona-agents/pa1"))
            .bearer_auth(owner)
            .json(&json!({
                "name": "Helper", "persona": "Help the owner", "avatar": "Nova", "providerId": "codex",
                "requiresApproval": false, "paused": false, "repositoryIds": [], "skillIds": [],
                "allowedTools": [], "schedule": { "kind": "adaptive", "rules": "" },
                "notificationChannels": [], "notificationEvents": []
            }))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    let other_id: String = db
        .query_row("SELECT id FROM users WHERE username='other'", [], |row| {
            row.get(0)
        })
        .unwrap();
    db.execute("INSERT INTO agent_threads (id,user_id,title,provider_id,status,created_at,updated_at) VALUES ('foreign-thread',?1,'Other','test','idle','now','now')", [&other_id]).unwrap();
    let owner_id: String = db
        .query_row("SELECT id FROM users WHERE username='owner'", [], |row| {
            row.get(0)
        })
        .unwrap();
    db.execute("INSERT INTO agent_threads (id,user_id,title,provider_id,status,created_at,updated_at) VALUES ('owned-thread',?1,'Owner','test','idle','now','now')", [&owner_id]).unwrap();
    db.execute(
        "INSERT INTO persona_agents SELECT 'report', user_id, json_set(data,'$.id','report','$.reportsToId','pa1'), 'now' FROM persona_agents WHERE id='pa1'",
        [],
    ).unwrap();
    let collection = format!("{base}/api/team-rooms");
    let direct: Value = client
        .post(format!("{base}/api/persona-agents/pa1/chat"))
        .bearer_auth(owner)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let rejected = client
        .post(&collection)
        .bearer_auth(owner)
        .json(&json!({"agentId":"pa1", "sourceSessionId":direct["sessionId"].as_str().unwrap()}))
        .send()
        .await
        .unwrap();
    assert_eq!(rejected.status(), 400);
    assert_eq!(
        db.query_row("SELECT count(*) FROM team_rooms", [], |row| row
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
    let response = client
        .post(&collection)
        .bearer_auth(owner)
        .json(&json!({"agentId":"pa1", "sourceSessionId":"foreign-thread"}))
        .send()
        .await
        .unwrap();
    assert_eq!(
        response.status(),
        400,
        "foreign thread must not be accepted"
    );
    let response = client
        .post(&collection)
        .bearer_auth(owner)
        .json(&json!({"agentId":"pa1", "sourceSessionId":"owned-thread"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200, "owned thread must be accepted");
    let room: Value = client
        .post(&collection)
        .bearer_auth(owner)
        .json(&json!({"name":"Team", "memberIds":["pa1"]}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let room_id = room["room"]["id"].as_str().expect("room was created");
    let room_url = format!("{collection}/{room_id}");
    assert_eq!(
        client
            .get(&room_url)
            .bearer_auth(other)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    let message_url = format!("{room_url}/messages");
    let payload = json!({"content":"hello", "clientKey":"first", "recipientIds":[]});
    let response = client
        .post(&message_url)
        .bearer_auth(owner)
        .json(&payload)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 201);
    let message: Value = response.json().await.unwrap();
    let repeated: Value = client
        .post(&message_url)
        .bearer_auth(owner)
        .json(&payload)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(message["message"]["id"], repeated["message"]["id"]);
    let loaded: Value = client
        .get(&room_url)
        .bearer_auth(owner)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(loaded["messages"].as_array().unwrap().len(), 1);
    assert_eq!(loaded["messages"][0]["content"], "hello");
    let foreign: Value = client
        .get(&collection)
        .bearer_auth(other)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(foreign["rooms"], json!([]));
}

#[tokio::test]
async fn github_app_mount_rejects_unknown_installations_and_ambiguous_headers() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let list = format!("{}/api/github-apps", gateway.base);
    assert_eq!(client.get(&list).send().await.unwrap().status(), 401);
    let registration: Value = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let token = registration["access_token"].as_str().unwrap();
    let response = client.get(&list).bearer_auth(token).send().await.unwrap();
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["connections"], json!([]));
    assert_eq!(body["configured"], 0);
    let webhook = format!("{}/api/github/apps/webhook", gateway.base);
    let response = client
        .post(&webhook)
        .json(&json!({"installation":{"id":123}}))
        .header("x-hub-signature-256", "sha256=invalid")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 404);
    assert_eq!(
        response.json::<Value>().await.unwrap()["detail"],
        "unknown_github_app"
    );
    let response = client
        .post(&webhook)
        .json(&json!({}))
        .header("x-github-delivery", "first")
        .header("x-github-delivery", "second")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 400);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["detail"], "ambiguous_headers");
}

#[tokio::test]
async fn agent_control_halt_and_resume_are_owner_scoped() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}{path}", gateway.base);
    async fn read_status(client: &reqwest::Client, url: &str, token: Option<&str>) -> Value {
        let expected = if token.is_some() { 200 } else { 401 };
        let request = |builder: reqwest::RequestBuilder| match token {
            Some(token) => builder.bearer_auth(token),
            None => builder,
        };
        let head = request(client.head(url)).send().await.unwrap();
        assert_eq!(head.status(), expected);
        assert_eq!(head.headers()["cache-control"], "private, no-store");
        assert!(head.bytes().await.unwrap().is_empty());
        let response = request(client.get(url)).send().await.unwrap();
        assert_eq!(response.status(), expected);
        assert_eq!(response.headers()["cache-control"], "private, no-store");
        response.json().await.unwrap()
    }
    let status_url = url("/api/agent-control");
    read_status(&client, &status_url, None).await;
    let owner: Value = client
        .post(url("/api/auth/register"))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let owner = owner["access_token"].as_str().unwrap();
    let invite: Value = client
        .post(url("/api/auth/invitations"))
        .bearer_auth(owner)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let other: Value = client.post(url("/api/auth/register"))
        .json(&json!({"username":"other", "password":"owner-pass-123", "invitation":invite["invitation"]}))
        .send().await.unwrap().json().await.unwrap();
    let other = other["access_token"].as_str().unwrap();
    let mut owner_ws = WsClient::connect(&gateway.base, owner).await;
    let mut other_ws = WsClient::connect(&gateway.base, other).await;
    let response = client
        .post(url("/api/agent-control/halt"))
        .bearer_auth(owner)
        .json(&json!({"reason":"  maintenance  "}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let halted: Value = response.json().await.unwrap();
    assert_eq!(halted["state"]["halted"], true);
    assert_eq!(halted["state"]["reason"], "maintenance");
    let event = owner_ws
        .until("agent.halted", Duration::from_secs(2))
        .await
        .expect("owner receives halt event");
    assert_eq!(event["sessionId"], "");
    assert_eq!(event["payload"], halted["state"]);
    assert!(event["timestamp"].as_str().is_some());
    assert!(
        other_ws
            .until("agent.halted", Duration::from_millis(250))
            .await
            .is_none(),
        "halt event leaked to another owner"
    );
    // A reconnect has missed the live halt event. The requested identity in
    // the payload must have no influence on the restored state.
    for (token, expected) in [(owner, true), (other, false)] {
        use jait_gateway::ws::{OpCode, write_client_frame};
        let mut reconnected = WsClient::connect(&gateway.base, token).await;
        reconnected
            .until("session.created", Duration::from_secs(2))
            .await
            .unwrap();
        let request = json!({"type":"resource.subscribe", "payload":{
            "resource":"root:/agent-control", "userId":"untrusted"
        }});
        write_client_frame(
            &mut reconnected.0,
            OpCode::Text,
            request.to_string().as_bytes(),
            [3, 2, 1, 4],
        )
        .await
        .unwrap();
        let snapshot = reconnected
            .until("agent.halted", Duration::from_secs(3))
            .await
            .unwrap();
        assert_eq!(snapshot["sessionId"], "");
        assert_eq!(snapshot["payload"]["halted"], expected);
        if expected {
            assert_eq!(snapshot["payload"], halted["state"]);
        } else {
            assert!(snapshot["payload"]["reason"].is_null());
        }
    }
    assert_eq!(halted["stopped"], 0);
    assert!(halted["stopError"].is_null(), "{halted}");
    let state = read_status(&client, &status_url, Some(other)).await;
    assert_eq!(state["state"]["halted"], false);
    let state = read_status(&client, &status_url, Some(owner)).await;
    assert_eq!(state["state"]["halted"], true);
    let blocked = client
        .post(url("/api/threads"))
        .bearer_auth(owner)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(blocked.status(), 409);
    let body: Value = blocked.json().await.unwrap();
    assert_eq!(body["code"], "agent_halted");
    assert_eq!(body["action"], "create-thread");
    assert_eq!(body["reason"], "maintenance");
    let other_create = client
        .post(url("/api/threads"))
        .bearer_auth(other)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(other_create.status(), 400);
    let resumed: Value = client
        .post(url("/api/agent-control/resume"))
        .bearer_auth(owner)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(resumed["state"]["halted"], false);
    let current = read_status(&client, &status_url, Some(owner)).await;
    assert_eq!(current["state"], resumed["state"]);
    let event = owner_ws
        .until("agent.halted", Duration::from_secs(2))
        .await
        .expect("owner receives resume event");
    assert_eq!(event["payload"], resumed["state"]);
    assert!(
        other_ws
            .until("agent.halted", Duration::from_millis(250))
            .await
            .is_none(),
        "resume event leaked to another owner"
    );
    let after_resume = client
        .post(url("/api/threads"))
        .bearer_auth(owner)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(after_resume.status(), 400);
}

#[tokio::test]
async fn plugin_mount_requires_auth_and_rejects_unknown_plugins() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}{path}", gateway.base);
    assert_eq!(
        client
            .get(url("/api/plugins"))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    let registration: Value = client
        .post(url("/api/auth/register"))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let token = registration["access_token"].as_str().unwrap();
    let response = client
        .get(url("/api/plugins"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.json::<Value>().await.unwrap(), json!([]));
    let response = client
        .post(url("/api/plugins/example/enable"))
        .bearer_auth(token)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 400);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"], "Plugin 'example' not found");
    assert_eq!(
        client
            .get(url("/api/plugins/example"))
            .bearer_auth(token)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
}

#[tokio::test]
async fn plugin_records_are_discovered_configured_disabled_and_uninstalled_through_binary() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}{path}", gateway.base);
    for (method, path) in [
        (reqwest::Method::GET, "/api/plugins"),
        (reqwest::Method::GET, "/api/plugins/demo"),
        (reqwest::Method::GET, "/api/plugins/demo/config"),
        (reqwest::Method::PATCH, "/api/plugins/demo/config"),
        (reqwest::Method::POST, "/api/plugins/demo/disable"),
        (reqwest::Method::DELETE, "/api/plugins/demo"),
    ] {
        let response = client
            .request(method.clone(), url(path))
            .json(&json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 401, "{method} {path}");
    }
    let registration: Value = client
        .post(url("/api/auth/register"))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let token = registration["access_token"].as_str().unwrap().to_owned();
    let call = |method: reqwest::Method, path: &str, body: Option<Value>| {
        let mut request = client.request(method, url(path)).bearer_auth(&token);
        if let Some(body) = body {
            request = request.json(&body);
        }
        async move {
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
    assert_eq!(call(M::GET, "/api/plugins", None).await, (200, json!([])));

    // HOME is the test directory, so Node's default `~/.jait/extensions` is the scan root.
    let extensions = gateway.directory.join(".jait/extensions");
    let manifest = |dir: &str, value: Value| {
        std::fs::create_dir_all(extensions.join(dir)).unwrap();
        std::fs::write(
            extensions.join(dir).join("jait.plugin.json"),
            value.to_string(),
        )
        .unwrap();
    };
    // The entry module would leave a marker if anything executed it.
    let marker = gateway.directory.join("plugin-executed");
    manifest(
        "demo",
        json!({"id":"demo","displayName":"Alpha Demo","version":"1.0.0","description":"First","main":"index.js"}),
    );
    std::fs::write(
        extensions.join("demo/index.js"),
        format!(
            "import fs from 'node:fs'; export default {{ setup() {{ fs.writeFileSync({:?}, 'ran'); }} }};",
            marker.to_string_lossy()
        ),
    )
    .unwrap();
    manifest(
        "beta",
        json!({"id":"@org/beta","displayName":"Beta","version":"2.0.0","author":"Org"}),
    );
    std::fs::write(extensions.join("beta/index.js"), "export default {};\n").unwrap();
    manifest(
        "invalid-id",
        json!({"id":"bad id","displayName":"Bad","version":"1"}),
    );
    manifest(
        "no-version",
        json!({"id":"nover","displayName":"No Version"}),
    );
    std::fs::create_dir_all(extensions.join("broken")).unwrap();
    std::fs::write(extensions.join("broken/jait.plugin.json"), "{not json").unwrap();
    std::fs::write(extensions.join("loose-file"), "not a directory").unwrap();

    let (status, scanned) = call(M::POST, "/api/plugins/scan", None).await;
    assert_eq!(status, 200, "{scanned}");
    let scanned = scanned.as_array().unwrap().clone();
    let ids: Vec<_> = scanned.iter().map(|p| p["id"].as_str().unwrap()).collect();
    assert_eq!(
        ids,
        ["demo", "@org/beta"],
        "ordered by display name: {scanned:?}"
    );
    let demo = &scanned[0];
    assert_eq!(demo["displayName"], "Alpha Demo");
    assert_eq!(demo["version"], "1.0.0");
    assert_eq!(demo["description"], "First");
    assert!(
        demo.get("author").is_none(),
        "absent fields are omitted: {demo}"
    );
    assert!(demo.get("error").is_none(), "{demo}");
    assert_eq!(demo["status"], "installed");
    assert_eq!(demo["config"], json!({}));
    assert_eq!(
        demo["path"],
        extensions.join("demo").to_string_lossy().as_ref()
    );
    assert_eq!(scanned[1]["author"], "Org");
    let installed_at = demo["installedAt"].as_str().unwrap().to_owned();
    assert!(
        installed_at.ends_with('Z') && installed_at.len() == 24,
        "{installed_at}"
    );

    let (status, beta) = call(M::GET, "/api/plugins/%40org%2Fbeta", None).await;
    assert_eq!((status, beta["version"].clone()), (200, json!("2.0.0")));
    assert_eq!(
        call(M::GET, "/api/plugins/demo", None).await,
        (200, demo.clone())
    );

    // Config PATCH is a shallow merge persisted on the record.
    let (status, config) = call(
        M::PATCH,
        "/api/plugins/demo/config",
        Some(json!({"token":"t-1","nested":{"a":1}})),
    )
    .await;
    assert_eq!(
        (status, config),
        (200, json!({"nested":{"a":1},"token":"t-1"}))
    );
    let (status, config) = call(
        M::PATCH,
        "/api/plugins/demo/config",
        Some(json!({"nested":{"b":2},"mode":"fast"})),
    )
    .await;
    assert_eq!(
        (status, config),
        (200, json!({"mode":"fast","nested":{"b":2},"token":"t-1"}))
    );
    assert_eq!(
        call(M::GET, "/api/plugins/demo/config", None).await,
        (200, json!({"mode":"fast","nested":{"b":2},"token":"t-1"}))
    );

    // Scan discovers manifests without executing plugin entry code; enable runs setup().
    assert!(!marker.exists(), "scan must not execute plugin code");
    let (status, enabled) = call(M::POST, "/api/plugins/demo/enable", Some(json!({}))).await;
    assert_eq!(status, 200, "{enabled}");
    let (_, after) = call(M::GET, "/api/plugins/demo", None).await;
    assert_eq!(after["status"], "enabled");
    assert!(marker.exists(), "enabling a plugin executes its setup()");

    let (status, disabled) = call(M::POST, "/api/plugins/demo/disable", Some(json!({}))).await;
    assert_eq!(status, 200, "{disabled}");
    assert_eq!(disabled["status"], "disabled");
    assert_eq!(disabled["config"]["token"], "t-1");

    // A rescan refreshes changed metadata but keeps status, config and install time.
    manifest(
        "demo",
        json!({"id":"demo","displayName":"Alpha Demo 2","version":"1.1.0","author":"Me"}),
    );
    let (status, rescanned) = call(M::POST, "/api/plugins/scan", None).await;
    assert_eq!(status, 200);
    let demo = &rescanned[0];
    assert_eq!(demo["displayName"], "Alpha Demo 2");
    assert_eq!(demo["version"], "1.1.0");
    assert_eq!(demo["author"], "Me");
    assert!(demo.get("description").is_none(), "{demo}");
    assert_eq!(demo["status"], "disabled");
    assert_eq!(demo["config"]["mode"], "fast");
    assert_eq!(demo["installedAt"], installed_at.as_str());

    // Uninstall removes the record only; the extension files stay.
    assert_eq!(
        call(M::DELETE, "/api/plugins/%40org%2Fbeta", None).await,
        (200, json!({"ok":true}))
    );
    assert!(extensions.join("beta/jait.plugin.json").exists());
    let (_, listed) = call(M::GET, "/api/plugins", None).await;
    let ids: Vec<_> = listed
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].clone())
        .collect();
    assert_eq!(ids, [json!("demo")]);
    assert_eq!(
        call(M::GET, "/api/plugins/%40org%2Fbeta", None).await.0,
        404
    );

    // Unknown ids: reads are 404, mutations report the Node error, deletion is idempotent.
    assert_eq!(
        call(M::GET, "/api/plugins/gone", None).await,
        (404, json!({"error":"Plugin not found"}))
    );
    assert_eq!(call(M::GET, "/api/plugins/gone/config", None).await.0, 404);
    for (method, path) in [
        (M::POST, "/api/plugins/gone/disable"),
        (M::POST, "/api/plugins/gone/enable"),
        (M::PATCH, "/api/plugins/gone/config"),
    ] {
        assert_eq!(
            call(method.clone(), path, Some(json!({"x":1}))).await,
            (400, json!({"error":"Plugin 'gone' not found"})),
            "{method} {path}"
        );
    }
    assert_eq!(
        call(M::DELETE, "/api/plugins/gone", None).await,
        (200, json!({"ok":true}))
    );
}

#[tokio::test]
async fn maintenance_routes_enforce_auth_and_read_real_empty_store() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}{path}", gateway.base);
    let unauthorized = client
        .get(url("/api/maintenance/runs"))
        .send()
        .await
        .unwrap();
    assert_eq!(unauthorized.status(), 401);
    let unauthorized_detail = client
        .get(url("/api/maintenance/runs/missing"))
        .send()
        .await
        .unwrap();
    assert_eq!(unauthorized_detail.status(), 401);
    let unauthorized_run = client
        .post(url("/api/maintenance/run"))
        .json(&json!({"repoId":"missing"}))
        .send()
        .await
        .unwrap();
    assert_eq!(unauthorized_run.status(), 401);

    let registered: Value = client
        .post(url("/api/auth/register"))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let token = registered["access_token"].as_str().unwrap();
    let response = client
        .get(url("/api/maintenance/runs?jobId=missing&limit=1"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.json::<Value>().await.unwrap(), json!({"runs":[]}));
    let response = client
        .get(url("/api/maintenance/runs/missing"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 404);
    assert_eq!(
        response.json::<Value>().await.unwrap(),
        json!({"error":"Run not found"})
    );
    let response = client
        .post(url("/api/maintenance/run"))
        .bearer_auth(token)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 400);
    assert_eq!(
        response.json::<Value>().await.unwrap(),
        json!({"error":"repoId is required"})
    );
}

#[tokio::test]
async fn maintenance_reads_persisted_runs_with_node_filter_and_limit() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}{path}", gateway.base);
    let registered: Value = client
        .post(url("/api/auth/register"))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let token = registered["access_token"].as_str().unwrap();
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    for index in 0..150 {
        db.execute(
            "INSERT INTO scheduled_job_runs(id,job_id,status,triggered_by,output,started_at) VALUES(?1,'job-a','completed','maintenance','stored output',?2)",
            rusqlite::params![format!("run-{index:03}"), format!("2026-01-01T00:{:02}:{:02}Z", index / 60, index % 60)],
        ).unwrap();
    }
    db.execute(
        "INSERT INTO scheduled_job_runs(id,job_id,status,triggered_by,started_at) VALUES('other','job-b','failed','manual','2025-01-01T00:00:00Z')",
        [],
    ).unwrap();
    for index in 0..80 {
        db.execute(
            "INSERT INTO scheduled_job_runs(id,job_id,status,triggered_by,started_at) VALUES(?1,'job-b','failed','manual',?2)",
            rusqlite::params![format!("other-{index:03}"), format!("2025-01-01T00:{:02}:{:02}Z", index / 60, index % 60)],
        ).unwrap();
    }
    drop(db);

    let response = client
        .get(url("/api/maintenance/runs?jobId=job-a&limit=200"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    let runs = body["runs"].as_array().unwrap();
    assert_eq!(runs.len(), 150);
    assert_eq!(runs[0]["id"], "run-149");
    assert_eq!(runs[0]["output"], "stored output");

    let response = client
        .get(url("/api/maintenance/runs?jobId=&limit=200"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(
        response.json::<Value>().await.unwrap()["runs"]
            .as_array()
            .unwrap()
            .len(),
        200
    );

    for (query, expected) in [
        ("", 50),
        ("?limit=0", 50),
        ("?limit=-1", 1),
        ("?limit=999", 200),
    ] {
        let response = client
            .get(url(&format!("/api/maintenance/runs{query}")))
            .bearer_auth(token)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let body: Value = response.json().await.unwrap();
        assert_eq!(body["runs"].as_array().unwrap().len(), expected, "{query}");
    }

    async fn read_run_response(
        client: &reqwest::Client,
        url: &str,
        token: Option<&str>,
        status: u16,
    ) -> Value {
        let request = |builder: reqwest::RequestBuilder| match token {
            Some(token) => builder.bearer_auth(token),
            None => builder,
        };
        let head = request(client.head(url)).send().await.unwrap();
        assert_eq!(head.status(), status);
        assert_eq!(head.headers()["cache-control"], "private, no-store");
        assert!(head.bytes().await.unwrap().is_empty());
        let response = request(client.get(url)).send().await.unwrap();
        assert_eq!(response.status(), status);
        assert_eq!(response.headers()["cache-control"], "private, no-store");
        response.json().await.unwrap()
    }
    let stored = url("/api/maintenance/runs/run-149");
    let denied = read_run_response(&client, &stored, None, 401).await;
    assert!(denied.get("run").is_none());
    assert!(!denied.to_string().contains("stored output"));
    let missing = read_run_response(
        &client,
        &url("/api/maintenance/runs/absent"),
        Some(token),
        404,
    )
    .await;
    assert_eq!(missing, json!({"error":"Run not found"}));
    let run = read_run_response(&client, &stored, Some(token), 200).await;
    assert_eq!(run["run"]["jobId"], "job-a");
    assert_eq!(run["run"]["triggeredBy"], "maintenance");
    assert_eq!(run["run"]["output"], "stored output");

    let filtered = url("/api/maintenance/runs?jobId=job-a&limit=200");
    let denied = read_run_response(&client, &filtered, None, 401).await;
    assert!(denied.get("runs").is_none());
    assert!(!denied.to_string().contains("stored output"));
    let empty = read_run_response(
        &client,
        &url("/api/maintenance/runs?jobId=missing&limit=1"),
        Some(token),
        200,
    )
    .await;
    assert_eq!(empty, json!({"runs":[]}));
    let list = read_run_response(&client, &filtered, Some(token), 200).await;
    let runs = list["runs"].as_array().unwrap();
    assert_eq!(runs.len(), 150);
    assert_eq!(runs[0]["id"], "run-149");
    assert_eq!(runs[0]["output"], "stored output");
}

#[cfg(unix)]
#[tokio::test]
async fn maintenance_run_executes_checks_persists_runs_and_creates_proposed_fix_plan() {
    use std::os::unix::fs::PermissionsExt;

    let bin_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../.jait/artifacts/binary-misc-routes-tests")
        .join(format!("maint-bin-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&bin_root).unwrap();
    let bin_root = bin_root.canonicalize().unwrap();
    let script = include_str!("fixtures/offline-commands/bun");
    let bun_path = if let Some(path) = std::env::var_os("JAIT_TEST_MAINTENANCE_BUN") {
        let path = PathBuf::from(path);
        assert_eq!(
            path,
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/offline-commands/bun")
        );
        assert_eq!(std::fs::read(&path).unwrap(), script.as_bytes());
        path
    } else {
        let bun_path = bin_root.join("bun");
        std::fs::write(&bun_path, script).unwrap();
        std::fs::set_permissions(&bun_path, std::fs::Permissions::from_mode(0o755)).unwrap();
        bun_path
    };
    let path_str = format!("{}:/usr/bin:/bin", bun_path.parent().unwrap().display());
    let gateway = Gateway::start_with_env(|_| None, &[("PATH", path_str.as_str())]);
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}{path}", gateway.base);
    let owner: Value = client
        .post(url("/api/auth/register"))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let owner_token = owner["access_token"].as_str().unwrap().to_owned();
    let owner_id = owner["user"]["id"].as_str().unwrap().to_owned();
    let invite: Value = client
        .post(url("/api/auth/invitations"))
        .bearer_auth(&owner_token)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let other: Value = client
        .post(url("/api/auth/register"))
        .json(&json!({
            "username": "other",
            "password": "other-pass-123",
            "invitation": invite["invitation"],
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let other_token = other["access_token"].as_str().unwrap().to_owned();

    let repo_dir = gateway.directory.join("repo-a");
    std::fs::create_dir_all(&repo_dir).unwrap();
    let repo_dir = repo_dir.canonicalize().unwrap();
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    db.execute(
        "INSERT INTO automation_repositories(id,user_id,name,local_path,created_at,updated_at) VALUES('repo-a',?1,'test repo',?2,'2026-01-01','2026-01-01')",
        rusqlite::params![&owner_id, repo_dir.to_str().unwrap()],
    )
    .unwrap();
    drop(db);

    // Foreign user cannot trigger maintenance on another user's repository.
    let forbidden = client
        .post(url("/api/maintenance/run"))
        .bearer_auth(&other_token)
        .json(&json!({"repoId":"repo-a"}))
        .send()
        .await
        .unwrap();
    assert_eq!(forbidden.status(), 500);
    assert_eq!(
        forbidden.json::<Value>().await.unwrap(),
        json!({"error":"Repository not found: repo-a"})
    );

    let mut ws = WsClient::connect(&gateway.base, &owner_token).await;

    // 1. Passing maintenance run persists completed run and broadcasts plan.created summary.
    let pass_resp = client
        .post(url("/api/maintenance/run"))
        .bearer_auth(&owner_token)
        .json(&json!({"repoId":"repo-a"}))
        .send()
        .await
        .unwrap();
    assert_eq!(pass_resp.status(), 200);
    let pass_body: Value = pass_resp.json().await.unwrap();
    assert_eq!(pass_body["message"], "All checks passed", "{pass_body}");
    assert_eq!(pass_body["run"]["allPassed"], true, "{pass_body}");
    assert_eq!(pass_body["run"]["checks"].as_array().unwrap().len(), 3);
    assert!(pass_body["run"]["planId"].is_null(), "{pass_body}");
    let pass_run_id = pass_body["run"]["id"].as_str().unwrap().to_owned();

    let ws_pass = ws
        .until("plan.created", Duration::from_secs(5))
        .await
        .expect("maintenance plan.created broadcast");
    assert_eq!(ws_pass["payload"]["maintenance"], true);
    assert_eq!(ws_pass["payload"]["run"]["id"], pass_run_id);
    assert_eq!(ws_pass["payload"]["run"]["allPassed"], true);

    let stored_pass: Value = client
        .get(url(&format!("/api/maintenance/runs/{pass_run_id}")))
        .bearer_auth(&owner_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(stored_pass["run"]["status"], "completed");

    // 2. Failing test check persists failed run and creates a proposed fix plan.
    std::fs::write(repo_dir.join("fail-tests"), "1").unwrap();
    let fail_resp = client
        .post(url("/api/maintenance/run"))
        .bearer_auth(&owner_token)
        .json(&json!({"repoId":"repo-a"}))
        .send()
        .await
        .unwrap();
    assert_eq!(fail_resp.status(), 200);
    let fail_body: Value = fail_resp.json().await.unwrap();
    assert_eq!(fail_body["run"]["allPassed"], false, "{fail_body}");
    assert_eq!(
        fail_body["message"], "1 check(s) failed — review the plan",
        "{fail_body}"
    );
    let plan_id = fail_body["run"]["planId"].as_str().unwrap().to_owned();
    assert!(!plan_id.is_empty());

    let ws_fail = ws
        .until("plan.created", Duration::from_secs(5))
        .await
        .expect("failed maintenance plan.created broadcast");
    assert_eq!(ws_fail["payload"]["maintenance"], true);
    assert_eq!(ws_fail["payload"]["run"]["planId"], plan_id);

    let plan_resp = client
        .get(url(&format!("/api/plans/{plan_id}")))
        .bearer_auth(&owner_token)
        .send()
        .await
        .unwrap();
    assert_eq!(plan_resp.status(), 200);
    let plan_body: Value = plan_resp.json().await.unwrap();
    let tasks = plan_body["plan"]["tasks"].as_array().unwrap();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0]["title"], "Fix Tests failures");
    assert_eq!(tasks[0]["status"], "proposed");

    let _ = std::fs::remove_dir_all(bin_root);
}

#[tokio::test]
async fn telegram_setup_guide_is_available_locally_through_the_binary() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}{path}", gateway.base);
    let setup = url("/api/channels/telegram/setup");
    assert_eq!(client.get(&setup).send().await.unwrap().status(), 401);

    let registration = client
        .post(url("/api/auth/register"))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap();
    assert_eq!(registration.status(), 200);
    let registration = registration.json::<Value>().await.unwrap();
    let token = registration["access_token"].as_str().unwrap();

    let response = client.get(&setup).bearer_auth(token).send().await.unwrap();
    let status = response.status();
    let guide = response.json::<Value>().await.unwrap();
    assert_eq!(status, 200, "{guide}");
    assert_eq!(guide["link"], "https://t.me/BotFather?text=%2Fnewbot");
    assert_eq!(guide["suggestedName"], "Jait Assistant");
    assert!(
        guide["qr"]
            .as_str()
            .unwrap()
            .starts_with("data:image/png;base64,iVBORw0KGgo")
    );
    let username = guide["suggestedUsername"].as_str().unwrap();
    let slug = username
        .strip_prefix("jait_")
        .unwrap()
        .strip_suffix("_bot")
        .unwrap();
    assert_eq!(slug.len(), 16);
    assert!(
        slug.bytes()
            .all(|byte| matches!(byte, b'a'..=b'z' | b'2'..=b'7'))
    );

    let response = client
        .get(url("/api/channels/unknown/setup"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 404);
}

#[tokio::test]
async fn unavailable_integrations_are_authenticated_and_fail_closed_through_binary() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}{path}", gateway.base);
    assert_eq!(
        client
            .get(url("/api/channels"))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    let start = url("/api/channels/unknown-channel/start");
    assert_eq!(
        client
            .post(&start)
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    let registration = client
        .post(url("/api/auth/register"))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap();
    assert_eq!(registration.status(), 200);
    let body = registration.json::<Value>().await.unwrap();
    let token = body["access_token"].as_str().unwrap();
    let response = client
        .get(url("/api/plugins"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.json::<Value>().await.unwrap(), json!([]));
    let response = client
        .post(&start)
        .bearer_auth(token)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 400);
    assert_eq!(
        response.json::<Value>().await.unwrap()["error"],
        "Channel 'unknown-channel' not found"
    );
    for path in ["/hooks/wake", "/hooks/agent"] {
        assert_eq!(client.post(url(path)).send().await.unwrap().status(), 401);
        let response = client
            .post(url(path))
            .header("x-hook-token", "isolated-hook-secret")
            .json(&json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(response.json::<Value>().await.unwrap()["ok"], true);
    }
}

async fn read_mcp_event(response: &mut reqwest::Response, buffer: &mut Vec<u8>) -> String {
    loop {
        if let Some(end) = buffer.windows(2).position(|bytes| bytes == b"\n\n") {
            let frame = String::from_utf8(buffer.drain(..end + 2).collect()).unwrap();
            return frame;
        }
        buffer.extend_from_slice(&response.chunk().await.unwrap().expect("MCP stream ended"));
        assert!(
            buffer.len() <= 128 * 1024,
            "MCP test frame exceeded its bound"
        );
    }
}

#[tokio::test]
async fn mcp_event_streams_route_requests_only_to_the_open_owner_connection() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(25))
        .build()
        .unwrap();
    let base = &gateway.base;
    let register = |name, invitation: Option<Value>| {
        let client = &client;
        async move {
            let mut input = json!({"username": name, "password":"owner-pass-123"});
            if let Some(invitation) = invitation {
                input["invitation"] = invitation;
            }
            client
                .post(format!("{base}/api/auth/register"))
                .json(&input)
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
                .to_owned()
        }
    };
    let owner = register("owner", None).await;
    let invitation: Value = client
        .post(format!("{base}/api/auth/invitations"))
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
    let other = register("other", Some(invitation["invitation"].clone())).await;

    let mut keepalive = client.get(format!("{base}/mcp")).send().await.unwrap();
    assert_eq!(keepalive.status(), 200);
    assert_eq!(keepalive.headers()["content-type"], "text/event-stream");
    let mut buffer = Vec::new();
    assert_eq!(
        read_mcp_event(&mut keepalive, &mut buffer).await,
        ": connected\n\n"
    );
    let unsupported = client.delete(format!("{base}/mcp")).send().await.unwrap();
    assert_eq!(unsupported.status(), 405);
    assert_eq!(
        unsupported.json::<Value>().await.unwrap(),
        json!({"error":"Session termination not supported"})
    );

    let legacy_url = format!("{base}/mcp/sse");
    assert_eq!(client.get(&legacy_url).send().await.unwrap().status(), 401);
    let mut legacy = client
        .get(&legacy_url)
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap();
    assert_eq!(legacy.status(), 200);
    assert_eq!(legacy.headers()["content-type"], "text/event-stream");
    let mut legacy_buffer = Vec::new();
    let endpoint = loop {
        let frame = read_mcp_event(&mut legacy, &mut legacy_buffer).await;
        if let Some(endpoint) = frame.strip_prefix("event: endpoint\ndata: ") {
            break endpoint.trim().to_owned();
        }
        assert!(frame.starts_with(':'), "{frame}");
    };
    assert!(endpoint.starts_with(&format!("{base}/mcp/messages?clientId=")));
    let request = json!({"jsonrpc":"2.0","id":42,"method":"tools/list"});
    for (token, expected) in [(None, 401), (Some(&other), 400), (Some(&owner), 202)] {
        let mut post = client.post(&endpoint).json(&request);
        if let Some(token) = token {
            post = post.bearer_auth(token);
        }
        assert_eq!(post.send().await.unwrap().status(), expected);
    }
    loop {
        let frame = read_mcp_event(&mut legacy, &mut legacy_buffer).await;
        if frame.starts_with(':') {
            continue;
        }
        let data = frame
            .lines()
            .find_map(|line| line.strip_prefix("data: "))
            .unwrap();
        let reply: Value = serde_json::from_str(data).unwrap();
        assert_eq!(reply["id"], 42, "{reply}");
        assert!(
            reply["result"]["tools"]
                .as_array()
                .unwrap()
                .iter()
                .any(|tool| tool["name"] == "file_read")
        );
        break;
    }
    assert_eq!(
        read_mcp_event(&mut keepalive, &mut buffer).await,
        ": keepalive\n\n"
    );
    drop(legacy);
    let attempts = async {
        loop {
            let response = client
                .post(&endpoint)
                .bearer_auth(&owner)
                .json(&request)
                .send()
                .await
                .unwrap();
            if response.status() == 400 {
                break;
            }
            assert_eq!(response.status(), 202);
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(3), attempts)
        .await
        .expect("closed SSE client remained registered");
}

#[tokio::test]
async fn channel_start_requires_auth_and_rejects_unknown_channels() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}{path}", gateway.base);
    assert_eq!(
        client
            .get(url("/api/channels"))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    let start = url("/api/channels/unknown-channel/start");
    assert_eq!(
        client
            .post(&start)
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    let registration = client
        .post(url("/api/auth/register"))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap();
    assert_eq!(registration.status(), 200);
    let body = registration.json::<Value>().await.unwrap();
    let token = body["access_token"].as_str().unwrap();
    let response = client
        .get(url("/api/channels"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let response = client
        .post(&start)
        .bearer_auth(token)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 400);
    let failure = response.json::<Value>().await.unwrap();
    assert!(failure["error"].is_string());
}
