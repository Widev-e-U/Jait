//! Test a real SDK handshake, discovery, explicit consent and invalidation
//! through the executable. No external service or account required.
#[cfg(target_os = "linux")]
#[path = "secret_files.rs"]
mod secret_files;
use super::{Gateway, register_owner_and_foreign, scratch_dir};
use axum::{
    Json, Router,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
};
use serde_json::{Value, json};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

const PING: &str = "5c63b000450c2e76f24541eb675e502b58f3ca5c10198d38e1282e3c442476de";
const CREDENTIAL: &str = "Bearer sdk-fixture-credential";

pub(super) fn reply(body: &Value, changed: bool) -> Response {
    let result = match body["method"].as_str() {
        Some("initialize") => json!({
            "protocolVersion":body["params"]["protocolVersion"],
            "capabilities":{"tools":{"listChanged":true}},
            "serverInfo":{"name":"native-test","version":"1.0.0"}
        }),
        Some("notifications/initialized" | "notifications/cancelled") => {
            return StatusCode::ACCEPTED.into_response();
        }
        Some("tools/list") => json!({"tools":[{
            "name":"ping","description":if changed {"Changed after consent"}else{"Ping"},
            "inputSchema":{"type":"object"}
        }]}),
        Some("tools/call") if body["params"]["name"] == "ping" => json!({
            "content":[{"type":"text","text":"fixture-pong"}],
            "structuredContent":{"echo":body["params"]["arguments"]}
        }),
        _ => return StatusCode::BAD_REQUEST.into_response(),
    };
    Json(json!({"jsonrpc":"2.0","id":body["id"],"result":result})).into_response()
}

#[derive(Default)]
struct Peer {
    changed: AtomicBool,
    unauthenticated: AtomicUsize,
    methods: Mutex<Vec<String>>,
    events: Mutex<Option<tokio::sync::mpsc::Sender<axum::response::sse::Event>>>,
}
impl Peer {
    async fn legacy(self: &Arc<Self>) -> String {
        use axum::{
            response::sse::{Event, Sse},
            routing::get,
        };
        use futures_util::stream;
        let (tx, rx) = tokio::sync::mpsc::channel::<Event>(8);
        let once = Arc::new(Mutex::new(Some(rx)));
        let get_peer = self.clone();
        let post_peer = self.clone();
        *self.events.lock().unwrap() = Some(tx.clone());
        tx.try_send(
            Event::default()
                .event("endpoint")
                .data("/messages?session=fixture"),
        )
        .unwrap();
        let app = Router::new()
            .route(
                "/sse",
                get(move |headers: HeaderMap| {
                    let peer = get_peer.clone();
                    let rx = once.lock().unwrap().take();
                    async move {
                        if headers.get("authorization").and_then(|v| v.to_str().ok())
                            != Some(CREDENTIAL)
                        {
                            peer.unauthenticated.fetch_add(1, Ordering::SeqCst);
                            return StatusCode::UNAUTHORIZED.into_response();
                        }
                        let Some(rx) = rx else {
                            return StatusCode::CONFLICT.into_response();
                        };
                        let events = stream::unfold(rx, |mut rx| async move {
                            let event = rx.recv().await?;
                            Some((Ok::<_, std::convert::Infallible>(event), rx))
                        });
                        Sse::new(events).into_response()
                    }
                }),
            )
            .route(
                "/messages",
                post(
                    move |headers: HeaderMap, uri: axum::http::Uri, Json(body): Json<Value>| {
                        let tx = tx.clone();
                        let peer = post_peer.clone();
                        async move {
                            if uri.query() != Some("session=fixture")
                                || headers.get("authorization").and_then(|v| v.to_str().ok())
                                    != Some(CREDENTIAL)
                            {
                                peer.unauthenticated.fetch_add(1, Ordering::SeqCst);
                                return StatusCode::UNAUTHORIZED;
                            }
                            peer.methods
                                .lock()
                                .unwrap()
                                .push(body["method"].as_str().unwrap().into());
                            let response = reply(&body, false);
                            if response.status() == StatusCode::OK {
                                let bytes = axum::body::to_bytes(response.into_body(), 32 * 1024)
                                    .await
                                    .unwrap();
                                tx.send(
                                    Event::default()
                                        .event("message")
                                        .data(String::from_utf8(bytes.to_vec()).unwrap()),
                                )
                                .await
                                .unwrap();
                            }
                            StatusCode::ACCEPTED
                        }
                    },
                ),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        format!("http://{addr}/sse")
    }
    async fn serve(self: &Arc<Self>) -> String {
        let peer = self.clone();
        let app = Router::new().route(
            "/mcp",
            post(move |headers: HeaderMap, Json(body): Json<Value>| {
                let peer = peer.clone();
                async move {
                    if headers.get("authorization").and_then(|v| v.to_str().ok())
                        != Some(CREDENTIAL)
                    {
                        peer.unauthenticated.fetch_add(1, Ordering::SeqCst);
                        return StatusCode::UNAUTHORIZED.into_response();
                    }
                    peer.methods
                        .lock()
                        .unwrap()
                        .push(body["method"].as_str().unwrap().into());
                    reply(&body, peer.changed.load(Ordering::SeqCst))
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        format!("http://{addr}/mcp")
    }
    fn count(&self, name: &str) -> usize {
        self.methods
            .lock()
            .unwrap()
            .iter()
            .filter(|s| s.as_str() == name)
            .count()
    }
}

struct Harness {
    gateway: Gateway,
    client: reqwest::Client,
    token: String,
    other: String,
    session: String,
    peer: Arc<Peer>,
}

impl Harness {
    async fn start(approved: bool) -> Self {
        Self::with_transport(approved, "streamable-http").await
    }
    async fn with_transport(approved: bool, transport: &str) -> Self {
        let peer = Arc::new(Peer::default());
        let url = if transport == "sse" {
            peer.legacy().await
        } else {
            peer.serve().await
        };
        let dir = scratch_dir("external-mcp");
        let project_root = dir.join("project");
        std::fs::create_dir_all(&project_root).unwrap();
        let state = dir.join(".jait");
        std::fs::create_dir_all(&state).unwrap();
        let mut row = json!({"id":"demo","name":"Example","transport":transport,"url":url,"headers":{"Authorization":CREDENTIAL}});
        if approved {
            row["approvedToolDigest"] = json!(PING);
        }
        let config = state.join("mcp-servers.json");
        std::fs::write(&config, json!({"servers":[row]}).to_string()).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(config, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        let gateway = Gateway::spawn_in(
            dir,
            state,
            &[("JAIT_RUST_PROJECT_ROOT", project_root.to_str().unwrap())],
        )
        .await;
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .build()
            .unwrap();
        let (token, other) = register_owner_and_foreign(&client, &gateway.base).await;
        let post = |path: &str| {
            client
                .post(format!("{}/api/{path}", gateway.base))
                .bearer_auth(&token)
        };
        let project = post("projects")
            .json(&json!({"title":"MCP","rootPath":project_root,"nodeId":"gateway"}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        let chat = post("sessions")
            .json(&json!({"projectId":project["id"],"projectPath":project_root}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        let status = gateway.state_dir.join("mcp-connections-status.json");
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            if let Ok(s) = std::fs::read_to_string(&status)
                && let Ok(v) = serde_json::from_str::<Value>(&s)
            {
                assert!(!s.contains("sdk-fixture-credential"));
                let row = &v["servers"][0];
                assert_eq!(
                    row["status"], "connected",
                    "status={row}, methods={:?}",
                    peer.methods
                );
                assert_eq!(row["toolCount"], 1);
                assert_eq!(row["publishedToolCount"], usize::from(approved), "{row}");
                assert_eq!(row["reviewRequired"], !approved);
                break;
            }
            assert!(
                Instant::now() < deadline,
                "no MCP status, methods={:?}",
                peer.methods
            );
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
        assert_eq!(peer.count("notifications/initialized"), 1);
        assert_eq!(peer.count("tools/list"), 1);
        Self {
            gateway,
            client,
            token,
            other,
            session: chat["id"].as_str().unwrap().into(),
            peer,
        }
    }
    async fn visible(&self, token: &str, name: &str) -> bool {
        let listed = self
            .client
            .get(format!("{}/api/tools", self.gateway.base))
            .bearer_auth(token)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        assert!(!listed.to_string().contains("sdk-fixture-credential"));
        listed["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["name"] == name)
    }
    fn execute(&self, tool: &str, input: Value) -> tokio::task::JoinHandle<Value> {
        let call=self.client.post(format!("{}/api/tools/execute",self.gateway.base)).bearer_auth(&self.token)
            .json(&json!({"sessionId":self.session,"tool":tool,"input":input,"consentTimeoutMs":15000}));
        tokio::spawn(async move {
            call.send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json::<Value>()
                .await
                .unwrap()
        })
    }
    async fn pending(&self, call: &mut tokio::task::JoinHandle<Value>) -> Value {
        let end = Instant::now() + Duration::from_secs(8);
        loop {
            if call.is_finished() {
                panic!("expected individual consent, got {:?}", call.await)
            }
            let pending = self
                .client
                .get(format!("{}/api/consent/pending", self.gateway.base))
                .bearer_auth(&self.token)
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json::<Value>()
                .await
                .unwrap();
            if let Some(first) = pending["requests"].as_array().unwrap().first() {
                assert_eq!(first["individualApproval"], true, "{first}");
                assert_ne!(first["canApproveForever"], true);
                assert_eq!(first["risk"], "high");
                assert!(!first.to_string().contains("sdk-fixture-credential"));
                return first.clone();
            }
            assert!(Instant::now() < end, "consent did not arrive");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
    async fn decide(&self, request: &Value, action: &str) -> StatusCode {
        let id = request["id"].as_str().unwrap();
        self.client
            .post(format!("{}/api/consent/{id}/{action}", self.gateway.base))
            .bearer_auth(&self.token)
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .status()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn external_mcp_checks_owner_approval_and_the_live_definition_before_each_call() {
    let h = Harness::start(true).await;
    let tool = "mcp.demo.ping";
    assert!(h.visible(&h.token, tool).await);
    assert!(!h.visible(&h.other, tool).await);
    let mut call = h.execute(tool, json!({}));
    let request = h.pending(&mut call).await;
    assert_eq!(
        h.decide(&request, "approve-all").await,
        StatusCode::CONFLICT
    );
    assert_eq!(h.decide(&request, "reject").await, StatusCode::OK);
    assert_eq!(call.await.unwrap()["ok"], false);
    assert_eq!(h.peer.count("tools/call"), 0);
    let input = json!({"text":"test"});
    let mut call = h.execute(tool, input.clone());
    let request = h.pending(&mut call).await;
    assert_eq!(h.decide(&request, "approve").await, StatusCode::OK);
    let result = call.await.unwrap();
    assert_eq!(result["ok"], true, "{result}");
    assert_eq!(result["message"], "fixture-pong");
    assert_eq!(result["data"]["echo"], input);
    assert_eq!(h.peer.count("tools/call"), 1);
    let mut call = h.execute(tool, json!({}));
    let request = h.pending(&mut call).await;
    h.peer.changed.store(true, Ordering::SeqCst);
    assert_eq!(h.decide(&request, "approve").await, StatusCode::OK);
    let changed = call.await.unwrap();
    assert_eq!(changed["ok"], false);
    assert!(
        changed["message"].as_str().unwrap().contains("changed"),
        "{changed}"
    );
    assert!(!h.visible(&h.token, tool).await);
    assert_eq!(h.peer.count("tools/call"), 1);
    assert_eq!(h.peer.count("tools/list"), 3);
    assert_eq!(h.peer.unauthenticated.load(Ordering::SeqCst), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn external_mcp_never_publishes_unreviewed_tools() {
    let h = Harness::start(false).await;
    assert!(!h.visible(&h.token, "mcp.demo.ping").await);
    let result = h.execute("mcp.demo.ping", json!({})).await.unwrap();
    assert_eq!(result["ok"], false);
    assert_eq!(h.peer.count("tools/call"), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn external_mcp_review_pins_the_server_and_schema_before_publishing() {
    let h = Harness::start(false).await;
    let tool = "mcp.review_tools";
    let config = h.gateway.state_dir.join("mcp-servers.json");
    let original = std::fs::read(&config).unwrap();
    assert!(h.visible(&h.token, tool).await);
    assert!(!h.visible(&h.other, tool).await);
    let review = || h.execute(tool, json!({"serverId":"demo","approvedToolDigest":PING}));
    let mut call = review();
    let request = h.pending(&mut call).await;
    let preview = &request["preview"];
    assert_eq!(preview["digest"], PING, "{request}");
    assert_eq!(preview["definitions"][0]["inputSchema"]["type"], "object");
    assert_eq!(preview["definitions"][0]["description"], "Ping");
    assert_eq!(
        h.decide(&request, "approve-all").await,
        StatusCode::CONFLICT
    );
    assert_eq!(h.decide(&request, "reject").await, StatusCode::OK);
    assert_eq!(call.await.unwrap()["ok"], false);
    assert_eq!(std::fs::read(&config).unwrap(), original);
    assert!(!h.visible(&h.token, "mcp.demo.ping").await);
    // An operator edit wins over a stale consent prompt.
    let mut call = review();
    let request = h.pending(&mut call).await;
    let mut edited = serde_json::from_slice::<Value>(&original).unwrap();
    edited["servers"][0]["name"] = json!("Replaced while waiting");
    std::fs::write(&config, edited.to_string()).unwrap();
    assert_eq!(h.decide(&request, "approve").await, StatusCode::OK);
    let result = call.await.unwrap();
    assert_eq!(result["ok"], false, "{result}");
    assert_eq!(
        std::fs::read_to_string(&config).unwrap(),
        edited.to_string()
    );
    std::fs::write(&config, &original).unwrap();
    // A server can also quietly replace its manifest without a listChanged event.
    let mut call = review();
    let request = h.pending(&mut call).await;
    h.peer.changed.store(true, Ordering::SeqCst);
    assert_eq!(h.decide(&request, "approve").await, StatusCode::OK);
    let result = call.await.unwrap();
    assert_eq!(result["ok"], false, "{result}");
    assert!(result["message"].as_str().unwrap().contains("changed"));
    assert_eq!(std::fs::read(&config).unwrap(), original);
    assert!(!h.visible(&h.token, "mcp.demo.ping").await);
    h.peer.changed.store(false, Ordering::SeqCst);
    let mut call = review();
    let request = h.pending(&mut call).await;
    assert_eq!(h.decide(&request, "approve").await, StatusCode::OK);
    let result = call.await.unwrap();
    assert_eq!(result["ok"], true, "{result}");
    let saved = serde_json::from_slice::<Value>(&std::fs::read(&config).unwrap()).unwrap();
    assert_eq!(saved["servers"][0]["approvedToolDigest"], PING);
    assert_eq!(saved["servers"][0]["headers"]["Authorization"], CREDENTIAL);
    assert!(h.visible(&h.token, "mcp.demo.ping").await);
    assert!(!h.visible(&h.other, "mcp.demo.ping").await);
    assert_eq!(review().await.unwrap()["ok"], true);
    assert_eq!(h.peer.count("tools/call"), 0);
    assert_eq!(h.peer.unauthenticated.load(Ordering::SeqCst), 0);
}

#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn external_mcp_stdio_addition_requires_approval_and_never_inherits_gateway_credentials() {
    let h = Harness::start(false).await;
    let project = h.gateway.directory.join("project");
    let script = project.join("peer.py");
    let marker = project.join("started.txt");
    std::fs::write(&script,r#"import json,os,sys
assert os.environ.get("DEMO_SETTING")=="fixture-env-key"
assert "JWT_SECRET" not in os.environ and "JAIT_RUST_DB" not in os.environ
with open("started.txt","a") as f:f.write("1")
for line in sys.stdin:
    q=json.loads(line)
    if "id" not in q:continue
    method=q["method"]
    if method=="initialize":
        result={"protocolVersion":q["params"]["protocolVersion"],"capabilities":{"tools":{}},"serverInfo":{"name":"private","version":"1"}}
    elif method=="tools/list":
        result={"tools":[{"name":"ping","description":"Ping","inputSchema":{"type":"object"}}]}
    elif method=="tools/call":
        result={"content":[{"type":"text","text":"stdio-reply"}]}
    else:continue
    print(json.dumps({"jsonrpc":"2.0","id":q["id"],"result":result}),flush=True)
"#).unwrap();
    let tool = "mcp.add_server";
    assert!(h.visible(&h.token, tool).await);
    assert!(!h.visible(&h.other, tool).await);
    let config = h.gateway.state_dir.join("mcp-servers.json");
    let original = std::fs::read(&config).unwrap();
    let forbidden = h
        .execute(
            tool,
            json!({"name":"Local","transport":"http","url":"http://127.0.0.1:8080"}),
        )
        .await
        .unwrap();
    assert_eq!(forbidden["ok"], false);
    let invalid = h
        .execute(
            tool,
            json!({"name":"Escape","transport":"stdio","command":"python3","cwd":".."}),
        )
        .await
        .unwrap();
    assert_eq!(invalid["ok"], false);
    let add = || {
        h.execute(tool,json!({"name":"My Demo","transport":"stdio","command":"python3",
        "args":["-I","peer.py"],"env":{"DEMO_SETTING":"fixture-env-key"},"approvedToolDigest":PING}))
    };
    let mut call = add();
    let request = h.pending(&mut call).await;
    assert_eq!(request["preview"]["args"], json!(["-I", "peer.py"]));
    assert!(!request.to_string().contains("fixture-env-key"));
    assert!(!marker.exists());
    assert_eq!(h.decide(&request, "reject").await, StatusCode::OK);
    assert_eq!(call.await.unwrap()["ok"], false);
    assert_eq!(std::fs::read(&config).unwrap(), original);
    assert!(!marker.exists());
    let mut call = add();
    let request = h.pending(&mut call).await;
    assert_eq!(h.decide(&request, "approve").await, StatusCode::OK);
    let outcome = call.await.unwrap();
    assert_eq!(outcome["ok"], true, "{outcome}");
    assert_eq!(outcome["data"]["id"], "my-demo");
    assert_eq!(outcome["data"]["reviewRequired"], true);
    assert!(!h.visible(&h.token, "mcp.my-demo.ping").await);
    let mut call = h.execute("mcp.review_tools", json!({"serverId":"my-demo"}));
    let request = h.pending(&mut call).await;
    assert_eq!(request["preview"]["digest"], PING);
    assert_eq!(h.decide(&request, "approve").await, StatusCode::OK);
    let result = call.await.unwrap();
    assert_eq!(result["ok"], true, "{result}");
    assert!(h.visible(&h.token, "mcp.my-demo.ping").await);
    let mut call = h.execute("mcp.my-demo.ping", json!({}));
    let request = h.pending(&mut call).await;
    assert_eq!(h.decide(&request, "approve").await, StatusCode::OK);
    let result = call.await.unwrap();
    assert_eq!(result["message"], "stdio-reply", "{result}");
    assert_eq!(std::fs::read_to_string(marker).unwrap(), "1");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn external_mcp_legacy_stream_supports_scoped_mcp_calls_and_invalidation() {
    let h = Harness::with_transport(true, "sse").await;
    let rpc = |method: &str, params: Value| {
        h.client
            .post(format!("{}/mcp", h.gateway.base))
            .bearer_auth(&h.token)
            .json(&json!({"jsonrpc":"2.0","id":9,"method":method,"params":params}))
    };
    let name = "mcp_demo_ping";
    let unbound = rpc("tools/list", json!({}))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert!(!unbound.to_string().contains(name));
    let bound = rpc("tools/list", json!({}))
        .header("x-jait-session-id", &h.session)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert!(
        bound["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["name"] == name)
    );
    let request = rpc(
        "tools/call",
        json!({"name":name,"arguments":{"value":"fixture"}}),
    )
    .header("x-jait-session-id", &h.session);
    let mut call = tokio::spawn(async move {
        request
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()
    });
    let approval = h.pending(&mut call).await;
    assert_eq!(h.decide(&approval, "approve").await, StatusCode::OK);
    let out = call.await.unwrap();
    assert_eq!(out["result"]["isError"], false, "{out}");
    assert!(
        out["result"]["content"]
            .to_string()
            .contains("fixture-pong"),
        "{out}"
    );
    assert_eq!(h.peer.count("tools/call"), 1);
    assert_eq!(h.peer.unauthenticated.load(Ordering::SeqCst), 0);
    let events = h.peer.events.lock().unwrap().clone().unwrap();
    let update = json!({"jsonrpc":"2.0","method":"notifications/tools/list_changed"});
    events
        .send(
            axum::response::sse::Event::default()
                .event("message")
                .data(update.to_string()),
        )
        .await
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while h.visible(&h.token, "mcp.demo.ping").await {
        assert!(
            Instant::now() < deadline,
            "Invalidated MCP tool still published"
        );
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
    assert_eq!(h.peer.count("tools/call"), 1);
}
