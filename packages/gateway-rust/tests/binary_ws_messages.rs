//! WebSocket subscription messages through the production binary, plus the owner-scoped
//! terminal controls and consent decisions the composed runtime mounts under supervision.
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::Duration,
};

const WAIT: Duration = Duration::from_secs(10);
const QUIET: Duration = Duration::from_millis(800);

struct Gateway {
    child: Child,
    directory: PathBuf,
    base: String,
}

impl Gateway {
    fn start() -> Self {
        Self::start_with_setup(false, |_| false)
    }

    fn start_with_setup(with_web: bool, use_test_path: impl FnOnce(&Path) -> bool) -> Self {
        Self::start_fixture(with_web, false, use_test_path)
    }

    fn start_fixture(
        with_web: bool,
        watch_fixture: bool,
        use_test_path: impl FnOnce(&Path) -> bool,
    ) -> Self {
        let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/binary-ws-messages-tests")
            .join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&directory).unwrap();
        let directory = directory.canonicalize().unwrap();
        std::fs::write(directory.join("notes.txt"), "binary-policy-marker").unwrap();
        let mut command = Command::new(env!("CARGO_BIN_EXE_jait-gateway"));
        command
            .env_clear()
            .env("HOME", &directory)
            .env("JAIT_RUST_APPLICATION", "1")
            .env("JAIT_RUST_PORT", "0")
            .env("JAIT_RUST_PROJECT_ROOT", &directory)
            .env("JAIT_RUST_DB", directory.join("gateway.sqlite"))
            .env("JWT_SECRET", "isolated-ws-messages-secret")
            .env("HOOK_SECRET", "isolated-hook-secret")
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());
        if watch_fixture {
            command.env("JAIT_RUST_WATCH_GENERATED_ROOT", &directory);
        }
        if with_web {
            let web_dir = directory.join("web");
            std::fs::create_dir(&web_dir).unwrap();
            std::fs::write(web_dir.join("index.html"), "<html>root web app</html>").unwrap();
            command.env("JAIT_WEB_DIR", web_dir);
            command.env("CORS_ORIGIN", "https://jait.example.test");
        }
        if use_test_path(&directory) {
            let path = std::env::var_os("JAIT_TEST_NODE_UPDATE_NPM")
                .map(PathBuf::from)
                .and_then(|path| path.parent().map(Path::to_owned))
                .unwrap_or_else(|| directory.clone());
            command.env("PATH", path);
        }
        let mut child = command.spawn().unwrap();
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

fn http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap()
}

async fn register(
    client: &reqwest::Client,
    base: &str,
    name: &str,
    invitation: Option<Value>,
) -> String {
    let mut body = json!({"username": name, "password": "ws-pass-123"});
    if let Some(invitation) = invitation {
        body["invitation"] = invitation;
    }
    let response = client
        .post(format!("{base}/api/auth/register"))
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    response.json::<Value>().await.unwrap()["access_token"]
        .as_str()
        .unwrap()
        .to_owned()
}

/// Registers a second account through an owner-issued invitation.
async fn register_invited(client: &reqwest::Client, base: &str, owner: &str) -> String {
    let invite = post_json(client, base, "/api/auth/invitations", owner, json!({})).await;
    register(client, base, "other", Some(invite["invitation"].clone())).await
}

async fn post_json(
    client: &reqwest::Client,
    base: &str,
    path: &str,
    token: &str,
    body: Value,
) -> Value {
    let response = client
        .post(format!("{base}{path}"))
        .bearer_auth(token)
        .json(&body)
        .send()
        .await
        .unwrap();
    let status = response.status();
    let text = response.text().await.unwrap();
    assert!(status.is_success(), "{path} -> {status}: {text}");
    serde_json::from_str(&text).unwrap()
}

async fn owned_session(client: &reqwest::Client, base: &str, token: &str, root: &Path) -> String {
    let project = post_json(
        client,
        base,
        "/api/projects",
        token,
        json!({"title": "WS", "rootPath": root, "nodeId": "gateway"}),
    )
    .await;
    let session = post_json(
        client,
        base,
        "/api/sessions",
        token,
        json!({"projectId": project["id"], "projectPath": root}),
    )
    .await;
    session["id"].as_str().unwrap().to_owned()
}

async fn pending_consent(client: &reqwest::Client, base: &str, token: &str) -> String {
    tokio::time::timeout(WAIT, async {
        loop {
            let pending = client
                .get(format!("{base}/api/consent/pending"))
                .bearer_auth(token)
                .send()
                .await
                .unwrap()
                .json::<Value>()
                .await
                .unwrap();
            if let Some(id) = pending["requests"]
                .as_array()
                .and_then(|requests| requests.first())
                .and_then(|request| request["id"].as_str())
            {
                return id.to_owned();
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("tool must request consent")
}

async fn consent_still_pending(
    client: &reqwest::Client,
    base: &str,
    token: &str,
    id: &str,
) -> bool {
    let pending = client
        .get(format!("{base}/api/consent/pending"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    pending.to_string().contains(id)
}

/// Minimal WebSocket client over the gateway's own frame codec.
struct WsClient(tokio::net::TcpStream);

impl WsClient {
    async fn connect(base: &str, token: &str) -> Self {
        let (stream, head) = Self::request_upgrade(base, &format!("/ws?token={token}"), "").await;
        assert!(head.starts_with("HTTP/1.1 101"), "{head}");
        Self(stream)
    }

    async fn request_upgrade(
        base: &str,
        target: &str,
        headers: &str,
    ) -> (tokio::net::TcpStream, String) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let host = base.trim_start_matches("http://");
        let mut stream = tokio::net::TcpStream::connect(host).await.unwrap();
        let request = format!(
            "GET {target} HTTP/1.1\r\nHost: {host}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n{headers}\r\n"
        );
        stream.write_all(request.as_bytes()).await.unwrap();
        let head = tokio::time::timeout(WAIT, async {
            let mut head = Vec::new();
            while !head.ends_with(b"\r\n\r\n") {
                assert!(head.len() < 8192, "unexpectedly large upgrade response");
                head.push(stream.read_u8().await.unwrap());
            }
            String::from_utf8(head).unwrap()
        })
        .await
        .expect("gateway upgrade response timed out");
        (stream, head)
    }

    async fn send(&mut self, value: Value) {
        use jait_gateway::ws::{OpCode, write_client_frame};
        let text = value.to_string();
        write_client_frame(&mut self.0, OpCode::Text, text.as_bytes(), [1, 2, 3, 4])
            .await
            .unwrap();
    }

    /// Next text message, or None if nothing arrives within `wait`.
    async fn next(&mut self, wait: Duration) -> Option<Value> {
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

    async fn until(&mut self, kind: &str, wait: Duration) -> Option<Value> {
        self.until_where(wait, |message| message["type"] == kind)
            .await
    }

    /// Next message accepted by `accept`, skipping the others, or None within `wait`.
    async fn until_where(
        &mut self,
        wait: Duration,
        accept: impl Fn(&Value) -> bool,
    ) -> Option<Value> {
        let deadline = tokio::time::Instant::now() + wait;
        while let Some(left) = deadline.checked_duration_since(tokio::time::Instant::now()) {
            let message = self.next(left).await?;
            if accept(&message) {
                return Some(message);
            }
        }
        None
    }

    /// Collects frames until `done` accepts them or `wait` elapses.
    async fn collect_until(
        &mut self,
        wait: Duration,
        done: impl Fn(&[Value]) -> bool,
    ) -> Vec<Value> {
        let deadline = tokio::time::Instant::now() + wait;
        let mut seen = Vec::new();
        while !done(&seen) {
            let Some(left) = deadline.checked_duration_since(tokio::time::Instant::now()) else {
                break;
            };
            match self.next(left).await {
                Some(message) => seen.push(message),
                None => break,
            }
        }
        seen
    }
}

#[tokio::test]
async fn root_websocket_shares_the_web_port_and_enforces_request_origin() {
    let gateway = Gateway::start_with_setup(true, |_| false);
    let client = http_client();
    let index = client.get(&gateway.base).send().await.unwrap();
    assert_eq!(index.status(), reqwest::StatusCode::OK);
    assert_eq!(index.text().await.unwrap(), "<html>root web app</html>");

    let token = register(&client, &gateway.base, "owner", None).await;
    for (target, origin) in [
        ("/", gateway.base.as_str()),
        ("/ws", "https://jait.example.test"),
    ] {
        let headers = format!("Origin: {origin}\r\nCookie: jait_token={token}\r\n");
        let (stream, head) = WsClient::request_upgrade(&gateway.base, target, &headers).await;
        assert!(head.starts_with("HTTP/1.1 101"), "{head}");
        let mut socket = WsClient(stream);
        assert_eq!(
            socket.until("session.created", WAIT).await.unwrap()["payload"]["authenticated"],
            true
        );
    }
    for target in ["/", "/ws"] {
        let headers =
            format!("Origin: https://untrusted.example.test\r\nCookie: jait_token={token}\r\n");
        let (_, head) = WsClient::request_upgrade(&gateway.base, target, &headers).await;
        assert!(head.starts_with("HTTP/1.1 403"), "{head}");
    }
}

#[tokio::test]
async fn android_root_upgrade_requires_a_live_explicit_account_token() {
    let gateway = Gateway::start_with_setup(true, |_| false);
    let client = http_client();
    let token = register(&client, &gateway.base, "owner", None).await;
    let origin = "https://localhost";
    let target = format!("/?surface=mobile&token={token}");
    let (stream, head) =
        WsClient::request_upgrade(&gateway.base, &target, "Origin: https://localhost\r\n").await;
    assert!(head.starts_with("HTTP/1.1 101"), "{head}");
    let mut socket = WsClient(stream);
    assert_eq!(
        socket.until("session.created", WAIT).await.unwrap()["payload"]["authenticated"],
        true
    );
    socket
        .send(
            json!({"type":"resource.subscribe","payload":{"resource":"root:/streaming-sessions"}}),
        )
        .await;
    assert_eq!(
        socket
            .until("session.streaming-snapshot", WAIT)
            .await
            .unwrap()["payload"]["sessionIds"],
        json!([])
    );
    drop(socket);
    let removed = register_invited(&client, &gateway.base, &token).await;
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    assert_eq!(
        db.execute("DELETE FROM users WHERE username='other'", [])
            .unwrap(),
        1
    );
    for (source, path) in [
        (origin, "/?surface=mobile".into()),
        (origin, "/?surface=mobile&token=".into()),
        (origin, "/?surface=mobile&token=invalid".into()),
        (origin, format!("/?surface=mobile&token={removed}")),
        (origin, format!("/?surface=mobile&token=&token={token}")),
        (origin, format!("/?surface=web&token={token}")),
        (origin, format!("/ws?surface=mobile&token={token}")),
        ("https://other.example", target.clone()),
        ("https://localhost\r\nOrigin: https://other.example", target),
    ] {
        let headers = format!(
            "Origin: {source}\r\nCookie: jait_token={token}\r\nAuthorization: Bearer {token}\r\n"
        );
        let (_, head) = WsClient::request_upgrade(&gateway.base, &path, &headers).await;
        assert!(head.starts_with("HTTP/1.1 403"), "{head}");
    }
}

#[tokio::test]
async fn environment_snapshot_reports_gateway_and_repository_connectivity() {
    let gateway = Gateway::start();
    let client = http_client();
    let base = &gateway.base;
    assert_eq!(
        client
            .get(format!("{base}/api/environment/snapshot"))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    let token = register(&client, base, "owner", None).await;
    for (name, path, device) in [
        ("local", "/local", Value::Null),
        ("gateway", "/gateway", json!("gateway")),
        ("remote", "/remote", json!("absent-node")),
    ] {
        let response = client
            .post(format!("{base}/api/repos"))
            .bearer_auth(&token)
            .json(&json!({"name":name,"localPath":path,"deviceId":device}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
    }
    let filesystem: Value = client
        .get(format!("{base}/api/filesystem/nodes"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let response = client
        .get(format!("{base}/api/environment/snapshot"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    let snapshot = &body["snapshot"];
    let node = &snapshot["nodes"][0];
    assert_eq!(node["id"], "gateway");
    assert_eq!(node["name"], filesystem["nodes"][0]["name"]);
    assert_eq!(node["lifecycle"], "ready");
    assert_eq!(node["capabilities"]["surfaces"], json!(["filesystem"]));
    let connector = snapshot["connectors"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "gateway")
        .unwrap();
    assert_eq!(connector["status"], "ready");
    let repos = snapshot["repositories"].as_array().unwrap();
    let repo = |name: &str| repos.iter().find(|r| r["name"] == name).unwrap();
    assert_eq!(repo("local")["nodeName"], "Gateway");
    assert_eq!(repo("gateway")["nodeName"], node["name"]);
    assert_eq!(repo("gateway")["connected"], true);
    assert_eq!(repo("remote")["nodeName"], Value::Null);
    assert_eq!(repo("remote")["connected"], false);
}

#[tokio::test]
async fn paired_node_hello_reserves_names_and_fences_replacement_teardown() {
    use jait_gateway::ws::{OpCode, read_frame, write_client_frame};

    let gateway = Gateway::start();
    let client = http_client();
    let owner = register(&client, &gateway.base, "owner", None).await;
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    db.execute_batch(
        "INSERT INTO nodes(node_id,name,first_seen_at,last_seen_at,created_at,updated_at,user_id)
         SELECT 'paired', 'Before', 'first', 'old', 'old', 'old', id FROM users;
         INSERT INTO nodes(node_id,name,first_seen_at,last_seen_at,created_at,updated_at,user_id)
         SELECT 'other', 'Ｔａｋｅｎ  Name', 'first', 'old', 'old', 'old', id FROM users;
         INSERT INTO node_permissions(node_id,capability,granted,updated_at)
         VALUES ('paired','terminal',1,'old');",
    )
    .unwrap();
    drop(db);
    let path = "/api/nodes/paired/credential";
    let credential = post_json(&client, &gateway.base, path, &owner, json!({})).await;
    let token = credential["credential"].as_str().unwrap();
    let mut monitor = WsClient::connect(&gateway.base, &owner).await;
    assert_eq!(
        monitor.until("session.created", WAIT).await.unwrap()["payload"]["authenticated"],
        true
    );
    let mut first = WsClient::connect(&gateway.base, token).await;
    assert_eq!(
        first.until("session.created", WAIT).await.unwrap()["payload"]["authenticated"],
        true
    );

    let hello = |id: &str, name: &str, role: &str| {
        json!({"type":"node.hello","payload":{
            "id":id, "name":name, "platform":"linux", "role":role,
            "appVersion":"1.2.3", "capabilities":{"gatewayUpdate":true,"surfaces":["filesystem"]}
        }})
    };
    for (id, role) in [
        ("gateway", "remote"),
        ("other", "remote"),
        ("paired", "gateway"),
    ] {
        first.send(hello(id, "Spare", role)).await;
        assert_eq!(
            first.until("error", WAIT).await.unwrap()["payload"]["code"],
            "NODE_FORBIDDEN"
        );
    }
    for (name, code) in [
        ("Ｍｏｂｉｌｅ", "INVALID_DEVICE_NAME"),
        ("taken name", "DEVICE_NAME_TAKEN"),
    ] {
        first.send(hello("paired", name, "remote")).await;
        let rejected = first.until("node.registration", WAIT).await.unwrap();
        assert_eq!(rejected["payload"]["ok"], false);
        assert_eq!(rejected["payload"]["code"], code);
    }
    first
        .send(hello("paired", "  Ｗｏｒｋ　 Laptop  ", "desktop"))
        .await;
    let updated = monitor.until("node.updated", WAIT).await.unwrap();
    assert_eq!(updated["payload"]["name"], "Work Laptop");
    assert_eq!(updated["payload"]["appVersion"], "1.2.3");
    assert_eq!(updated["payload"]["capabilities"]["gatewayUpdate"], true);
    let event = monitor.until("nodes.permissions", WAIT).await.unwrap();
    let node = event["payload"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["id"] == "paired")
        .unwrap();
    assert_eq!(node["lifecycle"], "ready");
    assert_eq!(node["firstSeenAt"], "first");
    assert_eq!(node["permissions"]["terminal"], true);
    assert_eq!(node["permissions"]["update"], false);

    let mut replacement = WsClient::connect(&gateway.base, token).await;
    assert!(replacement.until("session.created", WAIT).await.is_some());
    replacement
        .send(hello("paired", "Replacement", "remote"))
        .await;
    let updated = monitor.until("node.updated", WAIT).await.unwrap();
    assert_eq!(updated["payload"]["name"], "Replacement");
    assert!(monitor.until("nodes.permissions", WAIT).await.is_some());
    let subscribe_nodes = json!({"type":"resource.subscribe","payload":{"resource":"root:/nodes"}});
    replacement.send(subscribe_nodes.clone()).await;
    assert_eq!(
        replacement.until("error", WAIT).await.unwrap()["payload"]["code"],
        "FORBIDDEN"
    );
    monitor.send(subscribe_nodes.clone()).await;
    let registry = monitor.until("node.registry", WAIT).await.unwrap();
    assert_eq!(registry["sessionId"], "");
    assert_eq!(registry["payload"]["version"], 1);
    chrono::DateTime::parse_from_rfc3339(registry["payload"]["serverTime"].as_str().unwrap())
        .unwrap();
    let nodes = registry["payload"]["nodes"].as_array().unwrap();
    assert_eq!(nodes.len(), 2);
    assert_eq!(nodes[0]["id"], "gateway");
    assert_eq!(nodes[1], updated["payload"]);
    write_client_frame(
        &mut first.0,
        OpCode::Close,
        &1000_u16.to_be_bytes(),
        [1, 2, 3, 4],
    )
    .await
    .unwrap();
    let close = tokio::time::timeout(WAIT, read_frame(&mut first.0, 1 << 20))
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(close.opcode, OpCode::Close);
    assert!(monitor.until("node.disconnected", QUIET).await.is_none());
    monitor.send(json!({"type":"nodes.list"})).await;
    let event = monitor.until("nodes.permissions", WAIT).await.unwrap();
    let node = event["payload"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["id"] == "paired")
        .unwrap();
    assert_eq!(node["lifecycle"], "ready");
    assert_eq!(node["name"], "Replacement");

    assert_eq!(
        client
            .delete(format!("{}{path}", gateway.base))
            .bearer_auth(&owner)
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    let disconnected = monitor.until("node.disconnected", WAIT).await.unwrap();
    assert_eq!(disconnected["payload"]["nodeId"], "paired");
    assert_eq!(disconnected["payload"]["node"]["name"], "Replacement");
    monitor.send(subscribe_nodes).await;
    let registry = monitor.until("node.registry", WAIT).await.unwrap();
    let nodes = registry["payload"]["nodes"].as_array().unwrap();
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0]["id"], "gateway");
    monitor.send(json!({"type":"nodes.list"})).await;
    let event = monitor.until("nodes.permissions", WAIT).await.unwrap();
    let node = event["payload"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["id"] == "paired")
        .unwrap();
    assert_eq!(node["lifecycle"], "disconnected");
    assert_eq!(node["name"], "Replacement");
}

#[tokio::test]
async fn node_update_directory_requires_ownership_and_reports_the_live_grant() {
    let gateway = Gateway::start();
    let client = http_client();
    let owner = register(&client, &gateway.base, "owner", None).await;
    let other = register_invited(&client, &gateway.base, &owner).await;
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    db.execute(
        "INSERT INTO nodes(node_id,first_seen_at,last_seen_at,created_at,updated_at,user_id)
         SELECT 'paired', 'first', 'old', 'old', 'old', id FROM users WHERE username='owner'",
        [],
    )
    .unwrap();
    drop(db);
    let credential_path = "/api/nodes/paired/credential";
    let credential = post_json(&client, &gateway.base, credential_path, &owner, json!({})).await;
    let token = credential["credential"].as_str().unwrap();
    let mut monitor = WsClient::connect(&gateway.base, &owner).await;
    assert!(monitor.until("session.created", WAIT).await.is_some());
    let mut paired = WsClient::connect(&gateway.base, token).await;
    assert!(paired.until("session.created", WAIT).await.is_some());

    let url = format!("{}/api/update/nodes", gateway.base);
    let list = async |token: &str| {
        let response = client.get(&url).bearer_auth(token).send().await.unwrap();
        assert_eq!(response.status(), 200);
        response.json::<Value>().await.unwrap()
    };
    assert_eq!(client.get(&url).send().await.unwrap().status(), 401);
    assert_eq!(
        client
            .get(&url)
            .bearer_auth(token)
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    let empty = json!({"nodes": []});
    assert_eq!(list(&owner).await, empty);
    for gateway_update in [false, true] {
        paired
            .send(json!({"type":"node.hello","payload":{
                "id":"paired", "name":"Test Device", "platform":"linux", "role":"remote",
                "appVersion":"1.2.3", "capabilities":{"gatewayUpdate":gateway_update}
            }}))
            .await;
        assert!(monitor.until("node.updated", WAIT).await.is_some());
        let expected = if gateway_update {
            json!({"nodes":[{"id":"paired","name":"Test Device","appVersion":"1.2.3","online":true,"granted":false}]})
        } else {
            empty.clone()
        };
        assert_eq!(list(&owner).await, expected);
    }
    assert_eq!(list(&other).await, empty);
    monitor
        .send(json!({"type":"nodes.update-permissions","payload":{
            "nodeId":"paired", "grants":{"update":true}
        }}))
        .await;
    assert!(
        monitor
            .until_where(WAIT, |event| {
                event["type"] == "nodes.permissions"
                    && event["payload"]["nodes"].as_array().is_some_and(|nodes| {
                        nodes.iter().any(|node| {
                            node["id"] == "paired" && node["permissions"]["update"] == true
                        })
                    })
            })
            .await
            .is_some()
    );
    assert_eq!(list(&owner).await["nodes"][0]["granted"], true);
    assert_eq!(list(&other).await, empty);
    assert_eq!(
        client
            .delete(format!("{}{credential_path}", gateway.base))
            .bearer_auth(&owner)
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert!(monitor.until("node.disconnected", WAIT).await.is_some());
    assert_eq!(list(&owner).await, empty);
}

#[cfg(unix)]
#[tokio::test]
async fn node_update_apply_checks_authority_and_correlates_replies_through_the_binary() {
    use std::os::unix::fs::PermissionsExt;

    let gateway = Gateway::start_with_setup(false, |directory| {
        let script = include_bytes!("fixtures/offline-commands/npm");
        if let Some(path) = std::env::var_os("JAIT_TEST_NODE_UPDATE_NPM") {
            let path = PathBuf::from(path);
            assert_eq!(
                path,
                Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/offline-commands/npm")
            );
            assert_eq!(std::fs::read(path).unwrap(), script.as_slice());
        } else {
            let npm = directory.join("npm");
            std::fs::write(&npm, script).unwrap();
            std::fs::set_permissions(npm, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        true
    });
    let client = http_client();
    let owner = register(&client, &gateway.base, "owner", None).await;
    let other = register_invited(&client, &gateway.base, &owner).await;
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    db.execute(
        "INSERT INTO nodes(node_id,first_seen_at,last_seen_at,created_at,updated_at,user_id)
         SELECT 'paired', 'first', 'old', 'old', 'old', id FROM users WHERE username='owner'",
        [],
    )
    .unwrap();
    drop(db);
    let credential = post_json(
        &client,
        &gateway.base,
        "/api/nodes/paired/credential",
        &owner,
        json!({}),
    )
    .await;
    let token = credential["credential"].as_str().unwrap();
    let mut monitor = WsClient::connect(&gateway.base, &owner).await;
    let mut paired = WsClient::connect(&gateway.base, token).await;
    let mut unregistered = WsClient::connect(&gateway.base, token).await;
    let url = format!("{}/api/update/nodes/paired/apply", gateway.base);
    let request = |token: &str, version: &str| {
        client
            .post(&url)
            .bearer_auth(token)
            .json(&json!({"version":version}))
    };
    assert_eq!(client.post(&url).send().await.unwrap().status(), 401);
    assert_eq!(request(token, "2.0.0").send().await.unwrap().status(), 401);
    assert_eq!(
        request(&owner, "2.0.0\nx").send().await.unwrap().status(),
        400
    );
    assert_eq!(request(&owner, "2.0.0").send().await.unwrap().status(), 409);

    paired
        .send(json!({"type":"node.hello","payload":{
            "id":"paired", "name":"Test Device", "platform":"linux", "role":"remote",
            "appVersion":"1.0.0", "capabilities":{"gatewayUpdate":true}
        }}))
        .await;
    assert!(monitor.until("node.updated", WAIT).await.is_some());
    assert_eq!(request(&other, "2.0.0").send().await.unwrap().status(), 409);
    assert_eq!(request(&owner, "2.0.0").send().await.unwrap().status(), 403);
    monitor
        .send(json!({"type":"nodes.update-permissions","payload":{
            "nodeId":"paired", "grants":{"update":true}
        }}))
        .await;
    monitor
        .until_where(WAIT, |event| {
            event["type"] == "nodes.permissions"
                && event["payload"]["nodes"].as_array().is_some_and(|nodes| {
                    nodes
                        .iter()
                        .any(|node| node["id"] == "paired" && node["permissions"]["update"] == true)
                })
        })
        .await
        .expect("update grant");
    assert_eq!(request(&owner, "1.5.0").send().await.unwrap().status(), 409);

    let mut pending = tokio::spawn(request(&owner, "2.0.0").send());
    let command = paired
        .until("node.update-request", WAIT)
        .await
        .expect("targeted dispatch");
    assert_eq!(command["sessionId"], "");
    assert_eq!(command["payload"]["version"], "2.0.0");
    let request_id = command["payload"]["requestId"].as_str().unwrap();
    assert_eq!(request(&owner, "2.0.0").send().await.unwrap().status(), 409);
    unregistered
        .send(json!({"type":"node.update-response","payload":{
            "requestId":request_id, "error":"wrong socket"
        }}))
        .await;
    paired
        .send(json!({"type":"node.update-response","payload":{
            "requestId":uuid::Uuid::new_v4().to_string(), "error":"wrong request"
        }}))
        .await;
    assert!(tokio::time::timeout(QUIET, &mut pending).await.is_err());
    paired
        .send(json!({"type":"node.update-response","payload":{
            "requestId":request_id, "result":{"ok":true,"newVersion":"2.0.0"}
        }}))
        .await;
    let response = pending.await.unwrap().unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(
        response.json::<Value>().await.unwrap(),
        json!({"ok":true,"newVersion":"2.0.0","status":"started"})
    );

    let pending = tokio::spawn(request(&owner, "2.0.0").send());
    let command = paired.until("node.update-request", WAIT).await.unwrap();
    paired
        .send(json!({"type":"node.update-response","payload":{
            "requestId":command["payload"]["requestId"], "result":{"ok":true,"newVersion":"1.0.0"}
        }}))
        .await;
    assert_eq!(pending.await.unwrap().unwrap().status(), 502);

    let pending = tokio::spawn(request(&owner, "2.0.0").send());
    paired
        .until("node.update-request", WAIT)
        .await
        .expect("dispatch before revocation");
    monitor
        .send(json!({"type":"nodes.update-permissions","payload":{
            "nodeId":"paired", "grants":{"update":false}
        }}))
        .await;
    let reply = tokio::time::timeout(WAIT, pending)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(reply.status(), 502);
    assert_eq!(request(&owner, "2.0.0").send().await.unwrap().status(), 403);
}

#[tokio::test]
async fn revoking_node_credentials_disconnects_only_that_nodes_sockets() {
    use jait_gateway::ws::{OpCode, read_frame};

    let gateway = Gateway::start();
    let client = http_client();
    let owner = register(&client, &gateway.base, "owner", None).await;
    let other = register_invited(&client, &gateway.base, &owner).await;
    // Pairing is separate from credential issuance. Seed two registered and owned nodes.
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    db.execute_batch(
        "INSERT INTO nodes(node_id,first_seen_at,last_seen_at,created_at,updated_at,user_id)
         SELECT 'paired-' || username,'now','now','now','now',id FROM users",
    )
    .unwrap();
    drop(db);

    let owner_path = "/api/nodes/paired-owner/credential";
    let owner_credential = post_json(&client, &gateway.base, owner_path, &owner, json!({})).await;
    let other_credential = post_json(
        &client,
        &gateway.base,
        "/api/nodes/paired-other/credential",
        &other,
        json!({}),
    )
    .await;
    let owner_token = owner_credential["credential"].as_str().unwrap();
    let mut paired = WsClient::connect(&gateway.base, owner_token).await;
    let mut other_paired = WsClient::connect(
        &gateway.base,
        other_credential["credential"].as_str().unwrap(),
    )
    .await;
    let mut owner_socket = WsClient::connect(&gateway.base, &owner).await;
    for socket in [&mut paired, &mut other_paired, &mut owner_socket] {
        let welcome = socket.until("session.created", WAIT).await.unwrap();
        assert_eq!(welcome["payload"]["authenticated"], true);
    }

    let url = format!("{}{owner_path}", gateway.base);
    assert_eq!(
        client
            .delete(&url)
            .bearer_auth(&other)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    paired.send(json!({"type":"nodes.list"})).await;
    let denied = paired.until("error", WAIT).await.unwrap();
    assert_eq!(denied["payload"]["code"], "FORBIDDEN");

    assert_eq!(
        client
            .delete(&url)
            .bearer_auth(&owner)
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    let close = tokio::time::timeout(WAIT, read_frame(&mut paired.0, 1 << 20))
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(close.opcode, OpCode::Close);
    assert_eq!(close.close_code(), Some(4001));
    assert_eq!(&close.payload[2..], b"Node credential revoked");

    let mut rejected = WsClient::connect(&gateway.base, owner_token).await;
    let error = rejected.until("error", WAIT).await.unwrap();
    assert_eq!(error["payload"]["code"], "UNAUTHORIZED");
    other_paired.send(json!({"type":"nodes.list"})).await;
    let denied = other_paired.until("error", WAIT).await.unwrap();
    assert_eq!(denied["payload"]["code"], "FORBIDDEN");
    owner_socket.send(json!({"type":"nodes.list"})).await;
    assert!(
        owner_socket
            .until("nodes.permissions", WAIT)
            .await
            .is_some()
    );
}

#[tokio::test]
async fn browser_state_persists_and_only_syncs_other_bound_sockets() {
    let gateway = Gateway::start();
    let client = http_client();
    let base = &gateway.base;
    let owner = register(&client, base, "owner", None).await;
    let session = owned_session(&client, base, &owner, &gateway.directory).await;
    let session_url = format!("{base}/api/sessions/{session}");
    let session_record: Value = client
        .get(&session_url)
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let project = session_record["projectId"]
        .as_str()
        .expect("attached project");
    let project_url = format!("{base}/api/projects/{project}/state");
    client
        .patch(&project_url)
        .bearer_auth(&owner)
        .json(&json!({"project.ui": {
            "layout": {"tree": true, "panelSize": 200}, "tabs": ["notes.txt"]
        }}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();

    let mut origin = WsClient::connect(base, &owner).await;
    let mut peer = WsClient::connect(base, &owner).await;
    let mut unbound = WsClient::connect(base, &owner).await;
    for socket in [&mut origin, &mut peer] {
        socket
            .send(json!({"type":"subscribe", "sessionId":session}))
            .await;
        assert!(
            socket
                .until_where(WAIT, |message| {
                    message["type"] == "session.created" && message["sessionId"] == session
                })
                .await
                .is_some()
        );
    }
    let update = json!({"key":"project.layout", "value":{"panelSize":320}});
    unbound
        .send(json!({"type":"ui.state", "payload": {
            "sessionId":session, "key":"project.panel", "value":{"open":true}
        }}))
        .await;
    // An unsupported frame confirms the unbound update was already dispatched.
    unbound.send(json!({"type":"test.barrier"})).await;
    assert!(unbound.until("error", WAIT).await.is_some());
    origin
        .send(json!({"type":"ui.state", "payload": {
            "sessionId":"different-session", "key":"project.panel", "value":{"open":true}
        }}))
        .await;
    let error = origin.until("error", WAIT).await.unwrap();
    assert_eq!(error["payload"]["code"], "SESSION_SCOPE_MISMATCH");
    origin
        .send(json!({"type":"ui.state", "payload":update}))
        .await;
    let sync = peer
        .until("ui.state-sync", WAIT)
        .await
        .expect("bound peer sees the update");
    assert_eq!(sync["sessionId"], session);
    assert_eq!(sync["payload"], update);
    assert!(origin.until("ui.state-sync", QUIET).await.is_none());
    assert!(unbound.until("ui.state-sync", QUIET).await.is_none());

    let project_state: Value = client
        .get(&project_url)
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
        project_state["project.ui"],
        json!({
            "panel": null, "tabs": ["notes.txt"], "layout": {"tree": true, "panelSize": 320},
            "terminal": null, "preview": null,
        })
    );
    let session_state: Value = client
        .get(format!("{session_url}/state"))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(session_state, json!({"project.layout": {"panelSize": 320}}));
}

#[tokio::test]
async fn subscribe_hydrates_only_owned_session_and_project_state() {
    let gateway = Gateway::start();
    let client = http_client();
    let base = &gateway.base;
    let owner = register(&client, base, "owner", None).await;
    let other = register_invited(&client, base, &owner).await;
    let session = owned_session(&client, base, &owner, &gateway.directory).await;
    let foreign_session = owned_session(&client, base, &other, &gateway.directory).await;
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    db.busy_timeout(WAIT).unwrap();
    let project_of = |session: &str| -> String {
        db.query_row(
            "SELECT project_id FROM sessions WHERE id = ?",
            [session],
            |row| row.get(0),
        )
        .unwrap()
    };
    let project = project_of(&session);
    let foreign_project = project_of(&foreign_session);
    db.execute(
        "UPDATE sessions SET project_id = NULL WHERE id = ?",
        [&session],
    )
    .unwrap();
    let mut socket = WsClient::connect(base, &owner).await;
    let mut peer = WsClient::connect(base, &owner).await;

    async fn subscribe(socket: &mut WsClient, session: &str) -> Value {
        socket
            .send(json!({"type":"subscribe", "sessionId":session}))
            .await;
        let message = socket
            .until_where(WAIT, |message| message["sessionId"] == session)
            .await
            .expect("subscription acknowledgement");
        assert_eq!(message["type"], "session.created");
        assert_eq!(message["payload"]["subscribed"], true);
        let snapshot = socket
            .until("ui.full-state", WAIT)
            .await
            .expect("subscription state");
        assert_eq!(snapshot["sessionId"], session);
        snapshot["payload"].clone()
    }

    assert_eq!(subscribe(&mut socket, &session).await, json!({}));
    db.execute(
        "UPDATE sessions SET project_id = ? WHERE id = ?",
        [&project, &session],
    )
    .unwrap();
    db.execute(
        "INSERT INTO session_state (session_id,key,value,updated_at) VALUES (?, 'editor', ?, 'now')",
        [&session, &json!({"path":"notes.txt"}).to_string()],
    ).unwrap();
    for (id, value) in [(&project, "owned"), (&foreign_project, "private")] {
        db.execute(
            "INSERT INTO project_state (project_id,key,value,updated_at) VALUES (?, 'project.ui', ?, 'now')",
            [id, &json!({"panel": value}).to_string()],
        ).unwrap();
    }
    let owned = json!({"editor":{"path":"notes.txt"}, "_project":{
        "id":project, "state":{"project.ui":{"panel":"owned"}}
    }});
    assert_eq!(subscribe(&mut peer, &session).await, owned);
    assert!(socket.until("ui.full-state", QUIET).await.is_none());

    db.execute(
        "UPDATE sessions SET project_id = ? WHERE id = ?",
        [&foreign_project, &session],
    )
    .unwrap();
    db.execute(
        "INSERT INTO session_state (session_id,key,value,updated_at) VALUES (?, '_project', '{}', 'now')",
        [&session],
    ).unwrap();
    assert_eq!(
        subscribe(&mut socket, &session).await,
        json!({"editor":{"path":"notes.txt"}})
    );

    let mut intruder = WsClient::connect(base, &other).await;
    intruder
        .send(json!({"type":"subscribe", "sessionId":session}))
        .await;
    let denied = intruder.until("error", WAIT).await.unwrap();
    assert_eq!(denied["payload"]["code"], "SESSION_FORBIDDEN");
    assert!(intruder.until("ui.full-state", QUIET).await.is_none());

    let snapshot_limit = i64::try_from(jait_gateway::ws::DEFAULT_MAX_MESSAGE_BYTES).unwrap();
    db.execute(
        "UPDATE session_state SET value = zeroblob(?) WHERE session_id = ? AND key = 'editor'",
        rusqlite::params![snapshot_limit, session],
    )
    .unwrap();
    socket
        .send(json!({"type":"subscribe", "sessionId":session}))
        .await;
    assert!(socket.until("session.created", WAIT).await.is_some());
    assert!(socket.until("ui.full-state", QUIET).await.is_none());
}

#[tokio::test]
async fn subscribe_and_resource_messages_are_scoped_through_the_binary() {
    let gateway = Gateway::start();
    let client = http_client();
    let owner = register(&client, &gateway.base, "owner", None).await;
    let other = register_invited(&client, &gateway.base, &owner).await;
    let session_id = owned_session(&client, &gateway.base, &owner, &gateway.directory).await;

    let mut ws = WsClient::connect(&gateway.base, &owner).await;
    ws.send(json!({"type": "subscribe", "sessionId": session_id}))
        .await;
    // The server greets every authenticated socket with an unsolicited session.created
    // (empty sessionId), so the ack is matched by its session.
    let ack = ws
        .until_where(WAIT, |message| {
            message["type"] == "session.created" && message["sessionId"] == session_id.as_str()
        })
        .await
        .expect("owned subscribe is acknowledged");
    assert_eq!(ack["payload"]["subscribed"], true);

    let mut intruder = WsClient::connect(&gateway.base, &other).await;
    intruder
        .send(json!({"type": "subscribe", "sessionId": session_id}))
        .await;
    let refused = intruder
        .until("error", WAIT)
        .await
        .expect("foreign subscribe is refused");
    assert_eq!(refused["payload"]["code"], "SESSION_FORBIDDEN");
    assert!(
        intruder
            .until_where(QUIET, |message| {
                message["type"] == "session.created" && message["sessionId"] == session_id.as_str()
            })
            .await
            .is_none(),
        "foreign subscribe must not be acknowledged"
    );

    ws.send(
        json!({"type": "resource.subscribe", "payload": {"resource": "root:/pending-consents"}}),
    )
    .await;
    let snapshot = ws
        .until("consent.pending-snapshot", WAIT)
        .await
        .expect("pending consent snapshot");
    assert!(snapshot["payload"]["requests"].is_array(), "{snapshot}");

    // resource.unsubscribe sends no acknowledgement, so the next reply belongs to the
    // subscribe that follows it.
    ws.send(
        json!({"type": "resource.unsubscribe", "payload": {"resource": "root:/pending-consents"}}),
    )
    .await;
    ws.send(json!({"type": "subscribe", "sessionId": session_id}))
        .await;
    let next = ws.next(WAIT).await.expect("reply to the following message");
    assert_eq!(next["type"], "session.created", "{next}");
    assert_eq!(next["sessionId"], session_id.as_str(), "{next}");
}

/// Terminal output text that `surface.connected` frames carry for one terminal.
fn terminal_output(frames: &[Value], terminal_id: &str) -> String {
    frames
        .iter()
        .filter(|frame| {
            frame["payload"]["type"] == "terminal.output"
                && frame["payload"]["terminalId"] == terminal_id
        })
        .filter_map(|frame| frame["payload"]["data"].as_str())
        .collect()
}

/// Starting and stopping a surface (here a REST terminal) announces `surface.updated` and
/// `surface.disconnected` to the surface's owner, never to another account (`index.ts`
/// `onSurfaceStarted` / `onSurfaceStopped`).
#[tokio::test]
async fn surface_lifecycle_events_reach_only_the_owner_through_the_binary() {
    let gateway = Gateway::start();
    let client = http_client();
    let owner = register(&client, &gateway.base, "owner", None).await;
    let other = register_invited(&client, &gateway.base, &owner).await;
    let mut owner_ws = WsClient::connect(&gateway.base, &owner).await;
    let mut other_ws = WsClient::connect(&gateway.base, &other).await;
    for socket in [&mut owner_ws, &mut other_ws] {
        socket
            .until("session.created", WAIT)
            .await
            .expect("socket is authenticated");
    }

    let terminal = post_json(
        &client,
        &gateway.base,
        "/api/terminals",
        &owner,
        json!({"nodeId": "gateway"}),
    )
    .await;
    let terminal_id = terminal["id"].as_str().unwrap().to_owned();
    let updated = owner_ws
        .until_where(WAIT, |message| {
            message["type"] == "surface.updated"
                && message["payload"]["surface"]["id"] == terminal_id
        })
        .await
        .expect("the owner hears the terminal start");
    assert_eq!(updated["payload"]["surface"]["type"], "terminal");
    assert_eq!(updated["payload"]["surface"]["state"], "running");

    let status = client
        .delete(format!("{}/api/terminals/{terminal_id}", gateway.base))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .status();
    assert_eq!(status, 200);
    let disconnected = owner_ws
        .until_where(WAIT, |message| {
            message["type"] == "surface.disconnected"
                && message["payload"]["surfaceId"] == terminal_id
        })
        .await
        .expect("the owner hears the terminal stop");
    assert_eq!(disconnected["payload"]["reason"], "user request");
    assert_eq!(disconnected["payload"]["surface"]["id"], terminal_id);

    let leaked = other_ws
        .until_where(QUIET, |message| {
            matches!(
                message["type"].as_str(),
                Some("surface.updated" | "surface.disconnected")
            )
        })
        .await;
    assert!(
        leaked.is_none(),
        "another account saw a surface event: {leaked:?}"
    );
}

/// Drive the same browser RPC boundary as the reference WebSocket control plane.
#[tokio::test]
async fn messenger_browser_bridge_binds_replies_to_the_owner_and_honors_revocation() {
    use jait_gateway::contracts::bounded_json::Utf16Text;
    use jait_gateway::services::messenger_bridge::MessengerBridge;
    use jait_gateway::ws::{OpCode, StaticTokenVerifier, WsHub, WsHubConfig, WsIdentity};
    use std::sync::Arc;

    async fn wait_for_processed_messages(socket: &mut WsClient) {
        use jait_gateway::ws::{read_frame, write_client_frame};
        write_client_frame(&mut socket.0, OpCode::Ping, b"processed", [1, 2, 3, 4])
            .await
            .unwrap();
        tokio::time::timeout(WAIT, async {
            loop {
                let frame = read_frame(&mut socket.0, 1 << 20).await.unwrap().unwrap();
                if frame.opcode == OpCode::Pong && frame.payload == b"processed" {
                    return;
                }
            }
        })
        .await
        .expect("WebSocket must acknowledge the ping after handling earlier messages");
    }

    let bridge = Arc::new(MessengerBridge::new());
    let mut verifier = StaticTokenVerifier::new();
    for user in ["owner", "other"] {
        verifier.insert(
            user,
            WsIdentity {
                user_id: user.into(),
                session_id: None,
                expires_at: u64::MAX,
            },
        );
    }
    let hub = Arc::new(WsHub::new(WsHubConfig {
        token_verifier: Arc::new(verifier),
        messenger: Some(bridge.clone()),
        ..WsHubConfig::default()
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let serving = tokio::spawn({
        let hub = hub.clone();
        async move {
            let (owner, _) = listener.accept().await.unwrap();
            let owner = tokio::spawn({
                let hub = hub.clone();
                async move { hub.serve_connection(owner).await.unwrap() }
            });
            let (other, _) = listener.accept().await.unwrap();
            hub.serve_connection(other).await.unwrap();
            owner.await.unwrap();
        }
    });
    let mut owner_socket = WsClient::connect(&base, "owner").await;
    let mut other_socket = WsClient::connect(&base, "other").await;
    for socket in [&mut owner_socket, &mut other_socket] {
        assert!(socket.until("session.created", WAIT).await.is_some());
    }
    owner_socket
        .send(json!({"type": "messenger.register", "payload": {"enabled": true}}))
        .await;
    wait_for_processed_messages(&mut owner_socket).await;

    let command = json!({"action": "status"});
    let response = bridge.request(Some("owner"), &command, None, None);
    let message = owner_socket.until("messenger.request", WAIT).await.unwrap();
    assert_eq!(message["payload"]["command"], command);
    let request_id = &message["payload"]["requestId"];
    other_socket
        .send(json!({"type": "messenger.result", "payload": {
            "requestId": request_id, "result": {"ok": true, "message": "forged"}
        }}))
        .await;
    wait_for_processed_messages(&mut other_socket).await;
    assert_eq!(bridge.pending_count(), 1);
    owner_socket
        .send(json!({"type": "messenger.result", "payload": {
            "requestId": request_id, "result": {"ok": true, "message": "connected"}
        }}))
        .await;
    let response = tokio::time::timeout(WAIT, response).await.unwrap().unwrap();
    assert!(response.ok);
    assert_eq!(response.message, Utf16Text::from("connected"));
    assert!(
        !bridge
            .request(Some("other"), &command, None, None)
            .await
            .unwrap()
            .ok
    );

    let revoked = bridge.request(Some("owner"), &command, None, None);
    assert!(
        owner_socket
            .until("messenger.request", WAIT)
            .await
            .is_some()
    );
    owner_socket
        .send(json!({"type": "messenger.register", "payload": {"enabled": false}}))
        .await;
    let revoked = tokio::time::timeout(WAIT, revoked).await.unwrap().unwrap();
    assert!(!revoked.ok);
    assert!(!bridge.has_client("owner"));
    assert_eq!(bridge.pending_count(), 0);

    hub.stop();
    tokio::time::timeout(WAIT, serving).await.unwrap().unwrap();
}

/// Run the production application on a socket so the test can advance its Tokio clock.
#[cfg(unix)]
#[tokio::test]
async fn application_idle_reaper_stops_the_terminal_and_notifies_only_its_owner() {
    use jait_gateway::config::GatewayConfig;
    use jait_gateway::runtime::application::{Application, ApplicationConfig};
    use jait_gateway::ws::WsHubConfig;

    let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../.jait/artifacts/binary-ws-messages-tests")
        .join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir_all(&directory).unwrap();
    let directory = directory.canonicalize().unwrap();
    let mut application = Application::bind_with_settings_chat(
        GatewayConfig {
            address: "127.0.0.1:0".parse().unwrap(),
            allow_non_loopback: false,
        },
        ApplicationConfig {
            database_path: directory.join("gateway.sqlite"),
            project_root: directory.clone(),
            jwt_secret: "isolated-terminal-reaper-secret".into(),
            cors_origin: String::new(),
            auth_origin: None,
            auth_oidc: None,
            web_root: None,
            health: None,
        },
    )
    .await
    .unwrap();
    application
        .mount_websocket(
            WsHubConfig {
                heartbeat_interval: Duration::from_secs(3600),
                heartbeat_timeout: Duration::from_secs(3600),
                ..WsHubConfig::default()
            },
            std::num::NonZeroUsize::new(8).unwrap(),
            Duration::from_secs(5),
        )
        .unwrap();
    let base = format!("http://{}", application.local_addr().unwrap());
    let (stop, shutdown) = tokio::sync::oneshot::channel();
    let serving = tokio::spawn(application.serve(async {
        let _ = shutdown.await;
    }));

    let client = http_client();
    let owner = register(&client, &base, "owner", None).await;
    let other = register_invited(&client, &base, &owner).await;
    let mut owner_socket = WsClient::connect(&base, &owner).await;
    let mut other_socket = WsClient::connect(&base, &other).await;
    for socket in [&mut owner_socket, &mut other_socket] {
        assert!(socket.until("session.created", WAIT).await.is_some());
    }
    let terminal = post_json(
        &client,
        &base,
        "/api/terminals",
        &owner,
        json!({"nodeId": "gateway"}),
    )
    .await;
    let id = terminal["id"].as_str().unwrap();
    let terminal_status = || async {
        client
            .get(format!("{base}/api/terminals/{id}"))
            .bearer_auth(&owner)
            .send()
            .await
            .unwrap()
            .status()
    };
    let disconnects_terminal = |message: &Value| {
        message["type"] == "surface.disconnected" && message["payload"]["surfaceId"] == id
    };

    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(29 * 60)).await;
    tokio::time::resume();
    assert_eq!(terminal_status().await, 200);

    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(2 * 60)).await;
    tokio::time::resume();
    let disconnected = owner_socket
        .until_where(WAIT, disconnects_terminal)
        .await
        .expect("the application idle sweep sends the owner a disconnect");
    assert_eq!(disconnected["payload"]["reason"], "idle timeout");
    assert_eq!(terminal_status().await, 404);
    assert!(
        other_socket
            .until_where(QUIET, disconnects_terminal)
            .await
            .is_none()
    );
    assert!(
        owner_socket
            .until_where(QUIET, disconnects_terminal)
            .await
            .is_none()
    );

    drop((owner_socket, other_socket));
    stop.send(()).unwrap();
    tokio::time::timeout(WAIT, serving)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    std::fs::remove_dir_all(directory).unwrap();
}

#[tokio::test]
async fn filesystem_changes_reach_each_session_sharing_a_root() {
    let gateway = Gateway::start_fixture(false, true, |_| false);
    let client = http_client();
    let owner = register(&client, &gateway.base, "owner", None).await;
    let root = gateway.directory.join("shared");
    let other = gateway.directory.join("other");
    std::fs::create_dir(&root).unwrap();
    std::fs::create_dir(&other).unwrap();
    let mut listeners = Vec::new();
    for _ in 0..2 {
        let session = post_json(&client, &gateway.base, "/api/sessions", &owner, json!({})).await;
        let id = session["id"].as_str().unwrap();
        let mut socket = WsClient::connect(&gateway.base, &owner).await;
        socket
            .send(json!({"type":"subscribe","sessionId":id}))
            .await;
        socket
            .until_where(WAIT, |m| {
                m["type"] == "session.created" && m["sessionId"] == id
            })
            .await
            .expect("subscribed");
        let project = post_json(
            &client,
            &gateway.base,
            "/api/project/open",
            &owner,
            json!({"path":root,"sessionId":id}),
        )
        .await;
        listeners.push((
            socket,
            id.to_owned(),
            project["surfaceId"].as_str().unwrap().to_owned(),
        ));
    }
    assert_ne!(listeners[0].2, listeners[1].2);
    let changed = |m: &Value, path: &str| {
        m["type"] == "fs.changes"
            && m["payload"]["changes"]
                .as_array()
                .is_some_and(|events| events.iter().any(|e| e["path"] == path))
    };
    for (socket, session, surface) in &mut listeners {
        // The initial snapshot is asynchronous. Keep writing until delivery confirms readiness.
        let deadline = tokio::time::Instant::now() + WAIT;
        for revision in 0.. {
            assert!(
                tokio::time::Instant::now() < deadline,
                "missing event for {session}"
            );
            std::fs::write(root.join("both.txt"), revision.to_string()).unwrap();
            if let Some(message) = socket
                .until_where(Duration::from_millis(300), |m| changed(m, "both.txt"))
                .await
            {
                assert_eq!(message["sessionId"], session.as_str());
                assert_eq!(message["payload"]["surfaceId"], surface.as_str());
                break;
            }
        }
    }
    let (mut second, session, surface) = listeners.pop().unwrap();
    let (mut first, first_session, _) = listeners.pop().unwrap();
    post_json(
        &client,
        &gateway.base,
        "/api/project/open",
        &owner,
        json!({"path":other,"sessionId":first_session}),
    )
    .await;
    std::fs::write(root.join("second.txt"), "still watched").unwrap();
    let message = second
        .until_where(WAIT, |m| changed(m, "second.txt"))
        .await
        .unwrap();
    assert_eq!(message["sessionId"], session);
    assert_eq!(message["payload"]["surfaceId"], surface);
    assert!(
        first
            .until_where(QUIET, |m| changed(m, "second.txt"))
            .await
            .is_none()
    );
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn filesystem_watch_withholds_changes_after_source_restriction_through_the_binary() {
    use std::os::unix::fs::MetadataExt;

    let gateway = Gateway::start_fixture(false, true, |_| false);
    let client = http_client();
    let owner = register(&client, &gateway.base, "owner", None).await;
    let other = register_invited(&client, &gateway.base, &owner).await;
    let mut listeners = Vec::new();
    let changed = |message: &Value, path: &str| {
        message["type"] == "fs.changes"
            && message["payload"]["changes"]
                .as_array()
                .is_some_and(|events| events.iter().any(|event| event["path"] == path))
    };
    for (account, token) in [("owner", &owner), ("other", &other)] {
        let root = gateway.directory.join(account);
        std::fs::create_dir(&root).unwrap();
        let session = owned_session(&client, &gateway.base, token, &root).await;
        let mut socket = WsClient::connect(&gateway.base, token).await;
        socket
            .send(json!({"type":"subscribe","sessionId":session}))
            .await;
        socket
            .until_where(WAIT, |message| {
                message["type"] == "session.created" && message["sessionId"] == session
            })
            .await
            .expect("watch session subscribed");
        let project = post_json(
            &client,
            &gateway.base,
            "/api/project/open",
            token,
            json!({"path":root,"sessionId":session}),
        )
        .await;
        let deadline = tokio::time::Instant::now() + WAIT;
        for revision in 0.. {
            assert!(
                tokio::time::Instant::now() < deadline,
                "watch did not start"
            );
            std::fs::write(root.join("observed.txt"), revision.to_string()).unwrap();
            if let Some(message) = socket
                .until_where(Duration::from_millis(300), |message| {
                    changed(message, "observed.txt")
                })
                .await
            {
                assert_eq!(message["sessionId"], session);
                assert_eq!(message["payload"]["surfaceId"], project["surfaceId"]);
                break;
            }
        }
        listeners.push((socket, session, root));
    }

    let (mut other_socket, other_session, other_root) = listeners.pop().unwrap();
    let (mut owner_socket, owner_session, owner_root) = listeners.pop().unwrap();
    let source = owner_root.join("observed.txt");
    let metadata = std::fs::metadata(&source).unwrap();
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    assert_eq!(
        db.execute(
            "INSERT INTO project_source_restrictions
             (user_id, project_id, source_path, is_directory, device, inode)
             SELECT user_id, project_id, ?1, 0, ?2, ?3 FROM sessions WHERE id = ?4",
            rusqlite::params![
                source.to_str().unwrap(),
                metadata.dev() as i64,
                metadata.ino() as i64,
                owner_session,
            ],
        )
        .unwrap(),
        1
    );
    std::fs::rename(source, owner_root.join("withheld.txt")).unwrap();
    std::fs::write(other_root.join("allowed.txt"), "allowed change").unwrap();
    let notification = other_socket
        .until_where(WAIT, |message| changed(message, "allowed.txt"))
        .await
        .expect("the other owner still receives allowed changes");
    assert_eq!(notification["sessionId"], other_session);
    assert!(
        owner_socket
            .until_where(QUIET, |message| changed(message, "withheld.txt")
                || changed(message, "allowed.txt"))
            .await
            .is_none()
    );
}

#[tokio::test]
async fn filesystem_changes_follow_the_owned_surface_through_the_binary() {
    let gateway = Gateway::start_fixture(false, true, |_| false);
    let client = http_client();
    let first_root = gateway.directory.join("first-project");
    let second_root = gateway.directory.join("second-project");
    for root in [&first_root, &second_root] {
        std::fs::create_dir(root).unwrap();
    }
    let owner = register(&client, &gateway.base, "owner", None).await;
    let other = register_invited(&client, &gateway.base, &owner).await;
    let session = post_json(&client, &gateway.base, "/api/sessions", &owner, json!({})).await;
    let session_id = session["id"].as_str().unwrap();
    let mut subscribed = WsClient::connect(&gateway.base, &owner).await;
    let mut unsubscribed = WsClient::connect(&gateway.base, &owner).await;
    let mut stranger = WsClient::connect(&gateway.base, &other).await;
    subscribed
        .send(json!({"type":"subscribe", "sessionId":session_id}))
        .await;
    let ack = subscribed
        .until_where(WAIT, |message| {
            message["type"] == "session.created" && message["sessionId"] == session_id
        })
        .await
        .expect("owner's subscription is acknowledged");
    assert_eq!(ack["payload"]["subscribed"], true);
    stranger
        .send(json!({"type":"subscribe", "sessionId":session_id}))
        .await;
    let error = stranger
        .until("error", WAIT)
        .await
        .expect("foreign subscription is refused");
    assert_eq!(error["payload"]["code"], "SESSION_FORBIDDEN");
    unsubscribed
        .until("session.created", WAIT)
        .await
        .expect("owner's other socket is authenticated");

    let mut surface_ids = Vec::new();
    for (root, filename) in [(&first_root, "first.txt"), (&second_root, "second.txt")] {
        let opened = post_json(
            &client,
            &gateway.base,
            "/api/project/open",
            &owner,
            json!({"path": root, "sessionId": session_id}),
        )
        .await;
        let surface_id = opened["surfaceId"].as_str().unwrap();
        if let Some(previous_id) = surface_ids.last() {
            subscribed
                .until_where(WAIT, |message| {
                    message["type"] == "surface.disconnected"
                        && message["payload"]["surfaceId"] == *previous_id
                })
                .await
                .expect("reopening stops the previous surface");
            std::fs::write(first_root.join("after-replacement.txt"), "out of scope").unwrap();
        }

        // The watcher takes its initial snapshot off the request path. Keep changing
        // the fixture until an observable event confirms that the watcher is ready.
        let deadline = tokio::time::Instant::now() + WAIT;
        for attempt in 0.. {
            assert!(
                tokio::time::Instant::now() < deadline,
                "no change for {filename}"
            );
            std::fs::write(root.join(filename), format!("revision {attempt}")).unwrap();
            if let Some(message) = subscribed
                .until("fs.changes", Duration::from_millis(250))
                .await
            {
                assert_eq!(message["sessionId"], session_id);
                assert_eq!(message["payload"]["surfaceId"], surface_id);
                let changes = message["payload"]["changes"].as_array().unwrap();
                assert!(
                    changes.iter().any(|change| {
                        change["path"] == filename
                            && matches!(change["type"].as_str(), Some("created" | "updated"))
                    }),
                    "unexpected changes: {changes:?}"
                );
                break;
            }
        }
        surface_ids.push(surface_id.to_owned());
    }
    assert_ne!(surface_ids[0], surface_ids[1]);
    for socket in [&mut stranger, &mut unsubscribed] {
        assert!(socket.until("fs.changes", QUIET).await.is_none());
    }
    assert!(
        subscribed
            .until_where(QUIET, |message| {
                message["type"] == "fs.changes" && message["payload"]["surfaceId"] == surface_ids[0]
            })
            .await
            .is_none()
    );
}

/// The composed runtime mounts WebSocket terminal controls under supervision. The owner's
/// subscribed socket gets the output of its input and resize, while a second account can
/// neither drive the terminal nor read what it prints.
#[tokio::test]
async fn terminal_controls_are_owner_scoped_through_the_binary() {
    let gateway = Gateway::start();
    let client = http_client();
    let owner = register(&client, &gateway.base, "owner", None).await;
    let other = register_invited(&client, &gateway.base, &owner).await;
    let terminal = post_json(
        &client,
        &gateway.base,
        "/api/terminals",
        &owner,
        json!({"nodeId": "gateway"}),
    )
    .await;
    let terminal_id = terminal["id"].as_str().unwrap().to_owned();

    let mut owner_ws = WsClient::connect(&gateway.base, &owner).await;
    owner_ws
        .send(json!({"type": "terminal.subscribe", "terminalId": terminal_id}))
        .await;
    owner_ws
        .until("surface.connected", WAIT)
        .await
        .expect("terminal subscribe is processed");
    owner_ws
        .send(
            json!({"type": "terminal.resize", "terminalId": terminal_id, "cols": 100, "rows": 30}),
        )
        .await;
    owner_ws
        .send(json!({
            "type": "terminal.input",
            "terminalId": terminal_id,
            "data": "echo ws-$((40+2)) dim-$(unset COLUMNS LINES; stty size | tr ' ' x)\n",
        }))
        .await;
    let frames = owner_ws
        .collect_until(WAIT, |seen| {
            terminal_output(seen, &terminal_id).contains("ws-42 dim-30x100")
        })
        .await;
    assert!(
        terminal_output(&frames, &terminal_id).contains("ws-42 dim-30x100"),
        "owner input or resize did not reach the terminal: {frames:?}"
    );

    // The second account cannot drive the terminal, and nothing it types reaches the owner.
    let mut other_ws = WsClient::connect(&gateway.base, &other).await;
    other_ws
        .send(json!({"type": "terminal.subscribe", "terminalId": terminal_id}))
        .await;
    other_ws
        .until("surface.connected", WAIT)
        .await
        .expect("terminal subscribe is processed");
    other_ws
        .send(json!({
            "type": "terminal.input",
            "terminalId": terminal_id,
            "data": "echo intruder-$((6*7))\n",
        }))
        .await;
    tokio::time::sleep(QUIET).await;
    owner_ws
        .send(json!({"type": "terminal.input", "terminalId": terminal_id, "data": "echo owner-$((50+1))\n"}))
        .await;
    let owner_frames = owner_ws
        .collect_until(WAIT, |seen| {
            terminal_output(seen, &terminal_id).contains("owner-51")
        })
        .await;
    let owner_text = terminal_output(&owner_frames, &terminal_id);
    assert!(
        owner_text.contains("owner-51"),
        "owner input stalled: {owner_frames:?}"
    );
    // An executed intruder command would echo its text to the owner's shell first.
    assert!(
        !owner_text.contains("intruder"),
        "another account drove the terminal: {owner_text}"
    );
    let other_frames = other_ws.collect_until(QUIET * 3, |_| false).await;
    assert!(
        terminal_output(&other_frames, &terminal_id).is_empty(),
        "output reached an account that does not own the terminal: {other_frames:?}"
    );

    owner_ws
        .send(json!({"type": "terminal.unsubscribe", "terminalId": terminal_id}))
        .await;
    other_ws
        .send(json!({"type": "terminal.unsubscribe", "terminalId": terminal_id}))
        .await;
}

/// `terminal.output` payloads for one terminal, in arrival order.
fn terminal_output_payloads<'a>(frames: &'a [Value], terminal_id: &str) -> Vec<&'a Value> {
    frames
        .iter()
        .map(|frame| &frame["payload"])
        .filter(|payload| {
            payload["type"] == "terminal.output" && payload["terminalId"] == terminal_id
        })
        .collect()
}

fn is_terminal_output(message: &Value, terminal_id: &str) -> bool {
    message["payload"]["type"] == "terminal.output"
        && message["payload"]["terminalId"] == terminal_id
}

/// A subscriber first receives the output the terminal already printed, tagged with the
/// stream sequence the web client orders by, and live chunks continue that stream without
/// repeating history. A bounded subscribe receives only its command slice. Replay never
/// reaches another account, and a shell exit reports its real status.
#[tokio::test]
async fn terminal_subscribe_replays_buffered_output_in_stream_order() {
    let gateway = Gateway::start();
    let client = http_client();
    let owner = register(&client, &gateway.base, "owner", None).await;
    let other = register_invited(&client, &gateway.base, &owner).await;
    let terminal = post_json(
        &client,
        &gateway.base,
        "/api/terminals",
        &owner,
        json!({"nodeId": "gateway"}),
    )
    .await;
    let terminal_id = terminal["id"].as_str().unwrap().to_owned();
    // Printed while nobody is subscribed, so only a replay can deliver it.
    let ran = post_json(
        &client,
        &gateway.base,
        &format!("/api/terminals/{terminal_id}/execute"),
        &owner,
        json!({"command": "echo replay-$((20+3))"}),
    )
    .await;
    assert!(
        ran["output"].as_str().unwrap_or("").contains("replay-23"),
        "{ran}"
    );

    let mut owner_ws = WsClient::connect(&gateway.base, &owner).await;
    owner_ws
        .send(json!({"type": "terminal.subscribe", "terminalId": terminal_id}))
        .await;
    let replay = owner_ws
        .until_where(WAIT, |message| is_terminal_output(message, &terminal_id))
        .await
        .expect("buffered output is replayed on subscribe")["payload"]
        .clone();
    assert_eq!(replay["replay"], true, "{replay}");
    assert!(
        replay["data"].as_str().unwrap_or("").contains("replay-23"),
        "{replay}"
    );
    let stream_id = format!("terminal:{terminal_id}");
    assert_eq!(replay["streamId"], stream_id.as_str(), "{replay}");
    let replay_seq = replay["seq"].as_u64().expect("replay carries a sequence");

    owner_ws
        .send(json!({
            "type": "terminal.input",
            "terminalId": terminal_id,
            "data": "echo live-$((30+4))\n",
        }))
        .await;
    let frames = owner_ws
        .collect_until(WAIT, |seen| {
            terminal_output(seen, &terminal_id).contains("live-34")
        })
        .await;
    let live_text = terminal_output(&frames, &terminal_id);
    assert!(
        live_text.contains("live-34"),
        "live output stalled: {frames:?}"
    );
    assert!(
        !live_text.contains("replay-23"),
        "history was delivered twice: {live_text}"
    );
    let live = terminal_output_payloads(&frames, &terminal_id);
    let (mut last_seq, mut last_offset) = (replay_seq, 0);
    for payload in &live {
        assert_eq!(payload["streamId"], stream_id.as_str(), "{payload}");
        assert_ne!(payload["replay"], true, "{payload}");
        let seq = payload["seq"]
            .as_u64()
            .expect("live chunks carry a sequence");
        let offset = payload["outputOffset"]
            .as_u64()
            .expect("live chunks carry their end cursor");
        assert!(seq > last_seq, "sequence went backwards: {live:?}");
        assert!(offset > last_offset, "cursor went backwards: {live:?}");
        (last_seq, last_offset) = (seq, offset);
    }

    // A bounded subscribe replays exactly the requested slice, ending at its cursor.
    let chunk = live
        .iter()
        .rev()
        .find(|payload| payload["data"].as_str().unwrap_or("").contains("live-34"))
        .expect("chunk with the live command output");
    let chunk_text = chunk["data"].as_str().unwrap();
    let end = chunk["outputOffset"].as_u64().unwrap();
    let start = end - chunk_text.len() as u64;
    let mut bounded = WsClient::connect(&gateway.base, &owner).await;
    bounded
        .send(json!({
            "type": "terminal.subscribe",
            "terminalId": terminal_id,
            "outputOffset": start,
            "outputEndOffset": end,
        }))
        .await;
    let slice = bounded
        .until_where(WAIT, |message| is_terminal_output(message, &terminal_id))
        .await
        .expect("bounded replay")["payload"]
        .clone();
    assert_eq!(slice["replay"], true, "{slice}");
    assert_eq!(slice["outputOffset"], end, "{slice}");
    let slice_text = slice["data"].as_str().unwrap_or("");
    assert!(
        slice_text.ends_with(chunk_text),
        "{slice} vs {chunk_text:?}"
    );
    assert!(!slice_text.contains("replay-23"), "{slice}");

    // Another account's subscribe is acknowledged but replays nothing.
    let mut other_ws = WsClient::connect(&gateway.base, &other).await;
    other_ws
        .send(json!({"type": "terminal.subscribe", "terminalId": terminal_id}))
        .await;
    let other_frames = other_ws.collect_until(QUIET * 2, |_| false).await;
    assert!(
        terminal_output_payloads(&other_frames, &terminal_id).is_empty(),
        "replay reached an account that does not own the terminal: {other_frames:?}"
    );

    owner_ws
        .send(json!({"type": "terminal.input", "terminalId": terminal_id, "data": "exit 7\n"}))
        .await;
    let exit = owner_ws
        .until_where(WAIT, |message| {
            message["payload"]["type"] == "terminal.exit"
                && message["payload"]["terminalId"] == terminal_id.as_str()
        })
        .await
        .expect("shell exit is reported")["payload"]
        .clone();
    assert_eq!(exit["exitCode"], 7, "{exit}");
}

/// WebSocket consent decisions are the composed HTTP routes' own handler, so they take the
/// same session-ownership check, leased claim and audit. The owner's socket approves or
/// rejects a pending tool call; another account's socket cannot decide it.
#[tokio::test]
async fn consent_decisions_over_ws_are_owner_scoped_through_the_binary() {
    let gateway = Gateway::start();
    let client = http_client();
    let owner = register(&client, &gateway.base, "owner", None).await;
    let other = register_invited(&client, &gateway.base, &owner).await;
    let session_id = owned_session(&client, &gateway.base, &owner, &gateway.directory).await;
    let mut ws = WsClient::connect(&gateway.base, &owner).await;
    let mut other_ws = WsClient::connect(&gateway.base, &other).await;

    let tool_call = |content: &str| {
        let client = client.clone();
        let target = format!("{}/api/tools/execute", gateway.base);
        let token = owner.clone();
        let body = json!({
            "tool": "file.write",
            "sessionId": session_id,
            "input": {"path": "notes.txt", "content": content}
        });
        tokio::spawn(async move {
            client
                .post(target)
                .bearer_auth(token)
                .json(&body)
                .send()
                .await
                .unwrap()
        })
    };
    let notes = || std::fs::read_to_string(gateway.directory.join("notes.txt")).unwrap();

    // Another account's socket cannot approve the owner's request; it stays pending and the
    // file is untouched.
    let approved = tool_call("ws-approved");
    let consent_id = pending_consent(&client, &gateway.base, &owner).await;
    other_ws
        .send(json!({"type": "consent.approve", "requestId": consent_id}))
        .await;
    tokio::time::sleep(QUIET).await;
    assert!(
        consent_still_pending(&client, &gateway.base, &owner, &consent_id).await,
        "another account's WebSocket approve must not decide consent"
    );
    assert_eq!(notes(), "binary-policy-marker");

    // The owner's socket approves it: the waiting tool call resumes and writes the file.
    ws.send(json!({"type": "consent.approve", "requestId": consent_id}))
        .await;
    let response = tokio::time::timeout(WAIT, approved)
        .await
        .expect("a WebSocket approve resumes the tool call")
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(notes(), "ws-approved");
    assert!(!consent_still_pending(&client, &gateway.base, &owner, &consent_id).await);

    // The same split for a rejection: only the owner's socket decides, and a rejected write
    // never reaches the file.
    let rejected = tool_call("ws-rejected");
    let consent_id = pending_consent(&client, &gateway.base, &owner).await;
    other_ws
        .send(json!({"type": "consent.reject", "requestId": consent_id, "reason": "not mine"}))
        .await;
    tokio::time::sleep(QUIET).await;
    assert!(
        consent_still_pending(&client, &gateway.base, &owner, &consent_id).await,
        "another account's WebSocket reject must not decide consent"
    );
    ws.send(json!({"type": "consent.reject", "requestId": consent_id, "reason": "not today"}))
        .await;
    tokio::time::timeout(WAIT, rejected)
        .await
        .expect("a WebSocket reject resumes the tool call")
        .unwrap();
    assert_eq!(
        notes(),
        "ws-approved",
        "a rejected write must not reach the file"
    );
    assert!(!consent_still_pending(&client, &gateway.base, &owner, &consent_id).await);
}

/// The gateway node's capability grants over the socket follow the reference rules. An account
/// that does not own the gateway is refused before anything persists; the owner's grant is
/// broadcast and read back; unknown capabilities are rejected; and the connected gateway cannot
/// be forgotten.
#[tokio::test]
async fn node_grants_over_ws_are_owner_scoped_through_the_binary() {
    let gateway = Gateway::start();
    let client = http_client();
    let owner = register(&client, &gateway.base, "owner", None).await;
    let other = register_invited(&client, &gateway.base, &owner).await;
    let mut owner_ws = WsClient::connect(&gateway.base, &owner).await;
    let mut other_ws = WsClient::connect(&gateway.base, &other).await;
    let entry = |message: &Value| {
        message["payload"]["nodes"]
            .as_array()
            .and_then(|nodes| nodes.iter().find(|node| node["id"] == "gateway").cloned())
    };

    // The live gateway is listed with deny-by-default grants.
    owner_ws.send(json!({"type": "nodes.list"})).await;
    let listed = owner_ws
        .until("nodes.permissions", WAIT)
        .await
        .expect("node snapshot");
    let gateway_node = entry(&listed).expect("the gateway node is listed");
    assert_eq!(gateway_node["lifecycle"], "ready", "{gateway_node}");
    assert_eq!(
        gateway_node["permissions"]["filesystem"], false,
        "{gateway_node}"
    );

    // Another account cannot change the gateway's grants, and nothing persists.
    other_ws
        .send(json!({
            "type": "nodes.update-permissions",
            "payload": {"nodeId": "gateway", "grants": {"filesystem": true}},
        }))
        .await;
    let refused = other_ws
        .until("error", WAIT)
        .await
        .expect("a foreign grant is refused");
    assert_eq!(refused["payload"]["code"], "NODE_FORBIDDEN", "{refused}");
    assert_eq!(
        refused["payload"]["message"], "Authentication or access required",
        "{refused}"
    );

    // The owner's grant is broadcast to its socket and reads back through nodes.get.
    owner_ws
        .send(json!({
            "type": "nodes.update-permissions",
            "payload": {"nodeId": "gateway", "grants": {"filesystem": true, "terminal": 0}, "requestId": "grant"},
        }))
        .await;
    let broadcast = owner_ws
        .until_where(WAIT, |message| {
            message["type"] == "nodes.permissions"
                && entry(message).is_some_and(|node| node["permissions"]["filesystem"] == true)
        })
        .await
        .expect("the owner's grant is broadcast");
    assert_eq!(
        entry(&broadcast).unwrap()["permissions"]["terminal"],
        false,
        "{broadcast}"
    );
    let saved = owner_ws
        .until("nodes.permissions.saved", WAIT)
        .await
        .expect("the requesting socket receives a correlated acknowledgement");
    assert_eq!(saved["payload"]["requestId"], "grant");
    owner_ws
        .send(json!({"type": "nodes.get", "payload": {"nodeId": "gateway"}}))
        .await;
    let fetched = owner_ws
        .until("nodes.permissions", WAIT)
        .await
        .expect("node read");
    assert_eq!(
        fetched["payload"]["nodes"].as_array().map(Vec::len),
        Some(1),
        "{fetched}"
    );
    assert_eq!(
        entry(&fetched).unwrap()["permissions"]["filesystem"],
        true,
        "{fetched}"
    );

    // An unknown capability is rejected instead of being persisted.
    owner_ws
        .send(json!({
            "type": "nodes.update-permissions",
            "payload": {"nodeId": "gateway", "grants": {"telepathy": true}, "requestId": "unknown-capability"},
        }))
        .await;
    let invalid = owner_ws
        .until("error", WAIT)
        .await
        .expect("an unknown capability is refused");
    assert_eq!(invalid["payload"]["requestId"], "unknown-capability");
    assert_eq!(invalid["payload"]["code"], "BAD_REQUEST", "{invalid}");
    assert_eq!(
        invalid["payload"]["message"], "Unknown capability: telepathy",
        "{invalid}"
    );

    // The connected gateway cannot be forgotten, and an account that does not manage it cannot
    // forget it either.
    owner_ws
        .send(json!({"type": "nodes.forget", "payload": {"nodeId": "gateway"}}))
        .await;
    let online = owner_ws
        .until("error", WAIT)
        .await
        .expect("forgetting a connected node is refused");
    assert_eq!(online["payload"]["code"], "NODE_ONLINE", "{online}");
    other_ws
        .send(json!({"type": "nodes.forget", "payload": {"nodeId": "gateway"}}))
        .await;
    let forbidden = other_ws
        .until("error", WAIT)
        .await
        .expect("a foreign forget is refused");
    assert_eq!(
        forbidden["payload"]["code"], "NODE_FORBIDDEN",
        "{forbidden}"
    );
}

#[tokio::test]
async fn project_activity_tracks_committed_chat_start_and_finish_through_the_binary() {
    let release_response = std::sync::Arc::new(tokio::sync::Notify::new());
    let model = axum::Router::new().route(
        "/v1/chat/completions",
        axum::routing::post({
            let release_response = release_response.clone();
            move || async move {
                release_response.notified().await;
                let event = json!({"choices":[{"delta":{"content":"activity fixture reply"},"finish_reason":"stop"}]});
                (
                    [("content-type", "text/event-stream")],
                    format!("data: {event}\n\ndata: [DONE]\n\n"),
                )
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let model_base = format!("http://{}/v1", listener.local_addr().unwrap());
    let model_task = tokio::spawn(async move { axum::serve(listener, model).await.unwrap() });
    let gateway = Gateway::start();
    let base = &gateway.base;
    let client = http_client();
    let owner = register(&client, base, "owner", None).await;
    let settings = client
        .patch(format!("{base}/api/auth/settings"))
        .bearer_auth(&owner)
        .json(
            &json!({"api_keys":{"OPENAI_BASE_URL":model_base,"OPENAI_API_KEY":"test-key"},
            "selected_model":"test-model"}),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(settings.status(), 200);
    let project = post_json(
        &client,
        base,
        "/api/projects",
        &owner,
        json!({"title":"Chat activity","rootPath":gateway.directory,"nodeId":"gateway"}),
    )
    .await;
    let project_id = project["id"].as_str().unwrap();
    let session = post_json(
        &client,
        base,
        "/api/sessions",
        &owner,
        json!({"projectId":project_id}),
    )
    .await;
    let session_id = session["id"].as_str().unwrap();
    let mut socket = WsClient::connect(base, &owner).await;
    assert!(socket.until("session.created", WAIT).await.is_some());
    let request = client
        .post(format!("{base}/api/chat"))
        .bearer_auth(&owner)
        .json(&json!({"sessionId":session_id,"content":"hello"}));
    let chat = tokio::spawn(async move {
        let response = request.send().await.unwrap();
        assert_eq!(response.status(), 200);
        response.text().await.unwrap()
    });
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    for phase in ["started", "finished"] {
        let activity = socket.until("project.activity", WAIT).await.unwrap();
        let (timestamp, turn_state): (String, String) = db
            .query_row(
                "SELECT p.last_active_at, t.state FROM projects p
                 JOIN sessions s ON s.project_id=p.id
                 JOIN rust_chat_turns t ON t.session_id=s.id WHERE s.id=?1",
                [session_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(turn_state, phase);
        assert_eq!(
            activity,
            json!({"type":"project.activity","sessionId":"","timestamp":timestamp,
                "payload":{"projectId":project_id,"lastActiveAt":timestamp}})
        );
        if phase == "started" {
            release_response.notify_one();
        }
    }
    let body = tokio::time::timeout(WAIT, chat).await.unwrap().unwrap();
    assert!(body.contains("activity fixture reply"), "{body}");
    model_task.abort();
}

#[tokio::test]
async fn chat_lifecycle_events_are_ordered_and_owner_scoped_through_the_binary() {
    let gateway = Gateway::start();
    let client = http_client();
    let base = &gateway.base;
    let owner = register(&client, base, "owner", None).await;
    let other = register_invited(&client, base, &owner).await;
    let project = post_json(
        &client,
        base,
        "/api/projects",
        &owner,
        json!({"title":"Chats"}),
    )
    .await;
    let project_id = &project["id"];
    let mut origin = WsClient::connect(base, &owner).await;
    let mut peer = WsClient::connect(base, &owner).await;
    let mut stranger = WsClient::connect(base, &other).await;
    for socket in [&mut origin, &mut peer, &mut stranger] {
        assert!(socket.until("session.created", WAIT).await.is_some());
    }

    let collection = format!("/api/projects/{}/sessions", project_id.as_str().unwrap());
    let session = post_json(
        &client,
        base,
        &collection,
        &owner,
        json!({"name":"First chat"}),
    )
    .await;
    let id = session["id"].as_str().unwrap();
    for socket in [&mut origin, &mut peer] {
        let activity = socket
            .until_where(WAIT, |frame| {
                matches!(
                    frame["type"].as_str(),
                    Some("project.activity" | "chat.created")
                )
            })
            .await
            .unwrap();
        assert_eq!(activity["type"], "project.activity");
        assert_eq!(activity["payload"]["projectId"], *project_id);
        let created = socket.until("chat.created", WAIT).await.unwrap();
        assert_eq!(
            created["payload"],
            json!({"projectId":project_id,"session":session})
        );
    }

    let url = format!("{base}/api/sessions/{id}");
    let renamed = client
        .patch(&url)
        .bearer_auth(&owner)
        .json(&json!({"name":"Renamed"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(renamed["name"], "Renamed");
    let updated = peer.until("chat.updated", WAIT).await.unwrap();
    assert_eq!(
        updated["payload"],
        json!({"projectId":project_id,"session":renamed})
    );
    let archived = post_json(
        &client,
        base,
        &format!("/api/sessions/{id}/archive"),
        &owner,
        json!({}),
    )
    .await;
    assert_eq!(archived["status"], "archived");
    let event = peer.until("chat.archived", WAIT).await.unwrap();
    assert_eq!(
        event["payload"],
        json!({"projectId":project_id,"sessionId":id})
    );

    let personal = post_json(
        &client,
        base,
        "/api/sessions",
        &owner,
        json!({"name":"Personal"}),
    )
    .await;
    let created = peer.until("chat.created", WAIT).await.unwrap();
    assert_eq!(
        created["payload"],
        json!({"projectId":null,"session":personal})
    );
    let personal_id = personal["id"].as_str().unwrap();
    let response = client
        .delete(format!("{base}/api/sessions/{personal_id}"))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let deleted = peer.until("chat.deleted", WAIT).await.unwrap();
    assert_eq!(
        deleted["payload"],
        json!({"projectId":null,"sessionId":personal_id})
    );
    assert!(
        stranger
            .until_where(QUIET, |frame| {
                frame["type"] == "project.activity"
                    || frame["type"]
                        .as_str()
                        .is_some_and(|kind| kind.starts_with("chat."))
            })
            .await
            .is_none()
    );
}

#[tokio::test]
async fn chat_move_broadcasts_only_after_valid_changes_through_the_binary() {
    let gateway = Gateway::start();
    let client = http_client();
    let base = &gateway.base;
    let owner = register(&client, base, "owner", None).await;
    let other = register_invited(&client, base, &owner).await;
    let destination = post_json(
        &client,
        base,
        "/api/projects",
        &owner,
        json!({"title":"Destination","rootPath":gateway.directory}),
    )
    .await;
    let foreign = post_json(
        &client,
        base,
        "/api/projects",
        &other,
        json!({"title":"Foreign"}),
    )
    .await;
    let session = post_json(
        &client,
        base,
        "/api/sessions",
        &owner,
        json!({"name":"Movable"}),
    )
    .await;
    let id = session["id"].as_str().unwrap();
    let path = format!("/api/sessions/{id}/move");
    let mut peer = WsClient::connect(base, &owner).await;
    let mut stranger = WsClient::connect(base, &other).await;
    for socket in [&mut peer, &mut stranger] {
        assert!(socket.until("session.created", WAIT).await.is_some());
    }

    let project_id = &destination["id"];
    let moved_in = post_json(
        &client,
        base,
        &path,
        &owner,
        json!({"projectId":project_id}),
    )
    .await;
    assert_eq!(moved_in["moved"], true);
    assert_eq!(moved_in["session"]["projectPath"], json!(gateway.directory));
    let move_related = |frame: &Value| {
        matches!(
            frame["type"].as_str(),
            Some("project.activity" | "chat.moved")
        )
    };
    let activity = peer.until_where(WAIT, move_related).await.unwrap();
    assert_eq!(activity["type"], "project.activity");
    assert_eq!(activity["payload"]["projectId"], *project_id);
    let event = peer.until_where(WAIT, move_related).await.unwrap();
    assert_eq!(event["type"], "chat.moved");
    assert_eq!(
        event["payload"],
        json!({"fromProjectId":null,"toProjectId":project_id,
        "projectId":project_id,"sessionId":id,"session":moved_in["session"]})
    );

    let same = post_json(
        &client,
        base,
        &path,
        &owner,
        json!({"projectId":project_id}),
    )
    .await;
    assert_eq!(same["moved"], false);
    for (body, status) in [
        (json!({"projectId":foreign["id"]}), 404),
        (json!({"projectId":42}), 400),
    ] {
        let response = client
            .post(format!("{base}{path}"))
            .bearer_auth(&owner)
            .json(&body)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), status);
    }
    assert!(peer.until_where(QUIET, move_related).await.is_none());

    let moved_out = post_json(&client, base, &path, &owner, json!({"projectId":null})).await;
    assert_eq!(moved_out["moved"], true);
    assert!(moved_out["session"]["projectPath"].is_null());
    let event = peer.until_where(WAIT, move_related).await.unwrap();
    assert_eq!(event["type"], "chat.moved");
    assert_eq!(
        event["payload"],
        json!({"fromProjectId":project_id,"toProjectId":null,
        "projectId":null,"sessionId":id,"session":moved_out["session"]})
    );
    assert!(stranger.until_where(QUIET, move_related).await.is_none());
}

#[tokio::test]
async fn project_activity_reaches_only_current_members_through_the_binary() {
    let gateway = Gateway::start();
    let client = http_client();
    let base = &gateway.base;
    let owner = register(&client, base, "owner", None).await;
    let member = register_invited(&client, base, &owner).await;
    let invite = post_json(&client, base, "/api/auth/invitations", &owner, json!({})).await;
    let outsider = register(
        &client,
        base,
        "outsider",
        Some(invite["invitation"].clone()),
    )
    .await;
    let project = post_json(
        &client,
        base,
        "/api/projects",
        &owner,
        json!({"title":"Activity project","rootPath":gateway.directory,"nodeId":"gateway"}),
    )
    .await;
    let project_id = project["id"].as_str().unwrap();
    let members = format!("/api/projects/{project_id}/members");
    let list = post_json(&client, base, &members, &owner, json!({"username":"other"})).await;
    let member_id = list["members"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["username"] == "other")
        .unwrap()["userId"]
        .as_str()
        .unwrap();
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    // A project may already have the owner stored as a member alongside regular members.
    assert_eq!(
        db.execute(
            "INSERT INTO project_members (project_id, user_id, created_at)
             SELECT id, user_id, created_at FROM projects WHERE id=?1",
            [project_id],
        )
        .unwrap(),
        1
    );
    let mut owner_socket = WsClient::connect(base, &owner).await;
    let mut member_socket = WsClient::connect(base, &member).await;
    let mut outsider_socket = WsClient::connect(base, &outsider).await;
    for socket in [&mut owner_socket, &mut member_socket, &mut outsider_socket] {
        assert!(socket.until("session.created", WAIT).await.is_some());
    }

    let create = format!("/api/projects/{project_id}/sessions");
    post_json(&client, base, &create, &owner, json!({"name":"scoped"})).await;
    let event = owner_socket.until("project.activity", WAIT).await.unwrap();
    let timestamp: String = db
        .query_row(
            "SELECT last_active_at FROM projects WHERE id=?1",
            [project_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        event,
        json!({
            "type":"project.activity",
            "sessionId":"",
            "timestamp":timestamp,
            "payload":{"projectId":project_id,"lastActiveAt":timestamp},
        })
    );
    assert_eq!(
        member_socket.until("project.activity", WAIT).await,
        Some(event)
    );
    let (owner_duplicate, member_duplicate) = tokio::join!(
        owner_socket.until("project.activity", QUIET),
        member_socket.until("project.activity", QUIET),
    );
    assert!(
        owner_duplicate.is_none(),
        "owner received duplicate activity"
    );
    assert!(
        member_duplicate.is_none(),
        "member received duplicate activity"
    );
    assert!(
        outsider_socket
            .until("project.activity", QUIET)
            .await
            .is_none()
    );

    let revoked = client
        .delete(format!("{base}{members}/{member_id}"))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap();
    assert_eq!(revoked.status(), 204);
    post_json(
        &client,
        base,
        "/api/sessions",
        &owner,
        json!({"projectId":project_id,"name":"normal"}),
    )
    .await;
    assert_eq!(
        owner_socket.until("project.activity", WAIT).await.unwrap()["payload"]["projectId"],
        project_id
    );
    assert!(
        member_socket
            .until("project.activity", QUIET)
            .await
            .is_none()
    );

    let archived = client
        .delete(format!("{base}/api/projects/{project_id}"))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap();
    assert_eq!(archived.status(), 204);
    post_json(&client, base, &create, &owner, json!({"name":"archived"})).await;
    assert!(
        owner_socket
            .until("project.activity", QUIET)
            .await
            .is_none()
    );
}

#[tokio::test]
async fn repository_lifecycle_events_are_owner_scoped_through_the_binary() {
    let gateway = Gateway::start();
    let client = http_client();
    let base = &gateway.base;
    let owner = register(&client, base, "owner", None).await;
    let other = register_invited(&client, base, &owner).await;
    let mut owner_socket = WsClient::connect(base, &owner).await;
    let mut other_socket = WsClient::connect(base, &other).await;
    for socket in [&mut owner_socket, &mut other_socket] {
        socket.until("session.created", WAIT).await.unwrap();
    }

    let created = post_json(
        &client,
        base,
        "/api/repos",
        &owner,
        json!({"name":"First", "localPath":gateway.directory.join("first")}),
    )
    .await;
    let repo = &created["repo"];
    let id = repo["id"].as_str().unwrap();
    let frame = owner_socket.until("repo.created", WAIT).await.unwrap();
    assert_eq!(frame["payload"], json!({"repo": repo}));

    let response = client
        .delete(format!("{base}/api/repos/{id}"))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let frame = owner_socket.until("repo.deleted", WAIT).await.unwrap();
    assert_eq!(frame["payload"], json!({"repoId": id}));

    // Any leaked lifecycle frame would precede the second account's own creation.
    let other_created = post_json(
        &client,
        base,
        "/api/repos",
        &other,
        json!({"name":"Second", "localPath":gateway.directory.join("second")}),
    )
    .await;
    let next = other_socket
        .until_where(WAIT, |frame| {
            matches!(
                frame["type"].as_str(),
                Some("repo.created" | "repo.deleted")
            )
        })
        .await
        .unwrap();
    assert_eq!(next["type"], "repo.created");
    assert_eq!(next["payload"], json!({"repo": other_created["repo"]}));
}

#[tokio::test]
async fn thread_lifecycle_events_are_ordered_and_owner_scoped_through_the_binary() {
    let gateway = Gateway::start();
    let base = &gateway.base;
    let client = reqwest::Client::new();
    let owner = register(&client, base, "owner", None).await;
    let other = register_invited(&client, base, &owner).await;
    let mut owner_socket = WsClient::connect(base, &owner).await;
    let mut other_socket = WsClient::connect(base, &other).await;
    for socket in [&mut owner_socket, &mut other_socket] {
        socket.until("session.created", WAIT).await.unwrap();
    }

    let created = post_json(
        &client,
        base,
        "/api/threads",
        &owner,
        json!({"title": "First thread", "providerId": "jait"}),
    )
    .await;
    let id = created["id"].as_str().unwrap();
    let url = format!("{base}/api/threads/{id}");
    let response = client
        .patch(&url)
        .bearer_auth(&other)
        .json(&json!({"title": "Foreign update"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 404);
    let updated = client
        .patch(&url)
        .bearer_auth(&owner)
        .json(&json!({"title": "Renamed thread"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(updated["title"], "Renamed thread");
    let response = client
        .delete(&url)
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 204);

    let is_lifecycle = |frame: &Value| {
        matches!(
            frame["type"].as_str(),
            Some("thread.created" | "thread.updated" | "thread.deleted")
        )
    };
    for (kind, payload) in [
        ("thread.created", json!({"threadId": id, "thread": created})),
        ("thread.updated", json!({"threadId": id, "thread": updated})),
        ("thread.deleted", json!({"threadId": id})),
    ] {
        let event = owner_socket.until_where(WAIT, is_lifecycle).await.unwrap();
        assert_eq!(event["type"], kind);
        assert_eq!(event["sessionId"], "");
        assert_eq!(event["payload"], payload);
    }

    let other_thread = post_json(
        &client,
        base,
        "/api/threads",
        &other,
        json!({"providerId": "jait"}),
    )
    .await;
    let event = other_socket.until_where(WAIT, is_lifecycle).await.unwrap();
    assert_eq!(event["type"], "thread.created");
    assert_eq!(
        event["payload"],
        json!({"threadId": other_thread["id"], "thread": other_thread})
    );
}

#[tokio::test]
async fn thread_registry_reconnect_snapshot_is_bounded_and_owner_scoped() {
    let gateway = Gateway::start();
    let base = &gateway.base;
    let client = http_client();
    let owner = register(&client, base, "owner", None).await;
    let other = register_invited(&client, base, &owner).await;
    let mut owned_threads = Vec::new();
    for index in 0..11 {
        let thread = post_json(
            &client,
            base,
            "/api/threads",
            &owner,
            json!({"providerId": "jait", "title": format!("Thread {index}")}),
        )
        .await;
        owned_threads.push(thread);
    }
    let foreign = post_json(
        &client,
        base,
        "/api/threads",
        &other,
        json!({"providerId": "jait", "title": "Foreign thread"}),
    )
    .await;

    {
        let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
        for (index, thread) in owned_threads.iter_mut().enumerate() {
            let updated_at = format!("2025-01-01T00:00:{index:02}.000Z");
            db.execute(
                "UPDATE agent_threads SET updated_at = ?1, pr_state = ?2 WHERE id = ?3",
                rusqlite::params![updated_at, "legacy-state", thread["id"].as_str().unwrap()],
            )
            .unwrap();
            thread["updatedAt"] = json!(updated_at);
        }
    }
    owned_threads.reverse();
    owned_threads.truncate(10);

    let mut owner_socket = WsClient::connect(base, &owner).await;
    let mut other_socket = WsClient::connect(base, &other).await;
    for (socket, expected, has_more) in [
        (&mut owner_socket, owned_threads, true),
        (&mut other_socket, vec![foreign], false),
    ] {
        socket.until("session.created", WAIT).await.unwrap();
        socket
            .send(json!({"type":"resource.subscribe","payload":{"resource":"root:/threads"}}))
            .await;
        let event = socket.until("thread.updated", WAIT).await.unwrap();
        let timestamp = event["timestamp"].as_str().unwrap();
        let server_time = event["payload"]["serverTime"].as_str().unwrap();
        assert!(
            chrono::DateTime::parse_from_rfc3339(server_time).unwrap()
                <= chrono::DateTime::parse_from_rfc3339(timestamp).unwrap()
        );
        assert_eq!(
            event,
            json!({
                "type": "thread.updated", "sessionId": "", "timestamp": timestamp,
                "payload": {"threads": expected, "hasMore": has_more, "serverTime": server_time},
            })
        );
    }
}

#[tokio::test]
async fn scheduler_completion_reaches_only_the_job_owner_through_the_binary() {
    let gateway = Gateway::start();
    let base = &gateway.base;
    let client = reqwest::Client::new();
    let owner = register(&client, base, "owner", None).await;
    let other = register_invited(&client, base, &owner).await;
    let mut owner_socket = WsClient::connect(base, &owner).await;
    let mut other_socket = WsClient::connect(base, &other).await;
    for socket in [&mut owner_socket, &mut other_socket] {
        socket.until("session.created", WAIT).await.unwrap();
    }
    std::fs::write(gateway.directory.join("scheduler-proof.txt"), "fixture").unwrap();
    let job = post_json(
        &client,
        base,
        "/api/jobs",
        &owner,
        json!({
            "name":"List project files", "cron_expression":"0 3 * * *", "enabled":false,
            "payload":{"command":"file.list","args":{"path":"."}},
        }),
    )
    .await;
    let id = job["id"].as_str().unwrap();
    let run = post_json(
        &client,
        base,
        &format!("/api/jobs/{id}/trigger"),
        &owner,
        json!({}),
    )
    .await;
    assert_eq!(run["status"], "completed", "{run}");
    let is_completion = |event: &Value| event["payload"]["type"] == "scheduler.executed";
    let event = owner_socket.until_where(WAIT, is_completion).await.unwrap();
    assert_eq!(event["type"], "session.created");
    assert_eq!(event["sessionId"], "");
    assert_eq!(event["payload"]["jobId"], id);
    assert!(event["payload"]["actionId"].as_str().is_some());
    assert!(
        event["payload"]["result"]
            .to_string()
            .contains("scheduler-proof.txt")
    );
    assert!(
        other_socket
            .until_where(QUIET * 3, is_completion)
            .await
            .is_none()
    );
}

#[tokio::test]
async fn surface_registry_snapshot_lists_only_owned_live_surfaces() {
    let gateway = Gateway::start();
    let base = &gateway.base;
    let client = http_client();
    let owner = register(&client, base, "owner", None).await;
    let other = register_invited(&client, base, &owner).await;
    let mut terminals = Vec::new();
    for token in [&owner, &other] {
        let terminal = post_json(
            &client,
            base,
            "/api/terminals",
            token,
            json!({"nodeId":"gateway"}),
        )
        .await;
        terminals.push((token, terminal));
    }
    assert_ne!(terminals[0].1["id"], terminals[1].1["id"]);
    for (token, terminal) in terminals {
        let mut socket = WsClient::connect(base, token).await;
        socket
            .send(json!({"type":"resource.subscribe", "payload":{"resource":"root:/surfaces"}}))
            .await;
        let event = socket.until("surface.registry", WAIT).await.unwrap();
        assert_eq!(event["sessionId"], "");
        chrono::DateTime::parse_from_rfc3339(event["payload"]["serverTime"].as_str().unwrap())
            .unwrap();
        let surfaces = event["payload"]["surfaces"].as_array().unwrap();
        assert_eq!(surfaces.len(), 1, "{event}");
        assert_eq!(surfaces[0]["id"], terminal["id"]);
        assert_eq!(surfaces[0]["type"], "terminal");
        assert_eq!(surfaces[0]["state"], "running");
    }
}

/// The composed hub runs the server-side keepalive (`ws.ts` 30 s ping sweep): an idle,
/// authenticated socket receives a Ping from the gateway, and after it answers with the
/// matching Pong the socket keeps serving messages.
#[tokio::test]
async fn hub_heartbeat_pings_idle_sockets_through_the_binary() {
    use jait_gateway::ws::{OpCode, read_frame, write_client_frame};
    let gateway = Gateway::start();
    let client = http_client();
    let owner = register(&client, &gateway.base, "owner", None).await;
    let mut ws = WsClient::connect(&gateway.base, &owner).await;
    let connected = std::time::Instant::now();
    let ping = tokio::time::timeout(Duration::from_secs(45), async {
        loop {
            let frame = read_frame(&mut ws.0, 1 << 20)
                .await
                .unwrap()
                .expect("socket stayed open until the heartbeat");
            match frame.opcode {
                OpCode::Ping => return frame,
                OpCode::Text | OpCode::Pong => {}
                other => panic!("unexpected frame before heartbeat: {other:?}"),
            }
        }
    })
    .await
    .expect("the gateway pings an idle socket");
    let waited = connected.elapsed();
    assert!(
        waited >= Duration::from_secs(25),
        "heartbeat fired after {waited:?}, before its 30 s sweep"
    );
    write_client_frame(&mut ws.0, OpCode::Pong, &ping.payload, [9, 8, 7, 6])
        .await
        .unwrap();
    ws.send(
        json!({"type": "resource.subscribe", "payload": {"resource": "root:/pending-consents"}}),
    )
    .await;
    let snapshot = ws
        .until("consent.pending-snapshot", WAIT)
        .await
        .expect("the socket still serves messages after the heartbeat");
    assert!(snapshot["payload"]["requests"].is_array(), "{snapshot}");
}

/// Connects and announces `device` through `subscribe`, as the desktop and mobile apps do.
async fn device_socket(base: &str, token: &str, device: &str) -> WsClient {
    let mut ws = WsClient::connect(base, token).await;
    ws.send(json!({"type": "subscribe", "deviceId": device}))
        .await;
    wait_for_screen_share_subscription(&mut ws, "").await;
    ws
}

async fn wait_for_screen_share_subscription(ws: &mut WsClient, session: &str) {
    ws.until_where(WAIT, |message| {
        message["type"] == "session.created"
            && message["sessionId"] == session
            && message["payload"]["subscribed"] == true
    })
    .await
    .expect("screen-share device subscription is acknowledged");
}

#[tokio::test]
async fn screen_share_lifecycle_and_signaling_reach_only_share_members_through_the_binary() {
    let gateway = Gateway::start();
    let client = http_client();
    let base = gateway.base.as_str();
    let owner = register(&client, base, "owner", None).await;
    let other = register_invited(&client, base, &owner).await;
    let chat = owned_session(&client, base, &owner, &gateway.directory).await;
    let call = |method: reqwest::Method, path: &str, token: &str, body: Option<Value>| {
        let mut request = client
            .request(method, format!("{base}{path}"))
            .bearer_auth(token);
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

    for path in [
        "/api/screen-share/state",
        "/api/screen-share/devices",
        "/api/screen-share/chat/x",
    ] {
        assert_eq!(call(M::GET, path, "", None).await.0, 401, "{path}");
    }
    for path in [
        "/api/screen-share/devices/register",
        "/api/screen-share/start",
        "/api/screen-share/approve",
        "/api/screen-share/handoff",
        "/api/screen-share/join",
        "/api/screen-share/leave",
        "/api/screen-share/stop",
        "/api/screen-share/transfer-control",
    ] {
        assert_eq!(
            call(M::POST, path, "", Some(json!({}))).await.0,
            401,
            "{path}"
        );
    }

    // The host is the gateway node, so its `screen` grant can be managed over the socket.
    for (id, name, platform) in [
        ("gateway", "Gateway", "desktop"),
        ("phone", "Phone", "react-native"),
        ("tablet", "Tablet", "react-native"),
    ] {
        let (status, body) = call(
            M::POST,
            "/api/screen-share/devices/register",
            &owner,
            Some(json!({"id": id, "name": name, "platform": platform})),
        )
        .await;
        assert_eq!((status, &body["device"]["id"]), (200, &json!(id)), "{body}");
    }
    let (status, devices) = call(M::GET, "/api/screen-share/devices", &owner, None).await;
    assert_eq!(status, 200);
    assert_eq!(
        devices["devices"].as_array().map(Vec::len),
        Some(3),
        "{devices}"
    );

    let mut host = device_socket(base, &owner, "gateway").await;
    let mut viewer = WsClient::connect(base, &owner).await;
    viewer
        .send(json!({"type": "subscribe", "sessionId": chat, "deviceId": "phone"}))
        .await;
    wait_for_screen_share_subscription(&mut viewer, &chat).await;
    assert!(viewer.until("ui.full-state", WAIT).await.is_some());
    let mut bystander = device_socket(base, &owner, "tablet").await;
    // Another account announcing the viewer's device id still cannot reach the owner's chat.
    let mut intruder = device_socket(base, &other, "phone").await;

    // A chat-owned share starts pending approval and asks the host and viewer to begin.
    let (status, started) = call(
        M::POST,
        "/api/screen-share/start",
        &owner,
        Some(json!({"hostDeviceId": "gateway", "viewerDeviceIds": ["phone"], "chatId": chat})),
    )
    .await;
    assert_eq!(status, 200, "{started}");
    let share = started["session"].clone();
    let id = share["id"].as_str().unwrap().to_owned();
    assert_eq!(share["pendingApproval"], true, "{share}");
    for ws in [&mut host, &mut viewer] {
        let request = ws
            .until("screen-share:start-request", WAIT)
            .await
            .expect("members are asked to start");
        assert_eq!(request["sessionId"], "", "{request}");
        let payload = &request["payload"];
        assert_eq!(payload["sessionId"], id.as_str(), "{request}");
        assert_eq!(payload["hostDeviceId"], "gateway", "{request}");
        assert_eq!(payload["viewerDeviceIds"], json!(["phone"]), "{request}");
        assert_eq!(payload["chatId"], chat.as_str(), "{request}");
        assert_eq!(payload["requireConsent"], true, "{request}");
    }
    let update = bystander
        .until("screen-share:state-update", WAIT)
        .await
        .expect("the chat owner's other surfaces see the share");
    assert_eq!(update["payload"]["id"], id.as_str(), "{update}");
    assert!(
        bystander
            .until("screen-share:start-request", QUIET)
            .await
            .is_none(),
        "a non-member device is not asked to start"
    );
    assert_eq!(
        call(
            M::GET,
            &format!("/api/screen-share/chat/{chat}"),
            &owner,
            None
        )
        .await
        .1["session"]["id"],
        id.as_str()
    );
    assert_eq!(
        call(
            M::GET,
            &format!("/api/screen-share/chat/{chat}"),
            &other,
            None
        )
        .await,
        (404, json!({"error": "Chat not found."}))
    );
    assert_eq!(
        call(
            M::POST,
            "/api/screen-share/approve",
            &other,
            Some(json!({"sessionId": id, "approved": true})),
        )
        .await,
        (404, json!({"error": "Chat not found."}))
    );

    // Signaling is held back until the share is approved.
    let offer = json!({"sessionId": id, "hostDeviceId": "gateway", "toDeviceId": "phone", "sdp": "v=0 offer"});
    host.send(json!({"type": "screen-share:offer", "payload": offer}))
        .await;
    assert!(
        viewer.until("screen-share:offer", QUIET).await.is_none(),
        "no signaling before approval"
    );
    let (status, approved) = call(
        M::POST,
        "/api/screen-share/approve",
        &owner,
        Some(json!({"sessionId": id, "approved": true})),
    )
    .await;
    assert_eq!(status, 200, "{approved}");
    assert_eq!(approved["session"]["pendingApproval"], false);
    let update = viewer
        .until_where(WAIT, |m| {
            m["type"] == "screen-share:state-update" && m["payload"]["pendingApproval"] == false
        })
        .await
        .expect("approval is broadcast");
    assert_eq!(update["payload"]["status"], "sharing");

    // Offer, answer and ICE each reach only the peer they address.
    host.send(json!({"type": "screen-share:offer", "payload": offer}))
        .await;
    let relayed = viewer
        .until("screen-share:offer", WAIT)
        .await
        .expect("the viewer receives the host's offer");
    assert_eq!(relayed["payload"], offer, "{relayed}");
    // Leaving the chat keeps the device available for ongoing signaling.
    viewer
        .send(json!({"type": "subscribe", "deviceId": "phone"}))
        .await;
    wait_for_screen_share_subscription(&mut viewer, "").await;
    viewer.send(json!({"type": "nodes.list"})).await;
    let permissions = viewer.until("nodes.permissions", WAIT).await.unwrap();
    assert_eq!(permissions["sessionId"], "", "old chat binding survived");
    let answer = json!({"sessionId": id, "viewerDeviceId": "phone", "sdp": "v=0 answer"});
    viewer
        .send(json!({"type": "screen-share:answer", "payload": answer}))
        .await;
    let relayed = host
        .until("screen-share:answer", WAIT)
        .await
        .expect("the host receives the viewer's answer");
    assert_eq!(relayed["payload"], answer, "{relayed}");
    // Reconnecting restores signaling on the same socket as the chat subscription.
    drop(viewer);
    let mut viewer = WsClient::connect(base, &owner).await;
    viewer
        .send(json!({"type": "subscribe", "sessionId": chat, "deviceId": "phone"}))
        .await;
    wait_for_screen_share_subscription(&mut viewer, &chat).await;
    assert!(viewer.until("ui.full-state", WAIT).await.is_some());
    // A forged sender is dropped; the genuine candidate follows it.
    viewer
        .send(json!({"type": "screen-share:ice-candidate", "payload": {"sessionId": id, "fromDeviceId": "gateway", "candidate": "forged"}}))
        .await;
    let candidate = json!({"sessionId": id, "fromDeviceId": "phone", "candidate": "candidate:1"});
    viewer
        .send(json!({"type": "screen-share:ice-candidate", "payload": candidate}))
        .await;
    let relayed = host
        .until("screen-share:ice-candidate", WAIT)
        .await
        .expect("the host receives the viewer's candidate");
    assert_eq!(relayed["payload"], candidate, "{relayed}");
    // Another account sees nothing of the chat's share; the owner's non-member device sees
    // its state but no signaling or start requests.
    for (ws, label, state_visible) in [
        (&mut intruder, "another account", false),
        (&mut bystander, "a non-member", true),
    ] {
        let leaked = ws
            .collect_until(QUIET, |_| false)
            .await
            .into_iter()
            .find(|m| {
                m["type"].as_str().is_some_and(|kind| {
                    kind.starts_with("screen-share:")
                        && !(state_visible && kind == "screen-share:state-update")
                })
            });
        assert!(leaked.is_none(), "{label} received {leaked:?}");
    }

    // Control handoff and controller transfer are broadcast to the share's audience.
    let (status, handed) = call(
        M::POST,
        "/api/screen-share/handoff",
        &owner,
        Some(json!({"sessionId": id, "chatId": chat, "controlOwner": "agent"})),
    )
    .await;
    assert_eq!(status, 200, "{handed}");
    let handoff = host
        .until("screen-share:control-handoff", WAIT)
        .await
        .expect("the handoff is announced");
    assert_eq!(
        handoff["payload"],
        json!({"sessionId": id, "controlOwner": "agent"})
    );
    let (status, transferred) = call(
        M::POST,
        "/api/screen-share/transfer-control",
        &owner,
        Some(json!({"sessionId": id, "controllerDeviceId": "phone"})),
    )
    .await;
    assert_eq!(status, 200, "{transferred}");
    assert_eq!(transferred["session"]["controllerDeviceId"], "phone");

    // Joining asks the host to add the new viewer without a second consent prompt.
    let (status, joined) = call(
        M::POST,
        "/api/screen-share/join",
        &owner,
        Some(json!({"sessionId": id, "viewerDeviceId": "tablet"})),
    )
    .await;
    assert_eq!(status, 200, "{joined}");
    for socket in [&mut host, &mut bystander] {
        let request = socket
            .until("screen-share:start-request", WAIT)
            .await
            .expect("the host and joining viewer are asked to start");
        assert_eq!(request["payload"]["sessionId"], id.as_str());
        assert_eq!(request["payload"]["viewerDeviceIds"], json!(["tablet"]));
        assert_eq!(request["payload"]["requireConsent"], false);
    }
    let (status, left) = call(
        M::POST,
        "/api/screen-share/leave",
        &owner,
        Some(json!({"sessionId": id, "viewerDeviceId": "tablet"})),
    )
    .await;
    assert_eq!(status, 200, "{left}");
    assert!(
        !left["session"]["viewers"].to_string().contains("tablet"),
        "{left}"
    );

    // A viewer's restart request needs the host node's `screen` grant.
    let restart = json!({"type": "screen-share:start-request", "payload": {"sessionId": id, "hostDeviceId": "gateway"}});
    viewer.send(restart.clone()).await;
    let refused = viewer
        .until("screen-share:start-error", WAIT)
        .await
        .expect("an ungranted host is refused");
    assert_eq!(refused["sessionId"], id.as_str());
    assert_eq!(
        refused["payload"],
        json!({"error": "permission_denied: node gateway not granted screen", "hostDeviceId": "gateway"})
    );
    viewer
        .send(json!({"type": "nodes.update-permissions", "payload": {"nodeId": "gateway", "grants": {"screen": true}}}))
        .await;
    viewer
        .until("nodes.permissions", WAIT)
        .await
        .expect("the grant is applied");
    viewer.send(restart).await;
    let relayed = host
        .until("screen-share:start-request", WAIT)
        .await
        .expect("the granted host is asked to restart");
    assert_eq!(relayed["payload"]["viewerDeviceIds"], json!(["phone"]));
    assert_eq!(relayed["payload"]["chatId"], chat.as_str());
    assert_eq!(relayed["payload"]["requireConsent"], true);

    // Only the host device can end the share over the socket.
    viewer
        .send(json!({"type": "screen-share:stop-request", "payload": {"sessionId": id}}))
        .await;
    assert!(
        viewer
            .until_where(QUIET, |m| m["type"] == "screen-share:state-update"
                && m["payload"]["status"] == "idle")
            .await
            .is_none(),
        "a viewer cannot stop the host's share"
    );
    host.send(json!({"type": "screen-share:stop-request", "payload": {"sessionId": id}}))
        .await;
    viewer
        .until_where(WAIT, |m| {
            m["type"] == "screen-share:state-update" && m["payload"]["status"] == "idle"
        })
        .await
        .expect("the host's stop is broadcast");
    assert_eq!(
        call(
            M::GET,
            &format!("/api/screen-share/chat/{chat}"),
            &owner,
            None
        )
        .await,
        (404, json!({"error": "No active share for this chat."}))
    );
    let (status, stopped) = call(
        M::POST,
        "/api/screen-share/stop",
        &owner,
        Some(json!({"sessionId": id})),
    )
    .await;
    assert_eq!(
        (status, &stopped["session"]["status"]),
        (200, &json!("idle"))
    );
    let (status, state) = call(M::GET, "/api/screen-share/state", &owner, None).await;
    assert_eq!(status, 200);
    assert_eq!(
        state["devices"].as_array().map(Vec::len),
        Some(3),
        "{state}"
    );

    // Capture and recording return the Node ScreenShareService placeholders.
    let (status, body) = call(
        M::POST,
        "/api/screen-share/capture",
        &owner,
        Some(json!({})),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["capture"]["data"], "screen-capture-placeholder");
    let (status, body) = call(M::POST, "/api/screen-share/record", &owner, Some(json!({}))).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["recording"]["status"], "recording");
}

#[tokio::test]
async fn desktop_worker_sharing_refresh_preserves_terminal_denial() {
    let gateway = Gateway::start();
    let client = http_client();
    let owner = register(&client, &gateway.base, "owner", None).await;
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    db.execute_batch(
        "INSERT INTO nodes(node_id,name,first_seen_at,last_seen_at,created_at,updated_at,user_id)
         SELECT 'pc','Office','first','old','old','old',id FROM users;",
    )
    .unwrap();
    drop(db);
    let path = "/api/nodes/pc/credential";
    let credential = post_json(&client, &gateway.base, path, &owner, json!({})).await;
    let mut monitor = WsClient::connect(&gateway.base, &owner).await;
    let mut desktop =
        WsClient::connect(&gateway.base, credential["credential"].as_str().unwrap()).await;
    for socket in [&mut monitor, &mut desktop] {
        assert_eq!(
            socket.until("session.created", WAIT).await.unwrap()["payload"]["authenticated"],
            true
        );
    }
    async fn next_gateway_event(socket: &mut WsClient, expected: &str) -> Value {
        socket
            .until_where(WAIT, |frame| {
                assert_ne!(frame["type"], "resource.worker-changed");
                frame["type"] == expected
            })
            .await
            .expect("missing registration response")
    }

    // The Windows tray notifies the webview locally. Its next hello is the wire event.
    for sharing in [false, true, false] {
        let mut tools = vec!["resource.worker"];
        if sharing {
            tools.push("resource.worker.sharing");
        }
        desktop
            .send(json!({"type":"node.hello","payload":{
                "id":"pc","name":"Office","platform":"windows","role":"desktop",
                "capabilities":{"surfaces":["filesystem","terminal"],"tools":tools}
            }}))
            .await;
        let update = next_gateway_event(&mut monitor, "node.updated").await;
        assert_eq!(update["payload"]["id"], "pc");
        assert_eq!(update["payload"]["capabilities"]["tools"], json!(tools));
        let snapshot = next_gateway_event(&mut monitor, "nodes.permissions").await;
        let pc = snapshot["payload"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|node| node["id"] == "pc")
            .unwrap();
        assert_eq!(pc["permissions"]["terminal"], false);
    }
    // Include trailing owner messages and all queued desktop replies.
    for socket in [&mut monitor, &mut desktop] {
        assert!(
            socket
                .until("resource.worker-changed", QUIET)
                .await
                .is_none()
        );
    }
}
