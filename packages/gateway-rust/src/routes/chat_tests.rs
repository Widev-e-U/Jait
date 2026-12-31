use super::*;
use crate::{
    db,
    providers::openai_stream::{ParsedStream, SseDecoder, StreamFailure},
    runtime::chat_turn::{TurnEvent, TurnPersistence},
    security::{consent_executor::ToolResult, http_auth::sign_auth_token},
};
use futures_util::future::BoxFuture;
use tokio::sync::oneshot;

#[test]
fn paired_auto_start_checks_owned_account_and_persists_concrete_selection() {
    let db = db::open_database(std::path::Path::new(":memory:")).unwrap();
    db::migrate_database(&db).unwrap();
    db.execute_batch(
        "INSERT INTO users (id, username, password_hash, created_at, updated_at)
            VALUES ('owner', 'owner', 'fixture', 'old', 'old');
         INSERT INTO nodes (node_id, user_id, first_seen_at, last_seen_at, created_at, updated_at)
            VALUES ('node', 'owner', 'old', 'old', 'old', 'old');
         INSERT INTO node_permissions (node_id, capability, granted, updated_at)
            VALUES ('node', 'agent', 1, 'old');
         INSERT INTO projects (id, user_id, title, root_path, node_id, created_at, last_active_at, status)
            VALUES ('project', 'owner', 'Fixture', '/remote/work', 'node', 'old', 'old', 'active');
         INSERT INTO sessions (id, user_id, project_id, project_path, created_at, last_active_at, status)
            VALUES ('chat', 'owner', 'project', '/remote/work', 'old', 'old', 'active');
         INSERT INTO agent_threads (id, user_id, session_id, title, provider_id, model, reasoning_effort,
                                    working_directory, execution_node_id, status, created_at, updated_at)
            VALUES ('thread', 'owner', 'chat', 'Work', 'auto', 'stale-model', 'high',
                    '/remote/work/task', 'node', 'pending', 'old', 'old');",
    ).unwrap();
    let account = "codex-019f7eb3-bc14-784a-ad1d-e24718b934d6";
    let startup = RemoteStart {
        previous_status: "pending".into(),
        previous_session: None,
        provider: "auto".into(),
        routed: Some((account.into(), "selected-model".into())),
        grants: crate::providers::paired_mcp::Grants::from_public_url("https://gateway.example")
            .unwrap(),
    };
    assert_eq!(startup.selected_provider(), account);
    let binding = RemoteThreadBinding {
        owner: "owner".into(),
        thread_id: "thread".into(),
        chat_session: Some("chat".into()),
        node: "node".into(),
        provider_session: "fresh-session".into(),
    };
    let persisted = || {
        db.query_row(
            "SELECT provider_id, model FROM agent_threads WHERE id='thread'",
            [],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        )
        .unwrap()
    };
    assert!(startup.prepare(&db, &binding).unwrap().is_none());
    assert_eq!(persisted(), ("auto".into(), "stale-model".into()));
    db.execute(
        "INSERT INTO provider_accounts(id,user_id,provider_type,node_id,label,created_at,updated_at)
         VALUES (?1,'owner','codex','node','Work','old','old')",
        [account],
    ).unwrap();
    let (_lease, params) = startup.prepare(&db, &binding).unwrap().unwrap();
    assert_eq!(params["providerId"], account);
    assert_eq!(params["model"], "selected-model");
    assert_eq!(params["workingDirectory"], "/remote/work/task");
    assert!(params.get("reasoningEffort").is_none());
    assert_eq!(persisted(), (account.into(), "selected-model".into()));
}

#[test]
fn controlled_queue_keeps_native_provider_and_rejects_mismatched_selection() {
    let mut entry = json!({"content":"later","provider":"jait","model":"fixture","personaAgentId":null,
        "controlScope":{"session":"session","project":null,"path":null,"create":false,
          "choice":{"providerId":"jait","model":"fixture"}}});
    let matches = |entry: &Value| {
        let body = queued_request("session", entry).unwrap();
        body.controlled.unwrap().matches("session", &body.selection)
    };
    assert!(matches(&entry));
    entry["provider"] = json!("another");
    assert!(!matches(&entry));
    entry["provider"] = Value::Null;
    assert!(!matches(&entry));
    entry["controlScope"]["choice"]["providerId"] = Value::Null;
    assert!(!matches(&entry));
    entry["controlScope"] = Value::Null;
    assert!(queued_request("session", &entry).is_none());
}

#[test]
fn free_provider_limits_are_actionable_without_echoing_upstream_details() {
    use crate::providers::openai_stream::{FREE_USAGE_LIMIT, format_llm_error};
    let body = r#"{"error":{"type":"FreeUsageLimitError","message":"private account details"}}"#;
    let message = format_llm_error(429, body);
    assert_eq!(message, FREE_USAGE_LIMIT);
    let http = SessionTurnError::Turn(TurnError::ProviderHttp {
        status: 429,
        message,
    });
    assert_eq!(
        public_error_event(&http),
        json!({"type":"error","status":429,"message":FREE_USAGE_LIMIT})
    );
    let acp = SessionTurnError::Turn(TurnError::Provider(
        "RPC: Free usage limit reached. private details".into(),
    ));
    assert_eq!(
        public_error_event(&acp),
        json!({"type":"error","message":FREE_USAGE_LIMIT})
    );
    let credits = SessionTurnError::Turn(TurnError::Provider(
        "Your workspace is out of credits. Ask your workspace owner to refill in order to continue. Private details.".into(),
    ));
    assert_eq!(
        public_error_event(&credits),
        json!({"type":"error","message":"The provider workspace is out of credits."})
    );
    let unknown = SessionTurnError::Turn(TurnError::Provider("private details".into()));
    assert_eq!(
        public_error(&unknown),
        "The provider failed to complete the reply."
    );
}

#[test]
fn failure_alert_excludes_storage_stream_and_control_errors() {
    for error in [
        SessionTurnError::Storage("private".into()),
        SessionTurnError::Turn(TurnError::Persistence("private".into())),
        SessionTurnError::Turn(TurnError::EventConsumer),
        SessionTurnError::Turn(TurnError::Cancelled),
        SessionTurnError::Turn(TurnError::RoundLimit),
    ] {
        assert!(!notifiable_turn_error(&error));
    }
    assert!(notifiable_turn_error(&SessionTurnError::Turn(
        TurnError::Provider("private".into())
    )));
}

#[test]
fn terminal_errors_identify_the_failure_without_private_details() {
    for (failure, message) in [
        (
            TurnError::Provider(
                "ACP transport error: ACP connection closed before the response arrived private"
                    .into(),
            ),
            "The provider disconnected before the reply finished.",
        ),
        (
            TurnError::Provider("ACP callback reply timed out private".into()),
            "The provider request timed out.",
        ),
        (
            TurnError::Persistence("private".into()),
            "The gateway could not read or save the chat.",
        ),
        (TurnError::EventConsumer, "Chat event delivery failed."),
    ] {
        assert_eq!(
            public_error_event(&SessionTurnError::Turn(failure)),
            json!({"type":"error","message":message})
        );
    }
}

struct NoTools;
impl TurnTools for NoTools {
    fn execute<'a>(
        &'a self,
        _: &'a str,
        _: &'a Value,
        _: &'a ToolExecutionContext,
    ) -> BoxFuture<'a, Result<ToolResult, String>> {
        panic!("no tools advertised")
    }
}
struct TestProvider {
    request_tools: AtomicBool,
    pause: AtomicBool,
    started: AtomicBool,
    burst: usize,
    retain: AtomicBool,
    retained: Mutex<Option<EventSink>>,
    bodies: Mutex<Vec<Value>>,
}
impl TurnProvider for TestProvider {
    fn stream<'a>(
        &'a self,
        body: Value,
        _: &'a ProcessCancellation,
        sink: EventSink,
    ) -> BoxFuture<'a, Result<ParsedStream, StreamFailure>> {
        Box::pin(async move {
            let round = {
                let mut bodies = self.bodies.lock().unwrap();
                bodies.push(body);
                bodies.len()
            };
            self.started.store(true, Ordering::SeqCst);
            if self.request_tools.load(Ordering::SeqCst) {
                use crate::providers::openai_stream::{OpenAiFunction, OpenAiToolCall};
                return Ok(ParsedStream {
                    finish_reason: Some("tool_calls".into()),
                    tool_calls: vec![OpenAiToolCall {
                        id: format!("round-{round}"),
                        kind: "function".into(),
                        function: OpenAiFunction {
                            name: "fixture_unavailable_tool".into(),
                            arguments: "{}".into(),
                        },
                    }],
                    ..ParsedStream::default()
                });
            }
            if self.retain.load(Ordering::SeqCst) {
                *self.retained.lock().unwrap() = Some(sink.clone());
            }
            sink(json!({"type":"thinking","content":"reason"}))
                .await
                .map_err(StreamFailure::Other)?;
            let mut content = String::new();
            for _ in 0..self.burst {
                let text = "response fragment ";
                content.push_str(text);
                sink(json!({"type":"token","content":text}))
                    .await
                    .map_err(StreamFailure::Other)?;
            }
            if self.pause.load(Ordering::SeqCst) {
                return std::future::pending().await;
            }
            Ok(ParsedStream {
                content_text: content,
                thinking_text: "reason".into(),
                finish_reason: Some("stop".into()),
                ..ParsedStream::default()
            })
        })
    }
}
#[derive(Default)]
struct TestPrepareGate {
    entered: tokio::sync::Notify,
    release: tokio::sync::Notify,
    fail: bool,
}

struct TestRetirementGate {
    entered: oneshot::Sender<String>,
    release: oneshot::Receiver<()>,
}

struct TestFactory {
    provider: Arc<TestProvider>,
    calls: AtomicUsize,
    selections: Mutex<Vec<super::TurnSelection>>,
    next_prepare: Mutex<Option<Arc<TestPrepareGate>>>,
    next_retirement: Mutex<Option<TestRetirementGate>>,
}
impl ChatFactory for TestFactory {
    fn retire_provider_session<'a>(&'a self, session_id: &'a str) -> BoxFuture<'a, ()> {
        let gate = self.next_retirement.lock().unwrap().take();
        Box::pin(async move {
            if let Some(gate) = gate {
                let _ = gate.entered.send(session_id.to_owned());
                let _ = gate.release.await;
            }
        })
    }

    fn prepare(
        &self,
        user: AuthUser,
        session: SessionRecord,
        selection: super::TurnSelection,
    ) -> BoxFuture<'_, Result<PreparedChat, super::PrepareError>> {
        assert_eq!(user.id, "owner");
        assert_eq!(session.user_id.as_deref(), Some("owner"));
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.selections.lock().unwrap().push(selection.clone());
        // Like the settings factory, a choice this fixture cannot honor is refused, not replaced.
        if selection.provider.as_deref().is_some_and(|provider| {
            !["configured-provider", "other-configured-provider", "jait"].contains(&provider)
        }) {
            return Box::pin(async {
                Err(super::PrepareError::refused(400, "PROVIDER_NOT_CONFIGURED"))
            });
        }
        if selection
            .model
            .as_deref()
            .is_some_and(|model| model != "configured-model" && model != "other-configured-model")
        {
            return Box::pin(async {
                Err(super::PrepareError::refused(400, "MODEL_NOT_CONFIGURED"))
            });
        }
        let gate = self.next_prepare.lock().unwrap().take();
        Box::pin(async move {
            if let Some(gate) = gate {
                gate.entered.notify_one();
                gate.release.notified().await;
                if gate.fail {
                    return Err(super::PrepareError::refused(503, "FIXTURE_PREPARE_FAILED"));
                }
            }
            Ok(PreparedChat {
                steering: None,
                notification_model: None,
                config: TurnConfig {
                    spawn_host: None,
                    initial_tool_names: None,
                    model: "configured-model".into(),
                    tools: vec![],
                    rounds: crate::runtime::chat_turn::TurnRounds::Bounded(3),
                    max_tool_calls: 3,
                    max_history_bytes: 128 * 1024,
                    max_tool_result_bytes: 4096,
                    timeout: Some(Duration::from_secs(20)),
                },
                provider: self.provider.clone(),
                tools: Arc::new(NoTools),
            })
        })
    }
}
struct Fixture {
    auth: AuthState,
    routes: ChatRoutes,
    factory: Arc<TestFactory>,
    chat_updates: Arc<Mutex<Vec<Value>>>,
    client: reqwest::Client,
    url: String,
    token: String,
    shutdown: oneshot::Sender<()>,
    server: tokio::task::JoinHandle<Result<(), std::io::Error>>,
}
impl Fixture {
    async fn new(pause: bool, burst: usize, limits: ChatLimits) -> Self {
        Self::with_stop_hook(pause, burst, limits, None).await
    }
    async fn with_stop_hook(
        pause: bool,
        burst: usize,
        limits: ChatLimits,
        stop: Option<crate::routes::agent_control::StopAgents>,
    ) -> Self {
        Self::with_customizer(pause, burst, limits, stop, |_| {}).await
    }
    async fn with_customizer(
        pause: bool,
        burst: usize,
        limits: ChatLimits,
        stop: Option<crate::routes::agent_control::StopAgents>,
        customize: impl FnOnce(&mut ChatRoutes),
    ) -> Self {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/gateway-rust/chat-http")
            .join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&root).unwrap();
        let db = db::open_database(&root.join("http.sqlite")).unwrap();
        db::migrate_database(&db).unwrap();
        db.execute("INSERT INTO users(id,username,password_hash,created_at,updated_at) VALUES('owner','owner','unused','now','now')",[]).unwrap();
        for (id, owner, status) in [
            ("session", "owner", "active"),
            ("foreign", "other", "active"),
            ("archived", "owner", "archived"),
        ] {
            db.execute("INSERT INTO sessions(id,user_id,created_at,last_active_at,status) VALUES(?,?, 'now','now',?)",rusqlite::params![id,owner,status]).unwrap();
        }
        let auth = AuthState::new(db, "fixture-key".into()).unwrap();
        let factory = Arc::new(TestFactory {
            provider: Arc::new(TestProvider {
                request_tools: AtomicBool::new(false),
                pause: AtomicBool::new(pause),
                started: AtomicBool::new(false),
                burst,
                retain: AtomicBool::new(false),
                retained: Mutex::new(None),
                bodies: Mutex::new(Vec::new()),
            }),
            calls: AtomicUsize::new(0),
            selections: Mutex::new(Vec::new()),
            next_prepare: Mutex::new(None),
            next_retirement: Mutex::new(None),
        });
        let routes = ChatRoutes::new(
            auth.clone(),
            factory.clone(),
            SessionTurnManager::new(NonZeroU16::new(4).unwrap()),
            root,
        )
        .unwrap()
        .with_limits(limits)
        .unwrap();
        let chat_updates = Arc::new(Mutex::new(Vec::new()));
        let updates = chat_updates.clone();
        let mut routes = routes.with_user_events(Arc::new(move |_, kind, payload| {
            if kind == "chat.updated" {
                updates.lock().unwrap().push(payload["session"].clone());
            }
        }));
        customize(&mut routes);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (tx, rx) = oneshot::channel();
        let mut control = crate::routes::agent_control::AgentControlRoutes::new(auth.clone());
        let halt_chat = routes.clone();
        control.on_halt_persisted = Arc::new(move |_, owner| {
            halt_chat.cancel_owner_threads(owner);
            Ok(())
        });
        if let Some(stop) = stop {
            control.stop_running = stop;
        }
        let router = routes
            .router_without_trajectory()
            .merge(control.router())
            .merge(
                crate::routes::sessions::SessionRoutes::new(auth.clone(), String::new())
                    .router_with_chat_trajectory(Some(routes.clone())),
            )
            .merge(crate::routes::repo_proposals::RepoProposalRoutes::new(auth.clone()).router());
        let server = tokio::spawn(async move {
            axum::serve(listener, router)
                .with_graceful_shutdown(async {
                    let _ = rx.await;
                })
                .await
        });
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap();
        let token = sign_auth_token(
            &AuthUser {
                id: "owner".into(),
                username: "owner".into(),
            },
            "fixture-key",
        )
        .unwrap();
        Self {
            auth,
            routes,
            factory,
            chat_updates,
            client,
            url: format!("http://{address}"),
            token,
            shutdown: tx,
            server,
        }
    }
    fn post(&self, path: &str) -> reqwest::RequestBuilder {
        self.client
            .post(format!("{}{path}", self.url))
            .bearer_auth(&self.token)
    }
    fn get(&self, path: &str) -> reqwest::RequestBuilder {
        self.client
            .get(format!("{}{path}", self.url))
            .bearer_auth(&self.token)
    }
    fn patch(&self, path: &str) -> reqwest::RequestBuilder {
        self.client
            .patch(format!("{}{path}", self.url))
            .bearer_auth(&self.token)
    }
    async fn unread_count(&self) -> Value {
        self.get("/api/sessions/unread-count")
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap()
    }
    fn bodies(&self) -> Vec<Value> {
        self.factory.provider.bodies.lock().unwrap().clone()
    }
    async fn events(&self) -> Vec<TurnEvent> {
        SqliteTurnStore::new(self.auth.clone(), "owner".into(), "session".into())
            .unwrap()
            .load()
            .await
            .unwrap()
    }
    async fn finish(self) {
        self.routes.shutdown().await.unwrap();
        let _ = self.shutdown.send(());
        tokio::time::timeout(Duration::from_secs(2), self.server)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        self.auth.shutdown().await.unwrap();
    }
}
fn frames(body: &str) -> Vec<Value> {
    body.split("\n\n")
        .filter_map(|frame| frame.strip_prefix("data: "))
        .map(|json| serde_json::from_str(json).unwrap())
        .collect()
}
#[tokio::test]
async fn temporary_chat_end_revokes_an_open_send_and_live_reconnect() {
    let fixture = Fixture::new(true, 1, ChatLimits::default()).await;
    let chat: Value = fixture
        .post("/api/sessions")
        .json(&json!({"contextMode":"temporary","temporaryContext":"provided"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = chat["id"].as_str().unwrap();
    let session = format!("/api/sessions/{id}");
    let mut sending = fixture
        .post("/api/chat")
        .json(&json!({"sessionId":id,"content":"temporary-stream-content"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let mut output = Vec::new();
    while !String::from_utf8_lossy(&output).contains("response fragment") {
        output.extend_from_slice(&sending.chunk().await.unwrap().expect("active response"));
    }

    let busy = fixture
        .post("/api/chat")
        .json(&json!({"sessionId":id,"content":"another turn"}))
        .send()
        .await
        .unwrap();
    assert_eq!(busy.status(), 409);
    let mut reconnect = fixture
        .get(&format!("{session}/stream"))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let observed = reconnect.chunk().await.unwrap().expect("live snapshot");
    assert!(String::from_utf8_lossy(&observed).contains("temporary-stream-content"));
    let ended = fixture
        .client
        .delete(format!("{}{session}", fixture.url))
        .bearer_auth(&fixture.token)
        .send()
        .await
        .unwrap();
    assert_eq!(ended.status(), 200);
    assert!(reconnect.chunk().await.unwrap().is_none());
    assert!(sending.chunk().await.unwrap().is_none());
    for path in [
        session.clone(),
        format!("{session}/messages"),
        format!("{session}/events"),
    ] {
        assert_eq!(fixture.get(&path).send().await.unwrap().status(), 404);
    }
    fixture.finish().await;
}

#[tokio::test]
async fn authentication_origin_and_active_ownership_gate_factory_and_execution() {
    let fixture = Fixture::new(false, 1, ChatLimits::default()).await;
    assert_eq!(
        fixture
            .client
            .post(format!("{}/api/chat", fixture.url))
            .json(&json!({"sessionId":"session","content":"hi"}))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert_eq!(
        fixture
            .client
            .post(format!("{}/api/chat", fixture.url))
            .header(header::COOKIE, format!("jait_token={}", fixture.token))
            .header(header::ORIGIN, "https://untrusted.invalid")
            .json(&json!({"sessionId":"session","content":"hi"}))
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    let missing = sign_auth_token(
        &AuthUser {
            id: "deleted-user".into(),
            username: "deleted".into(),
        },
        "fixture-key",
    )
    .unwrap();
    assert_eq!(
        fixture
            .client
            .post(format!("{}/api/chat", fixture.url))
            .bearer_auth(missing)
            .json(&json!({"sessionId":"session","content":"hi"}))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    for session in ["foreign", "archived", "unknown"] {
        assert_eq!(
            fixture
                .post("/api/chat")
                .json(&json!({"sessionId":session,"content":"hi"}))
                .send()
                .await
                .unwrap()
                .status(),
            404
        );
    }
    assert_eq!(fixture.factory.calls.load(Ordering::SeqCst), 0);
    assert!(fixture.events().await.is_empty());
    fixture.finish().await;
}
#[tokio::test]
async fn submitted_chat_stays_read_while_streaming() {
    let fixture = Fixture::new(true, 1, ChatLimits::default()).await;
    fixture
        .auth
        .with_database(|db| {
            db.execute(
                "UPDATE sessions SET last_active_at=?1,viewed_at=?1 WHERE id='session'",
                ["2026-10-21T00:00:00.000Z"],
            )?;
            Ok(())
        })
        .await
        .unwrap();

    let stream = fixture
        .post("/api/chat")
        .json(&json!({"sessionId":"session","content":"hi"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    // The provider emits frames and stays paused until shutdown.
    let body = read_until_type(stream, &["token"]).await;
    assert!(frames(&body).iter().any(|frame| frame["type"] == "token"));
    let badge = fixture.unread_count().await;
    let updates = fixture.chat_updates.lock().unwrap().clone();
    fixture.finish().await;
    assert_eq!(badge, json!({"count":0}));
    assert_eq!(updates.len(), 1);
    assert_eq!(updates[0]["id"], "session");
    assert_eq!(updates[0]["viewedAt"], updates[0]["lastActiveAt"]);
}
#[tokio::test]
async fn chat_round_limit_offers_continue_without_a_completion_notification() {
    let (sent, mut alerts) = tokio::sync::mpsc::unbounded_channel();
    let fixture = Fixture::with_customizer(false, 1, ChatLimits::default(), None, move |routes| {
        routes.completion = Some(Arc::new(move |turn| {
            sent.send(turn.session).unwrap();
            Box::pin(async {})
        }));
    })
    .await;
    let provider = &fixture.factory.provider;
    provider.request_tools.store(true, Ordering::SeqCst);
    let response = fixture
        .post("/api/chat")
        .json(&json!({"sessionId":"session","content":"exhaust the tool rounds"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let terminal = frames(&response.text().await.unwrap()).pop().unwrap();
    assert_eq!(terminal["type"], "done", "{terminal:?}");
    assert_eq!(terminal["hit_max_rounds"], true);
    assert_eq!(terminal["session_id"], "session");
    assert_eq!(provider.bodies.lock().unwrap().len(), 3);
    let replay = fixture
        .get("/api/sessions/session/events")
        .header("Last-Event-ID", "0")
        .send()
        .await
        .unwrap();
    assert_eq!(replay.status(), 200);
    let mut replayed = frame_payloads(&read_until_type(replay, &["done"]).await)
        .pop()
        .unwrap();
    assert_eq!(
        replayed.as_object_mut().unwrap().remove("replay"),
        Some(json!(true))
    );
    assert_eq!(replayed, terminal);
    assert!(
        tokio::time::timeout(Duration::from_millis(500), alerts.recv())
            .await
            .is_err()
    );
    provider.request_tools.store(false, Ordering::SeqCst);
    let response = fixture
        .post("/api/chat")
        .json(&json!({"sessionId":"session","content":"follow up please"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let followup = frames(&response.text().await.unwrap()).pop().unwrap();
    assert_eq!(followup["type"], "done");
    assert_ne!(followup["hit_max_rounds"], true);
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(5), alerts.recv())
            .await
            .unwrap()
            .as_deref(),
        Some("session")
    );
    fixture.finish().await;
}

#[tokio::test]
async fn sse_frames_persist_and_messages_endpoint_projects_completed_turn() {
    let fixture = Fixture::new(false, 2, ChatLimits::default()).await;
    let response = fixture
        .post("/api/chat")
        .json(&json!({"session_id":"session","message":"hi"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(
        response.headers()[header::CONTENT_TYPE],
        "text/event-stream"
    );
    let body = response.text().await.unwrap();
    let frames = frames(&body);
    assert_eq!(frames[0]["type"], "thinking");
    assert_eq!(frames[1]["type"], "token");
    assert_eq!(frames.last().unwrap()["type"], "done");
    assert_eq!(frames.last().unwrap()["session_id"], "session");
    let events = fixture.events().await;
    assert_eq!(events.len(), 2);
    assert!(
        matches!(&events[1],TurnEvent::Assistant{content,thinking,..}if content=="response fragment response fragment "&&thinking=="reason")
    );
    let projection = fixture
        .get("/api/sessions/session/messages?limit=5")
        .send()
        .await
        .unwrap();
    assert_eq!(projection.status(), 200);
    let projection: Value = projection.json().await.unwrap();
    let activity = frames.last().unwrap()["last_active_at"].as_str().unwrap();
    assert_eq!(projection["lastActiveAt"], activity);
    assert_eq!(projection["streaming"], false);
    assert_eq!(projection["messages"].as_array().unwrap().len(), 2);

    // Opening the transcript acknowledges the activity returned by the snapshot.
    assert_eq!(fixture.unread_count().await, json!({"count":1}));
    let viewed: Value = fixture
        .post("/api/sessions/session/viewed")
        .json(&json!({"lastActiveAt":projection["lastActiveAt"]}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(viewed["session"]["viewedAt"], activity);
    assert_eq!(fixture.unread_count().await, json!({"count":0}));
    fixture.finish().await;
}
#[tokio::test]
async fn web_chat_payload_and_legacy_aliases_preserve_content() {
    let fixture = Fixture::new(false, 1, ChatLimits::default()).await;
    for (payload, expected) in [
        (
            json!({"sessionId":"session","content":"web message"}),
            "web message",
        ),
        (
            json!({"session_id":"session","message":"legacy message"}),
            "legacy message",
        ),
    ] {
        let response = fixture
            .post("/api/chat")
            .json(&payload)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(
            frames(&response.text().await.unwrap()).last().unwrap()["type"],
            "done"
        );
        assert!(
            fixture.events().await.iter().any(
                |event| matches!(event, TurnEvent::User { content, .. } if content == expected)
            )
        );
    }
    fixture.finish().await;
}

#[tokio::test]
async fn web_options_are_explicitly_rejected_before_preparation() {
    let fixture = Fixture::new(false, 1, ChatLimits::default()).await;
    for (option, value) in [
        ("_queuedDrain", json!(true)),
        ("_queuedMessageId", json!("queue")),
        ("_recoveryAttempts", json!(1)),
    ] {
        let mut payload = json!({"sessionId":"session","content":"hi"});
        payload[option] = value;
        let response = fixture
            .post("/api/chat")
            .json(&payload)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 400, "{option}");
        let body: Value = response.json().await.unwrap();
        assert_eq!(
            body,
            json!({"error":"UNSUPPORTED_CHAT_OPTION","option":option})
        );
    }

    let response = fixture
        .post("/api/chat")
        .json(&json!({"sessionId":"session","content":"hi","unexpected":true}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 400);
    assert_eq!(
        response.json::<Value>().await.unwrap()["error"],
        "INVALID_CHAT_REQUEST"
    );
    assert_eq!(fixture.factory.calls.load(Ordering::SeqCst), 0);
    assert!(fixture.events().await.is_empty());
    fixture.finish().await;
}

/// A notification follows prior turns and ignores ordinary content in the same request.
#[tokio::test]
async fn system_notification_appends_a_hidden_user_message_after_the_real_turn() {
    let fixture = Fixture::new(false, 1, ChatLimits::default()).await;
    let real = fixture
        .post("/api/chat")
        .json(&json!({"sessionId":"session","content":"Real question"}))
        .send()
        .await
        .unwrap();
    assert_eq!(real.status(), 200);
    assert_eq!(
        frames(&real.text().await.unwrap()).last().unwrap()["type"],
        "done"
    );
    let response = fixture
        .post("/api/chat")
        .json(&json!({
            "sessionId":"session",
            "content":"Ignored content",
            "provider":"jait",
            "_systemNotification":"  Loop instructions  ",
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(
        frames(&response.text().await.unwrap()).last().unwrap()["type"],
        "done"
    );
    assert_eq!(
        fixture.factory.selections.lock().unwrap()[1]
            .provider
            .as_deref(),
        Some("jait")
    );
    let bodies = fixture.bodies();
    let messages = bodies.last().unwrap()["messages"].as_array().unwrap();
    let user_turns: Vec<_> = messages
        .iter()
        .filter(|message| message["role"] == "user")
        .collect();
    assert_eq!(user_turns.len(), 2);
    assert_eq!(user_turns[0]["content"], "Real question");
    assert_eq!(user_turns[1]["content"], "  Loop instructions  ");
    let projection: Value = fixture
        .get("/api/sessions/session/messages?limit=5")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let users: Vec<_> = projection["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|message| message["role"] == "user")
        .map(|message| message["content"].as_str().unwrap())
        .collect();
    assert_eq!(users, vec!["Real question"]);
    let hidden_text_persisted = fixture.auth.with_database(|db| {
        Ok(db.query_row(
            "SELECT EXISTS(SELECT 1 FROM session_events WHERE session_id='session' AND instr(payload, 'Loop instructions') > 0)",
            [],
            |row| row.get::<_, bool>(0),
        )?)
    }).await.unwrap();
    assert!(!hidden_text_persisted);
    fixture.finish().await;
}

/// chat.ts:4189: a continuation carries its instruction as content, so no user text is required.
#[tokio::test]
async fn system_notification_alone_is_accepted_without_user_content() {
    let fixture = Fixture::new(false, 1, ChatLimits::default()).await;
    let response = fixture
        .post("/api/chat")
        .json(&json!({
            "sessionId":"session",
            "_systemNotification":"Loop instructions",
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(
        frames(&response.text().await.unwrap()).last().unwrap()["type"],
        "done"
    );
    fixture.finish().await;
}

/// chat.ts:4189: without user text or a hidden notification the send is still refused.
#[tokio::test]
async fn blank_system_notification_still_requires_content() {
    let fixture = Fixture::new(false, 1, ChatLimits::default()).await;
    for notification in [None, Some(json!("   ")), Some(json!(7))] {
        let mut payload = json!({"sessionId":"session","content":""});
        if let Some(notification) = notification {
            payload["_systemNotification"] = notification;
        }
        let response = fixture
            .post("/api/chat")
            .json(&payload)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 400, "{payload}");
        assert_eq!(
            response.json::<Value>().await.unwrap(),
            json!({"error":"INVALID_CHAT_REQUEST"})
        );
    }
    assert_eq!(fixture.factory.calls.load(Ordering::SeqCst), 0);
    fixture.finish().await;
}

/// chat.ts:4159-4161: the notice is a short display line. It is persisted for the reader as a gray
/// `system` row and never becomes provider content.
#[tokio::test]
async fn system_notice_is_persisted_for_display_but_never_sent_to_the_provider() {
    let fixture = Fixture::new(false, 1, ChatLimits::default()).await;
    let response = fixture
        .post("/api/chat")
        .json(&json!({
            "sessionId":"session",
            "content":"Real question",
            "_systemNotification":"Loop instructions",
            "_systemNotice":"  Resumed the loop.  ",
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let stream = frames(&response.text().await.unwrap());
    assert_eq!(stream.last().unwrap()["type"], "done");
    assert_eq!(
        stream[0],
        json!({
            "type":"request",
            "content":"",
            "systemNotice":true,
            "noticeText":"Resumed the loop."
        })
    );
    let bodies = fixture.bodies();
    let messages = bodies.last().unwrap()["messages"].as_array().unwrap();
    assert!(messages.iter().all(|message| {
        !message["content"]
            .as_str()
            .unwrap_or_default()
            .contains("Resumed the loop")
    }));
    let projection = fixture
        .get("/api/sessions/session/messages?limit=5")
        .send()
        .await
        .unwrap();
    assert_eq!(projection.status(), 200);
    let projection: Value = projection.json().await.unwrap();
    assert!(
        projection["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|message| {
                message["role"] == "system"
                    && message["content"] == "Resumed the loop."
                    && message["systemNotice"] == true
            })
    );
    fixture.finish().await;
}

/// chat.ts:4233-4237: a continuation carrying a stale `_loopRevision` is dropped with a 202
/// `{"ok":true,"skipped":"loop-changed"}` before admission; a matching revision runs the turn.
#[tokio::test]
async fn loop_revision_skips_stale_continuations_and_runs_matching_ones() {
    let fixture = Fixture::new(false, 1, ChatLimits::default()).await;
    let (status, revision) = fixture
        .auth
        .with_database(|db| {
            let loop_record = crate::services::chat_loops::ChatLoopService::new(
                db,
                crate::services::chat_loops::LoopRuntime::default(),
            )
            .goal_with_options(
                "session",
                Some(&json!("Ship parity")),
                Some(&json!(["Ship parity"])),
                Some("owner"),
                None,
                None,
                None,
                None,
                None,
                None,
            )?;
            Ok::<_, Box<dyn std::error::Error + Send + Sync>>((
                loop_record.status,
                loop_record.revision,
            ))
        })
        .await
        .unwrap();
    assert_eq!(status, "running");
    // A stale revision is dropped before admission: no provider call.
    let stale = fixture
        .post("/api/chat")
        .json(&json!({
            "sessionId":"session",
            "content":"",
            "_systemNotification":"Next message to yourself",
            "_loopRevision": revision + 1.0,
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(stale.status(), 202);
    assert_eq!(
        stale.json::<Value>().await.unwrap(),
        json!({"ok":true,"skipped":"loop-changed"})
    );
    assert_eq!(fixture.factory.calls.load(Ordering::SeqCst), 0);
    // A revision without a hidden notification is not a loop continuation either.
    let plain = fixture
        .post("/api/chat")
        .json(&json!({
            "sessionId":"session",
            "content":"A direct message",
            "_loopRevision": revision,
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(plain.status(), 202);
    assert_eq!(
        plain.json::<Value>().await.unwrap(),
        json!({"ok":true,"skipped":"loop-changed"})
    );
    assert_eq!(fixture.factory.calls.load(Ordering::SeqCst), 0);
    // The matching revision runs the continuation turn.
    let current = fixture
        .post("/api/chat")
        .json(&json!({
            "sessionId":"session",
            "content":"",
            "_systemNotification":"Next message to yourself",
            "_loopRevision": revision,
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(current.status(), 200);
    assert_eq!(
        frames(&current.text().await.unwrap()).last().unwrap()["type"],
        "done"
    );
    assert_eq!(fixture.factory.calls.load(Ordering::SeqCst), 1);
    let loop_record: Value = fixture
        .get("/api/sessions/session/loop")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        loop_record["loop"]["iteration"].as_f64(),
        Some(1.0),
        "{loop_record}"
    );
    assert!(
        loop_record["loop"]["lastTurnDurationMs"].is_number(),
        "{loop_record}"
    );
    fixture.finish().await;
}

#[tokio::test]
async fn saved_wait_without_a_result_pauses_once_before_automatic_dispatch() {
    use crate::services::{
        background_command_monitor::{BackgroundCommandMonitor, ExternalOptions},
        chat_loops::ChatLoopService,
        system_one::{HttpDecisionTransport, SystemOne},
    };
    let fixture = Fixture::new(false, 1, ChatLimits::default()).await;
    let running = BackgroundCommandMonitor::new();
    assert!(running.track_external(
        ExternalOptions {
            session_id: "session".into(),
            terminal_id: "terminal".into(),
            command: "fixture".into(),
            started_at: 0.0,
            should_notify: None,
            on_cancel: None,
            execution_id: Some("missing".into()),
            get_output: None,
        },
        Box::pin(std::future::pending()),
    ));
    let tracked = running.clone();
    let revision = fixture
        .auth
        .with_database(move |db| {
            let service =
                ChatLoopService::new(db, Default::default()).with_background_monitor(&tracked);
            let goal = service.goal(
                "session",
                Some(&json!("Verify the build")),
                Some(&json!(["Check status"])),
                Some("owner"),
            )?;
            let checkpoint = service.check(
                "session",
                &json!({
                    "revision": goal.revision,
                    "outcome": "continue",
                    "summary": "Waiting for a command",
                    "nextMessage": "Verify the result",
                    "waitForExecution": {"terminalId":"terminal","executionId":"missing"}
                }),
                Some("owner"),
            )?;
            Ok::<_, Box<dyn std::error::Error + Send + Sync>>(checkpoint.revision)
        })
        .await
        .unwrap();
    let reviewer = SystemOne::new(Arc::new(HttpDecisionTransport::new(1 << 20).unwrap()));
    assert!(
        loops::dispatch(&fixture.routes, "session", &running, &reviewer)
            .await
            .is_none()
    );
    assert_eq!(fixture.factory.calls.load(Ordering::SeqCst), 0);
    fixture
        .auth
        .with_database(move |db| {
            let state = ChatLoopService::new(db, Default::default())
                .get("session", Some("owner"))?
                .unwrap();
            assert_eq!(state.status, "running");
            assert_eq!(state.revision, revision);
            Ok::<_, Box<dyn std::error::Error + Send + Sync>>(())
        })
        .await
        .unwrap();
    running
        .cancel_execution("session", "terminal", "missing")
        .unwrap();
    // Restart with the saved checkpoint but without watcher history or a receipt.
    let monitor = BackgroundCommandMonitor::new();
    for _ in 0..2 {
        assert!(
            loops::dispatch(&fixture.routes, "session", &monitor, &reviewer)
                .await
                .is_none()
        );
        assert_eq!(fixture.factory.calls.load(Ordering::SeqCst), 0);
        let state = fixture
            .auth
            .with_database(|db| {
                Ok(ChatLoopService::new(db, Default::default()).get("session", Some("owner")))
            })
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(state.status, "paused");
        assert_eq!(state.revision, revision + 1.0);
        assert!(state.wait_for_execution.is_some());
        assert!(String::from_utf16_lossy(&state.summary.0).contains("could not be verified"));
        assert_eq!(state.iteration, 0.0);
    }
    fixture.finish().await;
}

#[tokio::test]
async fn loop_resume_http_control_wakes_owner_session() {
    let mut fixture = Fixture::new(false, 1, ChatLimits::default()).await;
    fixture
        .auth
        .with_database(|db| {
            crate::services::chat_loops::ChatLoopService::new(
                db,
                crate::services::chat_loops::LoopRuntime::default(),
            )
            .goal_with_options(
                "session",
                Some(&json!("Ship parity")),
                Some(&json!(["Ship parity"])),
                Some("owner"),
                None,
                None,
                None,
                None,
                None,
                None,
            )?;
            Ok::<_, Box<dyn std::error::Error + Send + Sync>>(())
        })
        .await
        .unwrap();
    let paused = fixture
        .post("/api/sessions/session/loop")
        .json(&json!({"action":"pause"}))
        .send()
        .await
        .unwrap();
    assert_eq!(paused.status(), 200);
    let (wake_tx, mut wake_rx) = tokio::sync::mpsc::unbounded_channel();
    fixture.routes.loop_wake = Some(wake_tx);
    let router = fixture.routes.router();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let resumed_server = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    let resumed = fixture
        .client
        .post(format!("http://{address}/api/sessions/session/loop"))
        .bearer_auth(&fixture.token)
        .json(&json!({"action":"resume"}))
        .send()
        .await
        .unwrap();
    assert_eq!(resumed.status(), 200);
    let woken = tokio::time::timeout(std::time::Duration::from_secs(1), wake_rx.recv())
        .await
        .expect("loop resume should wake the session");
    assert_eq!(woken.as_deref(), Some("session"));
    resumed_server.abort();
    fixture.finish().await;
}

#[tokio::test]
async fn web_options_are_validated_before_preparation() {
    let fixture = Fixture::new(false, 1, ChatLimits::default()).await;
    // Malformed values are refused by the route itself.
    for (option, value, expected) in [
        (
            "mode",
            json!("unknown"),
            json!({"error":"UNSUPPORTED_CHAT_OPTION","option":"mode"}),
        ),
        (
            "runtimeMode",
            json!("guarded"),
            json!({"error":"INVALID_CHAT_REQUEST"}),
        ),
        (
            "runtimeMode",
            json!(1),
            json!({"error":"INVALID_CHAT_REQUEST"}),
        ),
        (
            "responseStyle",
            json!("concise"),
            json!({"error":"INVALID_CHAT_REQUEST"}),
        ),
        (
            "reasoningEffort",
            json!("high power"),
            json!({"error":"INVALID_CHAT_REQUEST"}),
        ),
        (
            "reasoningEffort",
            json!(3),
            json!({"error":"INVALID_CHAT_REQUEST"}),
        ),
        ("model", json!(7), json!({"error":"INVALID_CHAT_REQUEST"})),
        (
            "provider",
            json!(false),
            json!({"error":"INVALID_CHAT_REQUEST"}),
        ),
        (
            "displaySegments",
            json!({"type":"text"}),
            json!({"error":"INVALID_CHAT_REQUEST"}),
        ),
        (
            "displaySegments",
            json!([{"text":"no type"}]),
            json!({"error":"INVALID_CHAT_REQUEST"}),
        ),
    ] {
        let mut payload = json!({"sessionId":"session","content":"hi"});
        payload[option] = value;
        let response = fixture
            .post("/api/chat")
            .json(&payload)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 400, "{option}");
        assert_eq!(
            response.json::<Value>().await.unwrap(),
            expected,
            "{option}"
        );
    }
    assert_eq!(fixture.factory.calls.load(Ordering::SeqCst), 0);
    assert!(fixture.events().await.is_empty());
    // Choices the owner's configuration decides on reach the factory, and it refuses them itself.
    for (option, value, expected) in [
        (
            "provider",
            json!("untrusted"),
            json!({"error":"PROVIDER_NOT_CONFIGURED"}),
        ),
        (
            "model",
            json!("other-model"),
            json!({"error":"MODEL_NOT_CONFIGURED"}),
        ),
    ] {
        let mut payload = json!({"sessionId":"session","content":"hi"});
        payload[option] = value;
        let response = fixture
            .post("/api/chat")
            .json(&payload)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 400, "{option}");
        assert_eq!(
            response.json::<Value>().await.unwrap(),
            expected,
            "{option}"
        );
    }
    assert_eq!(fixture.factory.calls.load(Ordering::SeqCst), 2);
    assert!(fixture.events().await.is_empty());
    // The web client's shape for a supervised turn is accepted and runs.
    let response = fixture
        .post("/api/chat")
        .json(&json!({
            "sessionId": "session",
            "content": "hi",
            "clientMessageId": "user-abcdefgh",
            "mode": "agent",
            "runtimeMode": "supervised",
            "reasoningEffort": null,
            "model": "configured-model",
            "displaySegments": [{"type": "text", "text": "hi"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(
        frames(&response.text().await.unwrap()).last().unwrap()["type"],
        "done"
    );
    assert_eq!(fixture.factory.calls.load(Ordering::SeqCst), 3);
    fixture.finish().await;
}

#[tokio::test]
async fn chat_runtime_mode_uses_owner_default_until_session_override() {
    use crate::providers::contracts::RuntimeMode::{FullAccess, Supervised};
    let fixture = Fixture::new(false, 1, ChatLimits::default()).await;
    fixture
        .auth
        .with_database(|db| {
            UserService::new(db).update_settings(
                "owner",
                crate::services::users::UserSettingsPatch {
                    default_chat_runtime_mode: Some("full-access".into()),
                    ..Default::default()
                },
            )?;
            Ok(())
        })
        .await
        .unwrap();
    for (extra, expected) in [
        (json!({}), FullAccess),
        (json!({"clientMessageId":"user-abcdefgh"}), FullAccess),
        (json!({"runtimeMode":"supervised"}), Supervised),
        (json!({}), Supervised),
    ] {
        let mut body = json!({"sessionId":"session","content":"hi","model":"configured-model"});
        body.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        let response = fixture.post("/api/chat").json(&body).send().await.unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(
            frames(&response.text().await.unwrap()).last().unwrap()["type"],
            "done"
        );
        let selections = fixture.factory.selections.lock().unwrap();
        assert_eq!(selections.last().unwrap().runtime_mode, Some(expected));
    }
    fixture.finish().await;
}

#[tokio::test]
async fn full_access_chat_turn_is_accepted_and_inherited_from_saved_preference() {
    let fixture = Fixture::new(false, 1, ChatLimits::default()).await;
    let response = fixture
        .post("/api/chat")
        .json(&json!({
            "sessionId": "session",
            "content": "hi",
            "runtimeMode": "full-access",
            "model": "configured-model"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(
        frames(&response.text().await.unwrap()).last().unwrap()["type"],
        "done"
    );
    // A turn that does not repeat the choice inherits the saved full-access preference.
    let response = fixture
        .post("/api/chat")
        .json(&json!({
            "sessionId": "session",
            "content": "hi again",
            "model": "configured-model"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(
        frames(&response.text().await.unwrap()).last().unwrap()["type"],
        "done"
    );
    let selections = fixture.factory.selections.lock().unwrap().clone();
    assert_eq!(selections.len(), 2);
    assert_eq!(
        selections[0].runtime_mode,
        Some(crate::providers::contracts::RuntimeMode::FullAccess)
    );
    assert_eq!(selections[1].runtime_mode, selections[0].runtime_mode);
    assert_eq!(
        crate::security::consent_executor::RuntimeMode::from(selections[1].runtime_mode.unwrap()),
        crate::security::consent_executor::RuntimeMode::FullAccess
    );
    fixture.finish().await;
}

#[tokio::test]
async fn request_limits_and_execution_configuration_fields_are_rejected() {
    let limits = ChatLimits {
        body_bytes: 1024,
        ..ChatLimits::default()
    };
    let fixture = Fixture::new(false, 1, limits).await;
    // `provider` is a choice the factory checks against the owner's configuration, so it is covered by
    // web_options_are_validated_before_preparation instead of this list of refused-before-preparation fields.
    for field in ["runtimeMode", "projectRoot", "openaiBaseUrl", "userId"] {
        let mut input = json!({"sessionId":"session","content":"hi"});
        input[field] = json!("untrusted");
        assert_eq!(
            fixture
                .post("/api/chat")
                .json(&input)
                .send()
                .await
                .unwrap()
                .status(),
            400
        );
    }
    assert_eq!(
        fixture
            .post("/api/chat")
            .header(header::CONTENT_TYPE, "application/json")
            .body("x".repeat(1025))
            .send()
            .await
            .unwrap()
            .status(),
        413
    );
    assert_eq!(
        fixture
            .post("/api/chat")
            .header(header::CONTENT_TYPE, "application/json")
            .body("{")
            .send()
            .await
            .unwrap()
            .status(),
        400
    );
    assert_eq!(
        fixture
            .get("/api/sessions/session/messages?before=invalid")
            .send()
            .await
            .unwrap()
            .status(),
        400
    );
    assert_eq!(
        fixture
            .get("/api/sessions/session/messages?limit=1&limit=2")
            .send()
            .await
            .unwrap()
            .status(),
        400
    );
    assert_eq!(fixture.factory.calls.load(Ordering::SeqCst), 0);
    fixture.finish().await;
}
#[tokio::test]
async fn same_session_send_queues_and_owner_cancel_persists_partial_then_runs_the_queue() {
    let fixture = Fixture::new(true, 1, ChatLimits::default()).await;
    let mut first = fixture
        .post("/api/chat")
        .json(&json!({"sessionId":"session","content":"hi"}))
        .send()
        .await
        .unwrap();
    first.chunk().await.unwrap().unwrap();
    let synthetic = fixture
        .post("/api/chat")
        .json(&json!({"sessionId":"session","_systemNotification":"Check progress"}))
        .send()
        .await
        .unwrap();
    assert_eq!(synthetic.status(), 202);
    assert_eq!(
        synthetic.json::<Value>().await.unwrap(),
        json!({"ok":true,"skipped":"already-streaming"})
    );
    // A send during the running turn joins the session's queue instead of starting a second turn.
    let queued = fixture
        .post("/api/chat")
        .json(&json!({"sessionId":"session","content":"again"}))
        .send()
        .await
        .unwrap();
    assert_eq!(queued.status(), 202);
    assert!(queued.text().await.unwrap().contains("\"type\":\"queued\""));
    assert_eq!(
        fixture
            .post("/api/chat/cancel")
            .json(&json!({"sessionId":"foreign"}))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    let projection: Value = fixture
        .get("/api/sessions/session/messages")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(projection["streaming"], true);
    let cancelled: Value = fixture
        .post("/api/sessions/session/cancel")
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(cancelled["cancelled"], true);
    let rest = first.text().await.unwrap();
    assert!(
        frames(&rest)
            .iter()
            .any(|event| event["type"] == "done" && event["cancelled"] == true)
    );
    assert!(
        matches!(&fixture.events().await[1],TurnEvent::Assistant{content,tool_calls,..}if content=="response fragment "&&tool_calls.is_empty())
    );
    // The queued send starts by itself once the cancelled turn releases the session. The provider
    // stays paused, so the session is busy until the explicit cancel below.
    wait_for_running_turn(&fixture, "again").await;
    let rerun: Value = fixture
        .post("/api/sessions/session/cancel")
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(rerun["cancelled"], true);
    fixture.finish().await;
}
/// Waits until a turn whose message is `content` is running for the session.
async fn wait_for_running_turn(fixture: &Fixture, content: &str) {
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let events = fixture.events().await;
            let started = events
                .iter()
                .any(|event| matches!(event, TurnEvent::User { content: text } if text == content));
            let running = fixture
                .routes
                .active
                .turns
                .lock()
                .unwrap()
                .contains_key("session");
            if started && running {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
}
#[tokio::test]
async fn queued_turn_resumes_after_another_session_releases_capacity() {
    let limits = ChatLimits {
        max_active: NonZeroU16::new(1).unwrap(),
        ..ChatLimits::default()
    };
    let fixture = Fixture::new(true, 1, limits).await;
    let blocker = match fixture.routes.try_admit("owner", "other-session", false) {
        Ok(lease) => lease,
        Err(_) => panic!("capacity blocker should be admitted"),
    };
    fixture
        .auth
        .with_database(|db| {
            chat_queue::store(
                db,
                "session",
                &[json!({"id":"waiting", "content":"waiting"})],
                &[],
            )?;
            Ok(())
        })
        .await
        .unwrap();

    fixture.routes.drain_queued("owner", "session").await;
    assert_eq!(fixture.factory.calls.load(Ordering::SeqCst), 0);
    drop(blocker);
    wait_for_running_turn(&fixture, "waiting").await;
    fixture.routes.close();
    fixture.finish().await;
}
#[tokio::test]
async fn queued_turn_resumes_when_capacity_lease_drops_outside_runtime() {
    let limits = ChatLimits {
        max_active: NonZeroU16::new(1).unwrap(),
        ..ChatLimits::default()
    };
    let fixture = Fixture::new(true, 1, limits).await;
    let blocker = fixture
        .routes
        .try_admit("owner", "other-session", false)
        .unwrap_or_else(|_| panic!("capacity blocker should be admitted"));
    fixture
        .auth
        .with_database(|db| {
            chat_queue::store(
                db,
                "session",
                &[json!({"id":"waiting", "content":"waiting"})],
                &[],
            )?;
            Ok(())
        })
        .await
        .unwrap();
    fixture.routes.drain_queued("owner", "session").await;
    std::thread::spawn(move || drop(blocker)).join().unwrap();
    wait_for_running_turn(&fixture, "waiting").await;
    fixture.routes.close();
    fixture.finish().await;
}

#[tokio::test]
async fn queued_turn_resumes_after_device_change_finishes() {
    let fixture = Fixture::new(true, 1, ChatLimits::default()).await;
    let device_change = fixture.routes.reserve_idle_session("session").unwrap();
    fixture
        .auth
        .with_database(|db| {
            chat_queue::store(
                db,
                "session",
                &[json!({"id":"waiting", "content":"waiting"})],
                &[],
            )?;
            Ok(())
        })
        .await
        .unwrap();

    fixture.routes.drain_queued("owner", "session").await;
    assert_eq!(fixture.factory.calls.load(Ordering::SeqCst), 0);
    drop(device_change);
    wait_for_running_turn(&fixture, "waiting").await;
    fixture.routes.close();
    fixture.finish().await;
}
#[test]
fn queued_persona_preserves_explicit_selection_and_does_not_consume_another_agent() {
    let entry = json!({"content":"same message","personaAgentId":"worker"});
    let input = queued_request("session", &entry).expect("a queued agent selection is valid");
    assert_eq!(input.selection.persona.id(), Some("worker"));
    assert!(chat_queue::same_send(
        &entry,
        " same message ",
        &Default::default(),
        Some("worker")
    ));
    for choice in [None, Some("other")] {
        assert!(!chat_queue::same_send(
            &entry,
            "same message",
            &Default::default(),
            choice
        ));
    }
    let clear =
        queued_request("session", &json!({"content":"plain","personaAgentId":null})).unwrap();
    assert_eq!(clear.selection.persona, persona::Choice::Clear);
    for invalid in [json!(" "), json!(1), json!([]), json!({})] {
        assert!(
            queued_request(
                "session",
                &json!({"content":"bad","personaAgentId":invalid})
            )
            .is_none()
        );
    }
}

#[test]
fn queued_upload_identity_includes_the_original_bytes_and_supports_empty_prompts() {
    let a = json!({"name":"x.txt","mimeType":"text/plain","data":"YQ=="});
    let b = json!({"name":"x.txt","mimeType":"text/plain","data":"Yg=="});
    let entry = json!({"content":"","attachments":[a]});
    let parsed = queued_request("session", &entry).expect("a file may be the whole message");
    assert!(chat_queue::same_send(&entry, "", &parsed.uploads, None));
    assert!(!chat_queue::same_send(
        &json!({"content":"","attachments":[b]}),
        "",
        &parsed.uploads,
        None
    ));
    assert!(!chat_queue::same_send(
        &entry,
        "",
        &Default::default(),
        None
    ));
    assert_eq!(
        serde_json::from_str::<Value>(parsed.display_segments.as_deref().unwrap()).unwrap()[0]["data"],
        "YQ=="
    );
    let empty =
        parse_chat_request(json!({"sessionId":"session","content":"hello","attachments":[]}))
            .unwrap();
    assert!(empty.uploads.is_empty());
    assert!(
        parse_chat_request(
            json!({"sessionId":"session","content":"hi","attachments":[{"name":"bad","data":"!!"}]})
        )
        .is_err()
    );
}

#[tokio::test]
async fn malformed_queued_upload_remains_intact_and_blocks_later_messages() {
    let fixture = Fixture::new(false, 1, ChatLimits::default()).await;
    let queue = vec![
        json!({"id": "upload", "content": "describe", "attachments": [{"name": "image.png"}]}),
        json!({"id": "later", "content": "later"}),
    ];
    let stored = queue.clone();
    fixture
        .auth
        .with_database(move |db| Ok(chat_queue::store(db, "session", &stored, &[])?))
        .await
        .unwrap();

    fixture.routes.drain_queued("owner", "session").await;

    let (remaining, consumed) = fixture
        .auth
        .with_database(|db| Ok(chat_queue::read(db, "session")?))
        .await
        .unwrap();
    assert_eq!(remaining, queue);
    assert!(consumed.is_empty());
    assert_eq!(fixture.factory.calls.load(Ordering::SeqCst), 0);
    fixture.finish().await;
}
#[tokio::test]
async fn a_send_never_joins_a_queued_entry_that_already_ran() {
    let fixture = Fixture::new(true, 1, ChatLimits::default()).await;
    let mut first = fixture
        .post("/api/chat")
        .json(&json!({"sessionId":"session","content":"hi"}))
        .send()
        .await
        .unwrap();
    first.chunk().await.unwrap().unwrap();
    // A stale client snapshot can bring back an entry whose id already ran. That entry must not
    // absorb a new send with the same text, or the send would never run.
    fixture
        .auth
        .with_database(|db| {
            crate::routes::chat_queue::store(
                db,
                "session",
                &[json!({"id":"q-ran","content":"again"})],
                &["q-ran".to_owned()],
            )?;
            Ok(())
        })
        .await
        .unwrap();
    let queued = fixture
        .post("/api/chat")
        .json(&json!({"sessionId":"session","content":"again"}))
        .send()
        .await
        .unwrap();
    assert_eq!(queued.status(), 202);
    let body = queued.text().await.unwrap();
    let event = frames(&body)
        .into_iter()
        .find(|event| event["type"] == "queued")
        .unwrap();
    assert_ne!(event["message"]["id"], "q-ran");
    let cancelled: Value = fixture
        .post("/api/sessions/session/cancel")
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(cancelled["cancelled"], true);
    wait_for_running_turn(&fixture, "again").await;
    let rerun: Value = fixture
        .post("/api/sessions/session/cancel")
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(rerun["cancelled"], true);
    fixture.finish().await;
}
#[tokio::test]
async fn queued_message_ids_are_validated_before_preparation() {
    let fixture = Fixture::new(false, 1, ChatLimits::default()).await;
    for id in [json!(5), json!("x".repeat(129)), json!("bad\nid")] {
        let response = fixture
            .post("/api/chat")
            .json(&json!({"sessionId":"session","content":"hi","queuedMessageId":id}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 400);
        assert_eq!(
            response.json::<Value>().await.unwrap()["error"],
            "INVALID_CHAT_REQUEST"
        );
    }
    assert_eq!(fixture.factory.calls.load(Ordering::SeqCst), 0);
    assert!(fixture.events().await.is_empty());
    fixture.finish().await;
}
/// The drain replays a queue entry only with options this binary honors. A known style replays with
/// that style, `normal` is no style, and an unknown style leaves the entry queued.
#[test]
fn a_queued_entry_replays_a_known_style_and_keeps_an_unknown_one_queued() {
    let entry = |style: &str| json!({"content": "later", "responseStyle": style});
    let replay = queued_request("session", &entry("caveman")).expect("a known style replays");
    assert_eq!(replay.selection.response_style.as_deref(), Some("caveman"));
    let plain = queued_request("session", &entry("normal")).expect("normal replays");
    assert_eq!(plain.selection.response_style, None);
    assert!(queued_request("session", &entry("concise")).is_none());
    let ask = queued_request("session", &json!({"content":"later", "mode":"ask"})).unwrap();
    assert!(ask.selection.ask_mode);
}

#[tokio::test]
async fn a_queued_send_keeps_its_id_and_choices_and_the_drain_replays_them() {
    let fixture = Fixture::new(true, 1, ChatLimits::default()).await;
    let mut first = fixture
        .post("/api/chat")
        .json(&json!({"sessionId":"session","content":"hi"}))
        .send()
        .await
        .unwrap();
    first.chunk().await.unwrap().unwrap();
    let queued = fixture
        .post("/api/chat")
        .json(&json!({
            "sessionId":"session",
            "content":"again",
            "queuedMessageId":"q-web-1",
            "model":"configured-model",
            "reasoningEffort":"medium",
            "responseStyle":"caveman",
            "displaySegments":[{"type":"text","text":"again"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(queued.status(), 202);
    let event = frames(&queued.text().await.unwrap())
        .into_iter()
        .find(|event| event["type"] == "queued")
        .unwrap();
    assert_eq!(event["message"]["id"], "q-web-1");
    // Node records the resolved identity when queued. An explicit null pins
    // this message to no persona even if a different one is selected later.
    assert_eq!(event["message"].get("personaAgentId"), Some(&Value::Null));
    assert_eq!(event["message"]["model"], "configured-model");
    assert_eq!(event["message"]["reasoningEffort"], "medium");
    assert_eq!(event["message"]["responseStyle"], "caveman");
    assert_eq!(
        event["message"]["displaySegments"],
        json!([{"type":"text","text":"again"}])
    );
    // Ending the paused turn drains the queue. The drained turn runs with the choices the entry kept.
    let cancelled: Value = fixture
        .post("/api/sessions/session/cancel")
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(cancelled["cancelled"], true);
    wait_for_running_turn(&fixture, "again").await;
    let selections = fixture.factory.selections.lock().unwrap().clone();
    assert_eq!(selections.len(), 2);
    assert_eq!(
        selections[1],
        TurnSelection {
            provider: None,
            model: Some("configured-model".into()),
            reasoning_effort: Some("medium".into()),
            response_style: Some("caveman".into()),
            ask_mode: false,
            swarm_mode: false,
            plan_mode: false,
            operator_acp: false,
            terminal_node: None,
            routed_backend: None,
            routed_label: None,
            persona: persona::Choice::Clear,
            handoff: None,
            assigned_check: None,
            thread_execution: false,
            temporary_context: None,
            runtime_mode: Some(crate::providers::contracts::RuntimeMode::Supervised),
        }
    );
    // A retry of the delivered send is answered as consumed. No second turn starts.
    let retry = fixture
        .post("/api/chat")
        .json(&json!({"sessionId":"session","content":"again","queuedMessageId":"q-web-1"}))
        .send()
        .await
        .unwrap();
    assert_eq!(retry.status(), 202);
    assert_eq!(
        retry.json::<Value>().await.unwrap(),
        json!({"ok":true,"skipped":"queue-already-consumed","queuedMessageId":"q-web-1"})
    );
    assert_eq!(fixture.factory.calls.load(Ordering::SeqCst), 2);
    let rerun: Value = fixture
        .post("/api/sessions/session/cancel")
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(rerun["cancelled"], true);
    fixture.finish().await;
}
#[tokio::test]
async fn a_direct_send_claims_its_queue_entry_and_a_stale_snapshot_cannot_resend() {
    let fixture = Fixture::new(false, 1, ChatLimits::default()).await;
    fixture
        .auth
        .with_database(|db| {
            Ok(chat_queue::store(
                db,
                "session",
                &[json!({"id":"q-held","content":"later","held":true})],
                &[],
            )?)
        })
        .await
        .unwrap();
    let sent = fixture
        .post("/api/chat")
        .json(&json!({"sessionId":"session","content":"later","queuedMessageId":"q-held"}))
        .send()
        .await
        .unwrap();
    assert_eq!(sent.status(), 200);
    assert!(
        frames(&sent.text().await.unwrap())
            .iter()
            .any(|event| event["type"] == "done")
    );
    let (queue, consumed) = fixture
        .auth
        .with_database(|db| Ok(chat_queue::read(db, "session")?))
        .await
        .unwrap();
    assert!(queue.is_empty());
    assert_eq!(consumed, ["q-held".to_owned()]);
    // A stale client snapshot brings the entry back. Its id is consumed, so the drain drops it.
    fixture
        .auth
        .with_database(move |db| {
            Ok(chat_queue::store(
                db,
                "session",
                &[json!({"id":"q-held","content":"later","held":true})],
                &consumed,
            )?)
        })
        .await
        .unwrap();
    fixture.routes.drain_queued("owner", "session").await;
    assert_eq!(fixture.factory.calls.load(Ordering::SeqCst), 1);
    fixture.finish().await;
}
#[tokio::test]
async fn claiming_a_send_consumes_its_id_and_same_text_entries_once() {
    let fixture = Fixture::new(false, 1, ChatLimits::default()).await;
    fixture
        .auth
        .with_database(|db| {
            Ok(chat_queue::store(
                db,
                "session",
                &[
                    json!({"id":"q-a","content":"same"}),
                    json!({"id":"q-b","content":"other"}),
                ],
                &[],
            )?)
        })
        .await
        .unwrap();
    let first = fixture
        .routes
        .claim_send(
            "owner",
            "session",
            Some("q-x"),
            "same",
            &Default::default(),
            None,
        )
        .await
        .unwrap();
    assert!(
        matches!(first, Claim::Claimed(Some(queue)) if queue == vec![json!({"id":"q-b","content":"other"})])
    );
    let again = fixture
        .routes
        .claim_send(
            "owner",
            "session",
            Some("q-x"),
            "anything",
            &Default::default(),
            None,
        )
        .await
        .unwrap();
    assert!(matches!(again, Claim::Consumed));
    let (queue, consumed) = fixture
        .auth
        .with_database(|db| Ok(chat_queue::read(db, "session")?))
        .await
        .unwrap();
    assert_eq!(queue, vec![json!({"id":"q-b","content":"other"})]);
    assert_eq!(consumed, ["q-a".to_owned(), "q-x".to_owned()]);
    fixture.finish().await;
}
#[tokio::test]
async fn a_queued_entry_whose_choice_is_refused_stays_queued() {
    let fixture = Fixture::new(false, 1, ChatLimits::default()).await;
    let entry = json!({"id":"q-bad","content":"needs another provider","provider":"unknown-agent"});
    let stored = vec![entry.clone()];
    fixture
        .auth
        .with_database(move |db| Ok(chat_queue::store(db, "session", &stored, &[])?))
        .await
        .unwrap();
    fixture.routes.drain_queued("owner", "session").await;
    // The factory refused the choice, so no turn started and the entry is where it was.
    assert_eq!(fixture.factory.calls.load(Ordering::SeqCst), 1);
    let (queue, consumed) = fixture
        .auth
        .with_database(|db| Ok(chat_queue::read(db, "session")?))
        .await
        .unwrap();
    assert_eq!(queue, vec![entry]);
    assert!(consumed.is_empty());
    assert!(fixture.events().await.is_empty());
    fixture.finish().await;
}
#[tokio::test]
async fn stop_and_send_withdraws_only_pending_native_and_acp_guidance() {
    for acp in [false, true] {
        let fixture = Fixture::new(true, 1, ChatLimits::default()).await;
        let routes = &fixture.routes;
        let lease = routes.admit("owner", "session", false).unwrap();
        let (native_tx, mut native_rx) = mpsc::channel(2);
        let (acp_tx, mut acp_rx) = mpsc::channel(2);
        {
            let mut turns = routes.active.turns.lock().unwrap();
            let turn = turns.get_mut("session").unwrap();
            turn.stream_turn_id = Some("stream".into());
            turn.steering = Some(if acp {
                SteeringSender::Acp(acp_tx)
            } else {
                SteeringSender::Native(native_tx)
            });
        }
        for id in ["other", if acp { "selected" } else { "alias" }] {
            let sent = steer_owned(
                routes,
                "owner",
                "session".into(),
                json!({"message":"same text", "queuedMessageId":id}),
            );
            assert_eq!(sent.status(), 200);
        }
        fixture.auth.with_database(|db| Ok(chat_queue::store(db, "session", &[
            json!({"id":"selected","content":"same text","held":true,"pendingSteer":true,"steerQueuedMessageId":" alias "})
        ], &[])?)).await.unwrap();
        let binding = routes
            .select_queued_now("owner", "session", "selected")
            .await
            .unwrap();
        let (other, selected) = if acp {
            (
                acp_rx.try_recv().unwrap().ticket,
                acp_rx.try_recv().unwrap().ticket,
            )
        } else {
            (
                native_rx.try_recv().unwrap().ticket,
                native_rx.try_recv().unwrap().ticket,
            )
        };
        assert!(!other.withdrawn());
        assert!(selected.withdrawn());
        let (queue, _) = fixture
            .auth
            .with_database(|db| Ok(chat_queue::read(db, "session")?))
            .await
            .unwrap();
        assert_eq!(
            queue,
            vec![json!({"id":"selected","content":"same text","held":false})]
        );
        // Simulate turnover between queue promotion and the cancellation callback.
        routes
            .active
            .turns
            .lock()
            .unwrap()
            .get_mut("session")
            .unwrap()
            .control_id = "successor".into();
        assert!(
            !routes
                .stop_owned_chat("owner", "session", Some("selected"), Some(Some(binding)))
                .await
                .unwrap()
        );
        assert!(!lease.cancellation.is_cancelled());
        drop(lease);
        fixture.finish().await;
    }
}

#[test]
fn undelivered_steering_excludes_tickets_already_handled_or_withdrawn() {
    use crate::providers::steering_dispatcher::{PendingSteers, SteeringTicket};

    let mut pending = PendingSteers::default();
    for id in ["first", "attempted", "withdrawn", "last"] {
        let ticket = Arc::<SteeringTicket>::default();
        pending.track(id, &ticket);
        if id == "attempted" {
            assert!(ticket.begin_delivery());
        } else if id == "withdrawn" {
            ticket.withdraw_on_commit(|| Ok::<_, ()>(())).unwrap();
            assert!(!ticket.begin_delivery());
        }
    }

    assert!(pending.find("first").is_none());
    assert_eq!(pending.take_undelivered(), ["first", "last"]);
    assert!(pending.take_undelivered().is_empty());
}

#[tokio::test]
async fn undelivered_steering_replays_for_the_owner_without_starting_another_turn() {
    let fixture = Fixture::new(true, 1, ChatLimits::default()).await;
    let mut stream = fixture
        .post("/api/chat")
        .json(&json!({"sessionId":"session","content":"start the paused turn"}))
        .send()
        .await
        .unwrap();
    assert_eq!(stream.status(), 200);
    stream.chunk().await.unwrap().unwrap();

    let stale = fixture
        .post("/api/sessions/session/steer")
        .json(&json!({"message":"stale", "queuedMessageId":"stale", "expectedTurnId":"old-turn"}))
        .send()
        .await
        .unwrap();
    assert_eq!(stale.status(), 409);

    let mut admission = None;
    for _ in 0..2 {
        let accepted = fixture
            .post("/api/sessions/session/steer")
            .json(&json!({"message":"keep this pending", "queuedMessageId":"missed"}))
            .send()
            .await
            .unwrap();
        assert_eq!(accepted.status(), 200);
        let receipt: Value = accepted.json().await.unwrap();
        assert_eq!(receipt["deferred"], true);
        if let Some(first) = admission.as_ref() {
            assert_eq!(first, &receipt);
        }
        admission = Some(receipt);
    }

    let pending = json!({
        "id":"steer-missed",
        "steerQueuedMessageId":"missed",
        "content":"keep this pending",
        "pendingSteer":true
    });
    let store_pending = pending.clone();
    fixture
        .auth
        .with_database(move |db| {
            chat_queue::store(db, "session", &[store_pending], &[])?;
            db.execute(
                "INSERT INTO users(id,username,password_hash,created_at,updated_at)
             VALUES('other','other','unused','now','now')",
                [],
            )?;
            Ok(())
        })
        .await
        .unwrap();

    let cancel = fixture
        .post("/api/sessions/session/cancel")
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(cancel.status(), 200);
    assert_eq!(cancel.json::<Value>().await.unwrap()["cancelled"], true);

    let expected = json!({"type":"steering.undelivered","queuedMessageId":"missed"});
    let live = frames(&stream.text().await.unwrap());
    assert_eq!(live[live.len() - 2], expected);
    assert_eq!(live.last().unwrap()["type"], "done");

    let replay = fixture
        .get("/api/sessions/session/events")
        .header("Last-Event-ID", "0")
        .send()
        .await
        .unwrap();
    assert_eq!(replay.status(), 200);
    let replay = frame_payloads(&read_until_type(replay, &["done"]).await);
    assert_eq!(
        replay[replay.len() - 2],
        json!({"type":"steering.undelivered","queuedMessageId":"missed","replay":true})
    );
    assert_eq!(replay.last().unwrap()["type"], "done");
    assert!(!replay.iter().any(|frame| frame["type"] == "steering"));

    let stranger = sign_auth_token(
        &AuthUser {
            id: "other".into(),
            username: "other".into(),
        },
        "fixture-key",
    )
    .unwrap();
    let denied = fixture
        .client
        .get(format!("{}/api/sessions/session/events", fixture.url))
        .bearer_auth(stranger)
        .send()
        .await
        .unwrap();
    assert_eq!(denied.status(), 404);

    fixture.routes.drain_queued("owner", "session").await;
    let (queue, consumed) = fixture
        .auth
        .with_database(|db| Ok(chat_queue::read(db, "session")?))
        .await
        .unwrap();
    assert_eq!(queue, [pending]);
    assert!(consumed.is_empty());
    assert_eq!(fixture.factory.calls.load(Ordering::SeqCst), 1);
    fixture.finish().await;
}

#[tokio::test]
async fn oversized_steering_receipt_degrades_instead_of_refusing_the_steer() {
    let fixture = Fixture::with_customizer(true, 1, ChatLimits::default(), None, |routes| {
        routes.upload_slots = Some(Arc::new(tokio::sync::Semaphore::new(2)));
    })
    .await;
    let routes = &fixture.routes;
    let lease = routes.admit("owner", "session", false).unwrap();
    let (acp_tx, mut acp_rx) = mpsc::channel(2);
    {
        let mut turns = routes.active.turns.lock().unwrap();
        let turn = turns.get_mut("session").unwrap();
        turn.stream_turn_id = Some("stream".into());
        turn.steering = Some(SteeringSender::Acp(acp_tx));
    }
    let data = "a".repeat(600_000);
    let rejected = fixture
        .post("/api/sessions/session/steer")
        .json(&json!({"message": "a".repeat(65_536)}))
        .send()
        .await
        .unwrap();
    assert_eq!(rejected.status(), 413);
    let sent = fixture
        .post("/api/sessions/session/steer")
        .json(&json!({
            "message": "see screenshot",
            "queuedMessageId": "big-steer",
            "attachments": [{"name": "shot.png", "mimeType": "image/png", "data": data}],
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(sent.status(), 200);
    let accepted: Value = sent.json().await.unwrap();
    assert_eq!(accepted["queuedMessageId"], "big-steer");
    let delivered = acp_rx.try_recv().unwrap();
    // Provider delivery keeps the full image bytes.
    assert_eq!(delivered.images.len(), 1);
    assert_eq!(delivered.images[0]["data"].as_str().unwrap().len(), 600_000);
    // The transcript receipt drops the payload that would overflow its frame.
    let receipt = delivered.receipt;
    assert!(receipt.to_string().len() <= 512 * 1024 - 8);
    assert_eq!(receipt["message"], "see screenshot");
    assert_eq!(receipt["attachments"][0]["name"], "shot.png");
    assert_eq!(receipt["attachments"][0]["data"], json!(""));
    assert_eq!(receipt["attachments"][0]["mimeType"], json!("image/png"));
    drop(lease);
    fixture.finish().await;
}

#[test]
fn stop_and_send_failed_queue_write_preserves_pending_steer() {
    let mut pending = crate::providers::steering_dispatcher::PendingSteers::default();
    let ticket = Arc::new(crate::providers::steering_dispatcher::SteeringTicket::default());
    pending.track("selected", &ticket);
    assert!(
        ticket
            .withdraw_on_commit(|| Err::<(), _>("write failed"))
            .is_err()
    );
    assert!(!ticket.withdrawn());
    drop(ticket);
    assert!(pending.find("selected").is_none());
}

#[tokio::test]
async fn queue_authority_denies_a_stale_controller_without_pruning_or_publishing() {
    for change in [
        "UPDATE sessions SET user_id='other' WHERE id='session'",
        "UPDATE sessions SET status='archived' WHERE id='session'",
        "DELETE FROM sessions WHERE id='session'",
    ] {
        let updates = Arc::new(AtomicUsize::new(0));
        let captured = updates.clone();
        let fixture =
            Fixture::with_customizer(true, 1, ChatLimits::default(), None, move |routes| {
                routes.session_events = Some(Arc::new(move |_, _, kind, _| {
                    if kind == "ui.state-sync" {
                        captured.fetch_add(1, Ordering::SeqCst);
                    }
                }));
            })
            .await;
        let routes = &fixture.routes;
        let lease = routes.admit("owner", "session", false).unwrap();
        let ticket = Arc::new(crate::providers::steering_dispatcher::SteeringTicket::default());
        routes
            .active
            .turns
            .lock()
            .unwrap()
            .get_mut("session")
            .unwrap()
            .pending_steers
            .track("held", &ticket);
        let before = fixture
            .auth
            .with_database(move |db| {
                chat_queue::store(
                    db,
                    "session",
                    &[
                        json!({"id":"consumed","content":"already sent"}),
                        json!({"id":"first","content":"waiting"}),
                        json!({"id":"held","content":"selected","held":true,"pendingSteer":true}),
                    ],
                    &["consumed".into()],
                )?;
                db.execute(change, [])?;
                Ok(chat_queue::read(db, "session")?)
            })
            .await
            .unwrap();
        assert_eq!(
            routes
                .select_queued_now("owner", "session", "held")
                .await
                .unwrap_err()
                .status(),
            404
        );
        assert!(!ticket.withdrawn());
        assert!(!lease.cancellation.is_cancelled());
        assert_eq!(
            routes
                .queue_id_consumed("owner", "session", "consumed")
                .await
                .unwrap(),
            None
        );
        for id in [Some("first"), None] {
            assert!(matches!(
                routes
                    .claim_send("owner", "session", id, "waiting", &Default::default(), None)
                    .await,
                Ok(Claim::MissingSession)
            ));
        }
        let input = parse_chat_request(
            json!({"sessionId":"session","content":"waiting","queuedMessageId":"first"}),
        )
        .unwrap();
        assert_eq!(routes.queue_send("owner", &input).await.status(), 404);
        drop(lease);
        assert!(!routes.head_startable("owner", "session").await);
        routes.drain_queued("owner", "session").await;
        routes
            .restore_queued(
                "owner",
                "session",
                json!({"id":"consumed","content":"stale restore"}),
            )
            .await;
        let after = fixture
            .auth
            .with_database(|db| Ok(chat_queue::read(db, "session")?))
            .await
            .unwrap();
        assert_eq!(after, before, "{change}");
        assert_eq!(updates.load(Ordering::SeqCst), 0);
        assert_eq!(fixture.factory.calls.load(Ordering::SeqCst), 0);
        fixture.finish().await;
    }
}

#[tokio::test]
async fn queue_authority_failed_promotion_preserves_the_pending_ticket_and_queue() {
    let updates = Arc::new(AtomicUsize::new(0));
    let captured = updates.clone();
    let fixture = Fixture::with_customizer(true, 1, ChatLimits::default(), None, move |routes| {
        routes.session_events = Some(Arc::new(move |_, _, kind, _| {
            if kind == "ui.state-sync" {
                captured.fetch_add(1, Ordering::SeqCst);
            }
        }));
    })
    .await;
    let routes = &fixture.routes;
    let lease = routes.admit("owner", "session", false).unwrap();
    let ticket = Arc::new(crate::providers::steering_dispatcher::SteeringTicket::default());
    routes
        .active
        .turns
        .lock()
        .unwrap()
        .get_mut("session")
        .unwrap()
        .pending_steers
        .track("held", &ticket);
    let before = fixture
        .auth
        .with_database(|db| {
            chat_queue::store(
                db,
                "session",
                &[
                    json!({"id":"a","content":"first"}),
                    json!({"id":"held","content":"second","pendingSteer":true}),
                ],
                &["past".into()],
            )?;
            db.execute_batch(
                // Let both writes succeed and force SQLite to fail only at COMMIT.
                "PRAGMA foreign_keys=ON;
                 CREATE TABLE queue_parent(id INTEGER PRIMARY KEY);
                 CREATE TABLE queue_child(parent INTEGER REFERENCES queue_parent(id)
                     DEFERRABLE INITIALLY DEFERRED);
                 CREATE TRIGGER reject_queue AFTER UPDATE ON session_state
                 WHEN NEW.key='queued_messages' BEGIN INSERT INTO queue_child VALUES(1); END;",
            )?;
            Ok(chat_queue::read(db, "session")?)
        })
        .await
        .unwrap();
    assert_eq!(
        routes
            .select_queued_now("owner", "session", "held")
            .await
            .unwrap_err()
            .status(),
        500
    );
    assert!(!ticket.withdrawn());
    assert!(!lease.cancellation.is_cancelled());
    let after = fixture
        .auth
        .with_database(|db| Ok(chat_queue::read(db, "session")?))
        .await
        .unwrap();
    assert_eq!(after, before);
    assert_eq!(updates.load(Ordering::SeqCst), 0);
    assert_eq!(fixture.factory.calls.load(Ordering::SeqCst), 0);
    drop(lease);
    fixture.finish().await;
}

#[tokio::test]
async fn queue_authority_stop_and_send_keeps_attachment_and_held_sibling_order() {
    let fixture = Fixture::new(true, 1, ChatLimits::default()).await;
    let mut first = fixture
        .post("/api/chat")
        .json(&json!({"sessionId":"session","content":"active"}))
        .send()
        .await
        .unwrap();
    first.chunk().await.unwrap().unwrap();
    let siblings = vec![
        json!({"id":"a","content":"one","held":true}),
        json!({"id":"b","content":"two","held":true}),
    ];
    let mut queue = siblings.clone();
    queue.insert(
        1,
        json!({"id":"chosen","content":"selected","held":true,
        "attachments":[{"name":"note.txt","mimeType":"text/plain","data":"bm90ZQ=="}]}),
    );
    fixture
        .auth
        .with_database(move |db| Ok(chat_queue::store(db, "session", &queue, &[])?))
        .await
        .unwrap();
    let sent = fixture
        .post("/api/sessions/session/cancel")
        .json(&json!({"queuedMessageId":"chosen"}))
        .send()
        .await
        .unwrap();
    assert_eq!(sent.status(), 200);
    wait_for_running_turn(&fixture, "selected [attached: note.txt]").await;
    let (left, used) = fixture
        .auth
        .with_database(|db| Ok(chat_queue::read(db, "session")?))
        .await
        .unwrap();
    assert_eq!(left, siblings);
    assert_eq!(used, ["chosen"]);
    let messages: Value = fixture
        .get("/api/sessions/session/messages?limit=10")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let selected = messages["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["content"] == "selected [attached: note.txt]")
        .unwrap();
    assert!(
        selected["segments"]
            .as_array()
            .unwrap()
            .iter()
            .any(|segment| segment["name"] == "note.txt" && segment["data"] == "bm90ZQ==")
    );
    let retry = fixture
        .post("/api/chat")
        .json(&json!({"sessionId":"session","content":"selected","queuedMessageId":"chosen"}))
        .send()
        .await
        .unwrap();
    assert_eq!(retry.status(), 202);
    assert_eq!(
        retry.json::<Value>().await.unwrap()["skipped"],
        "queue-already-consumed"
    );
    assert_eq!(fixture.factory.calls.load(Ordering::SeqCst), 2);
    fixture
        .post("/api/sessions/session/cancel")
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    fixture.finish().await;
}

#[tokio::test]
async fn stop_and_send_moves_the_selected_entry_to_the_front_and_runs_it_next() {
    let fixture = Fixture::new(true, 1, ChatLimits::default()).await;
    // Nothing is running yet, so there is no turn to stop for a send.
    let idle = fixture
        .post("/api/sessions/session/cancel")
        .json(&json!({"queuedMessageId":"q-b"}))
        .send()
        .await
        .unwrap();
    assert_eq!(idle.status(), 409);
    let mut first = fixture
        .post("/api/chat")
        .json(&json!({"sessionId":"session","content":"hi"}))
        .send()
        .await
        .unwrap();
    first.chunk().await.unwrap().unwrap();
    fixture
        .auth
        .with_database(|db| {
            Ok(chat_queue::store(
                db,
                "session",
                &[
                    json!({"id":"q-a","content":"first in line"}),
                    json!({"id":"q-b","content":"selected","held":true}),
                ],
                &[],
            )?)
        })
        .await
        .unwrap();
    let missing = fixture
        .post("/api/sessions/session/cancel")
        .json(&json!({"queuedMessageId":"q-gone"}))
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), 404);
    let malformed = fixture
        .post("/api/sessions/session/cancel")
        .json(&json!({"queuedMessageId":5}))
        .send()
        .await
        .unwrap();
    assert_eq!(malformed.status(), 400);
    let sent: Value = fixture
        .post("/api/sessions/session/cancel")
        .json(&json!({"queuedMessageId":"q-b"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(sent, json!({"ok":true,"cancelled":true}));
    wait_for_running_turn(&fixture, "selected").await;
    assert!(
        !fixture.events().await.iter().any(
            |event| matches!(event, TurnEvent::User { content } if content == "first in line")
        )
    );
    let (queue, _) = fixture
        .auth
        .with_database(|db| Ok(chat_queue::read(db, "session")?))
        .await
        .unwrap();
    assert_eq!(queue, vec![json!({"id":"q-a","content":"first in line"})]);
    let stopped: Value = fixture
        .post("/api/sessions/session/cancel")
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(stopped["cancelled"], true);
    fixture.finish().await;
}
#[tokio::test]
async fn chat_restart_reconciles_owned_terminal_settlements_before_dispatch() {
    use crate::{
        runtime::chat_projection::record_terminal_receipt,
        services::background_command_monitor::ExecutionSnapshot,
    };

    for case in [
        "settled",
        "no_result",
        "expired",
        "foreign",
        "other_call",
        "stopped",
    ] {
        let fixture = Fixture::new(false, 1, ChatLimits::default()).await;
        let checkpoint =
            SqliteTurnStore::new(fixture.auth.clone(), "owner".into(), "session".into())
                .unwrap()
                .with_turn()
                .with_recovery("{}".into(), 0, ProcessCancellation::default());
        checkpoint
            .append(TurnEvent::User {
                content: "Finish the build".into(),
            })
            .await
            .unwrap();
        checkpoint.append(serde_json::from_value(json!({
            "type":"assistant", "content":"", "thinking":"",
            "tool_calls":[{"id":"command", "type":"function", "function":{"name":"terminal_run","arguments":"{}"}}]
        })).unwrap()).await.unwrap();
        checkpoint
            .append_stream_event(json!({
                "type":"tool_start", "tool":"terminal.run", "call_id":"command", "args":{}
            }))
            .await
            .unwrap();
        if case != "no_result" {
            checkpoint.append(TurnEvent::Tool {
                tool_call_id: "command".into(),
                name: "terminal.run".into(),
                result: ToolResult {
                    ok: true,
                    message: "Command is running".into(),
                    data: Some(json!({"terminalId":"terminal-1", "executionId":"action-1", "isBackground":true,"watched":true})),
                },
            }).await.unwrap();
        }
        if case != "no_result" {
            let receipt = ExecutionSnapshot {
                terminal_id: "terminal-1".into(),
                execution_id: if case == "other_call" {
                    "action-2"
                } else {
                    "action-1"
                }
                .into(),
                status: "completed".into(),
                exit_code: Some(0.0),
                duration_ms: 100.0,
                output: "fixture output excluded from recovery".into(),
            };
            let (owner, session) = if case == "foreign" {
                ("other", "foreign")
            } else {
                ("owner", "session")
            };
            record_terminal_receipt(
                &fixture.auth,
                fixture.routes.events.clone(),
                owner.into(),
                session.into(),
                &receipt,
                "Test terminal receipt".into(),
            )
            .await
            .unwrap();
            if case == "expired" {
                fixture
                    .auth
                    .with_database(|db| {
                        assert_eq!(
                            db.execute(
                                "DELETE FROM rust_chat_terminal_outputs WHERE session_id='session'",
                                []
                            )?,
                            1
                        );
                        Ok(())
                    })
                    .await
                    .unwrap();
            }
        }
        crate::runtime::execution_sessions::prepare(&fixture.auth, Arc::new(()))
            .await
            .unwrap();
        if case == "stopped" {
            fixture
                .post("/api/sessions/session/cancel")
                .json(&json!({}))
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap();
        }
        fixture
            .routes
            .recover_interrupted_chats(&ProcessCancellation::default())
            .await;
        if case == "settled" {
            let bodies = tokio::time::timeout(Duration::from_secs(2), async {
                loop {
                    let bodies = fixture.bodies();
                    if !bodies.is_empty() {
                        break bodies;
                    }
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            })
            .await
            .unwrap();
            let body = bodies[0].to_string();
            assert!(
                body.contains("Terminal terminal-1, execution action-1: completed (exit code 0)."),
                "{body}"
            );
            assert!(!body.contains("fixture output excluded from recovery"));
            assert!(!body.contains("Test terminal receipt"));
        } else {
            assert_eq!(fixture.factory.calls.load(Ordering::SeqCst), 0, "{case}");
            if case != "stopped" {
                let blocked = || {
                    fixture.auth.with_database(|db| {
                    Ok(db.query_row(
                        "SELECT attempts,json_extract(metadata,'$.chat.lastError'),json_extract(metadata,'$.chat.lastErrorAt')
                         FROM rust_chat_recovery JOIN sessions ON sessions.id=rust_chat_recovery.session_id WHERE sessions.id='session'",
                        [], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?)),
                    )?)
                })
                };
                let first = blocked().await.unwrap();
                assert_eq!(first.0, 0);
                assert!(
                    first
                        .1
                        .contains("terminal command's outcome could not be verified")
                );
                fixture
                    .routes
                    .recover_interrupted_chats(&ProcessCancellation::default())
                    .await;
                assert_eq!(blocked().await.unwrap(), first);
                assert_eq!(fixture.factory.calls.load(Ordering::SeqCst), 0, "{case}");
            }
        }
        fixture.finish().await;
    }
}

#[tokio::test]
async fn chat_stop_withdraws_queued_and_claimed_restart_recovery() {
    for claimed in [false, true] {
        let fixture = Fixture::new(false, 1, ChatLimits::default()).await;
        fixture
            .auth
            .with_database(|db| {
                db.execute(
                    "INSERT INTO users(id,username,password_hash,created_at,updated_at)
                     VALUES('intruder','intruder','unused','now','now')",
                    [],
                )?;
                Ok(())
            })
            .await
            .unwrap();
        let intruder = sign_auth_token(
            &AuthUser {
                id: "intruder".into(),
                username: "intruder".into(),
            },
            "fixture-key",
        )
        .unwrap();

        let checkpoint =
            SqliteTurnStore::new(fixture.auth.clone(), "owner".into(), "session".into())
                .unwrap()
                .with_turn()
                .with_recovery("{}".into(), 0, ProcessCancellation::default());
        checkpoint
            .append(TurnEvent::User {
                content: "Remember the original request".into(),
            })
            .await
            .unwrap();
        crate::runtime::execution_sessions::prepare(&fixture.auth, Arc::new(()))
            .await
            .unwrap();

        let path = "/api/sessions/session/cancel";
        let denied = fixture
            .client
            .post(format!("{}{path}", fixture.url))
            .bearer_auth(intruder)
            .json(&json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(denied.status(), 404);

        let lease = claimed.then(|| fixture.routes.admit("owner", "session", false).unwrap());
        let candidate = fixture
            .auth
            .with_database(move |db| {
                let mut candidates = chat_store::list_restart_candidates(db, None)?;
                assert_eq!(candidates.len(), 1);
                let mut candidate = candidates.pop().unwrap();
                assert_eq!(candidate.owner.id, "owner");
                if claimed {
                    assert!(chat_store::claim_restart(db, &candidate)?.is_some());
                    candidate.attempts += 1;
                }
                Ok(candidate)
            })
            .await
            .unwrap();

        let accepted: Value = fixture
            .post(path)
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(accepted, json!({"ok":true,"cancelled":claimed}));
        if let Some(lease) = lease {
            assert!(lease.cancellation.is_cancelled());
            let started =
                SqliteTurnStore::new(fixture.auth.clone(), "owner".into(), "session".into())
                    .unwrap()
                    .with_turn()
                    .with_recovery("{}".into(), 1, lease.cancellation.clone())
                    .append(TurnEvent::User {
                        content: "Stale retry".into(),
                    })
                    .await;
            assert!(started.is_err());
        }
        fixture
            .auth
            .with_database(move |db| {
                assert!(chat_store::claim_restart(db, &candidate)?.is_none());
                assert!(chat_store::list_restart_candidates(db, None)?.is_empty());
                Ok(())
            })
            .await
            .unwrap();
        fixture
            .routes
            .recover_interrupted_chats(&ProcessCancellation::default())
            .await;
        assert_eq!(fixture.factory.calls.load(Ordering::SeqCst), 0);
        let history = fixture.events().await;
        assert!(matches!(
            history.as_slice(),
            [TurnEvent::User { content }] if content == "Remember the original request"
        ));
        fixture.finish().await;
    }
}

#[test]
fn a_path_cancel_reads_only_the_queued_message_id_as_node_does() {
    assert_eq!(send_now_target(&json!(null)).ok().flatten(), None);
    assert_eq!(send_now_target(&json!({})).ok().flatten(), None);
    assert_eq!(
        send_now_target(&json!({"reason": "stop"})).ok().flatten(),
        None
    );
    assert_eq!(
        send_now_target(&json!({"queuedMessageId": "q-1", "extra": true}))
            .ok()
            .flatten(),
        Some("q-1".to_owned())
    );
    for refused in [
        json!({"queuedMessageId": ""}),
        json!({"queuedMessageId": "   "}),
        json!({"queuedMessageId": null}),
        json!({"queuedMessageId": 7}),
    ] {
        assert!(send_now_target(&refused).is_err(), "{refused}");
    }
}
#[tokio::test]
async fn terminal_write_failure_is_visible_without_a_durable_id() {
    let fixture = Fixture::new(true, 1, ChatLimits::default()).await;
    let mut post = fixture
        .post("/api/chat")
        .json(&json!({"sessionId":"session","content":"hi"}))
        .send()
        .await
        .unwrap();
    post.chunk().await.unwrap().unwrap();
    fixture.auth.with_database(|db| {
        db.execute_batch("CREATE TRIGGER fail_terminal BEFORE INSERT ON session_events WHEN NEW.type = 'rust.chat.stream' AND (json_extract(NEW.payload, '$.type') = 'done' OR json_extract(NEW.payload, '$.type') = 'error') BEGIN SELECT RAISE(FAIL, 'injected failure'); END;")?;
        Ok(())
    }).await.unwrap();
    let cancelled = fixture
        .post("/api/sessions/session/cancel")
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(cancelled.status(), 200);
    let body = post.text().await.unwrap();
    assert!(body.contains("Chat stream could not be persisted"));
    let mut subscription = fixture
        .get("/api/sessions/session/events")
        .send()
        .await
        .unwrap();
    let frame = tokio::time::timeout(Duration::from_secs(3), subscription.chunk())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let frame = String::from_utf8(frame.to_vec()).unwrap();
    assert!(
        frame.contains("Chat stream could not be persisted"),
        "{frame}"
    );
    assert!(!frame.contains("id:"), "{frame}");
    drop(subscription);
    let terminal_count: i64 = fixture.auth.with_database(|db| Ok(db.query_row("SELECT count(*) FROM session_events WHERE type='rust.chat.stream' AND json_extract(payload, '$.type') IN ('done','error')", [], |row| row.get(0))?)).await.unwrap();
    assert_eq!(terminal_count, 0);
    fixture.finish().await;
}

#[tokio::test]
async fn disconnected_http_consumer_keeps_turn_until_explicit_cancel() {
    let fixture = Fixture::new(true, 1, ChatLimits::default()).await;
    let mut response = fixture
        .post("/api/chat")
        .json(&json!({"sessionId":"session","content":"hi"}))
        .send()
        .await
        .unwrap();
    response.chunk().await.unwrap().unwrap();
    let mut done = fixture
        .routes
        .active
        .turns
        .lock()
        .unwrap()
        .get("session")
        .unwrap()
        .done
        .subscribe();
    drop(response);
    assert!(!*done.borrow());
    assert!(
        fixture
            .routes
            .active
            .turns
            .lock()
            .unwrap()
            .contains_key("session")
    );
    let cancelled = fixture
        .post("/api/sessions/session/cancel")
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(cancelled.status(), 200);
    assert_eq!(cancelled.json::<Value>().await.unwrap()["cancelled"], true);
    tokio::time::timeout(Duration::from_secs(3), async {
        while !*done.borrow_and_update() {
            done.changed().await.unwrap();
        }
    })
    .await
    .unwrap();
    assert!(fixture.routes.active.turns.lock().unwrap().is_empty());
    assert!(
        matches!(&fixture.events().await[1],TurnEvent::Assistant{content,..}if content=="response fragment ")
    );
    fixture.finish().await;
}
#[tokio::test]
async fn http_stream_total_bytes_are_bounded_and_terminal_event_fits_reserve() {
    let limits = ChatLimits {
        stream_bytes: 4096,
        event_bytes: 512,
        ..ChatLimits::default()
    };
    let fixture = Fixture::new(false, 500, limits).await;
    let response = fixture
        .post("/api/chat")
        .json(&json!({"sessionId":"session","content":"hi"}))
        .send()
        .await
        .unwrap();
    let text = response.text().await.unwrap();
    assert!(text.len() <= 4096);
    let events = frames(&text);
    let terminal = events.last().unwrap();
    assert!(terminal["type"] == "error" || terminal["cancelled"] == true);
    assert!(fixture.events().await.len() >= 2);
    fixture.finish().await;
}
#[tokio::test(start_paused = true)]
async fn full_consumer_channel_detaches_without_cancelling_turn() {
    let fixture = Fixture::new(false, 1, ChatLimits::default()).await;
    let (sender, _receiver) = mpsc::channel(1);
    let cancellation = ProcessCancellation::default();
    let delivery_failed = Arc::new(AtomicBool::new(false));
    let store =
        SqliteTurnStore::new(fixture.auth.clone(), "owner".into(), "session".into()).unwrap();
    let sink = event_sink(
        sender,
        cancellation.clone(),
        ChatLimits::default(),
        store,
        Arc::new(tokio::sync::Mutex::new(())),
        StreamFlags {
            delivery_failed: delivery_failed.clone(),
            ..StreamFlags::default()
        },
        None,
    );
    sink(json!({"type":"token","content":"one"})).await.unwrap();
    sink(json!({"type":"token","content":"two"})).await.unwrap();
    assert!(delivery_failed.load(Ordering::Acquire));
    assert!(!cancellation.is_cancelled());
    fixture.finish().await;
}
#[test]
fn acp_capacity_failures_report_gateway_delivery() {
    for detail in [
        "ACP owner event capacity exceeded: timed out waiting for the chat receiver",
        "ACP transport event byte capacity exceeded",
    ] {
        let error = SessionTurnError::Turn(TurnError::Provider(detail.into()));
        assert_eq!(
            public_error(&error),
            "The gateway could not keep up with provider events."
        );
    }
    use crate::providers::acp_provider::{
        ACP_DELIVERY_FULL, ACP_DELIVERY_IO, ACP_DELIVERY_STALLED, is_local_delivery_error,
    };
    for (reason, detail) in [
        (ACP_DELIVERY_FULL, "buffer filled"),
        (ACP_DELIVERY_STALLED, "60 seconds"),
        (ACP_DELIVERY_IO, "on disk"),
    ] {
        assert!(is_local_delivery_error(reason));
        let error = SessionTurnError::Turn(TurnError::Provider(reason.into()));
        assert!(public_error(&error).contains(detail));
    }
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn acp_stalled_database_drains_once_before_completion() {
    use crate::runtime::{chat_acp::backpressure_tests::burst_model, chat_turn::TurnProvider};

    let db = db::open_database(std::path::Path::new(":memory:")).unwrap();
    db::migrate_database(&db).unwrap();
    db.execute_batch(
        "INSERT INTO users (id, username, password_hash, created_at, updated_at)
            VALUES ('owner', 'owner', 'unused', 'now', 'now');
         INSERT INTO sessions (id, user_id, created_at, last_active_at, status)
            VALUES ('gateway', 'owner', 'now', 'now', 'active');",
    )
    .unwrap();
    let auth = AuthState::new(db, "fixture-key".into()).unwrap();
    let store = SqliteTurnStore::new(auth.clone(), "owner".into(), "gateway".into())
        .unwrap()
        .with_immediate_stream_writes();
    let (sender, _unread) = mpsc::channel(1);
    let (terminal, _end) = ChatStreamEnd::channel();
    let flags = StreamFlags {
        acp_live: Some(AcpLiveStream {
            terminal,
            bytes: Arc::new(Semaphore::new(ACP_LIVE_QUEUE_BYTES)),
        }),
        ..StreamFlags::default()
    };
    let cancel = ProcessCancellation::default();
    let serial = Arc::new(tokio::sync::Mutex::new(()));
    let sink = event_sink(
        sender.clone(),
        cancel.clone(),
        ChatLimits::default(),
        store.clone(),
        serial.clone(),
        flags.clone(),
        None,
    );
    let scoped = ScopedBatchSink {
        sink_ptr: Arc::as_ptr(&sink) as *const () as usize,
        batch: event_batch_sink(
            sender,
            cancel.clone(),
            ChatLimits::default(),
            store,
            serial,
            flags.clone(),
            None,
        ),
    };
    // Stop the real database worker inside its first transaction, not the
    // provider. The release guard is dropped even if the test times out.
    let (started, entered) = oneshot::channel();
    let (release, gate) = std::sync::mpsc::channel();
    auth.worker()
        .run_mut(move |db| {
            let mut first = Some(started);
            db.progress_handler(
                1,
                Some(move || {
                    if let Some(first) = first.take() {
                        let _ = first.send(());
                        let _ = gate.recv_timeout(Duration::from_secs(12));
                    }
                    false
                }),
            )?;
            Ok(())
        })
        .await
        .unwrap();
    let mut model = burst_model(600);
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../.jait/artifacts/disposable")
        .join(format!("acp-sqlite-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let audit = dir.join("attempts");
    model.config.args.push(audit.to_string_lossy().into_owned());
    model.config.args[1] = model.config.args[1].replace(
        "IFS= read -r prompt",
        r#"IFS= read -r prompt; echo prompt >> "$2""#,
    );
    let tool = r#"
if [ "$i" = 300 ]; then
echo tool >> "$2"
printf '%s\n' '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"agent","update":{"sessionUpdate":"tool_call","toolCallId":"c1","title":"Read","kind":"read","status":"in_progress"}}}'
printf '%s\n' '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"agent","update":{"sessionUpdate":"tool_call_update","toolCallId":"c1","status":"completed"}}}'
fi
"#;
    model.config.args[1] =
        model.config.args[1].replace("i=$((i + 1))", &format!("i=$((i + 1))\n{tool}"));
    let run = tokio::spawn(async move {
        ACTIVE_BATCH_SINK
            .scope(
                scoped,
                model.stream(
                    json!({"messages":[{"role":"user","content":"read status"}]}),
                    &cancel,
                    sink,
                ),
            )
            .await
    });
    tokio::time::timeout(Duration::from_secs(5), entered)
        .await
        .unwrap()
        .unwrap();
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert!(!run.is_finished());
    release.send(()).unwrap();
    let result = tokio::time::timeout(Duration::from_secs(10), run)
        .await
        .unwrap()
        .unwrap();
    let rows = auth
        .worker()
        .run_mut(|db| {
            db.progress_handler(0, None::<fn() -> bool>)?;
            let mut query = db.prepare(
                "SELECT payload FROM session_events WHERE session_id='gateway'
             AND type='rust.chat.stream' ORDER BY log_id",
            )?;
            let rows = query
                .query_map([], |row| row.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
        .await
        .unwrap();
    let frames: Vec<Value> = rows
        .iter()
        .map(|row| serde_json::from_str(row).unwrap())
        .collect();
    assert_eq!(frames.len(), 602, "lost or duplicated provider events");
    assert_eq!(std::fs::read_to_string(audit).unwrap(), "prompt\ntool\n");
    std::fs::remove_dir_all(dir).unwrap();
    // These are persisted provider frames, before the client projection.
    assert_eq!(frames[300]["type"], "tool.start");
    assert_eq!(frames[301]["type"], "tool.result");
    assert_eq!(frames[300]["callId"], "c1");
    assert_eq!(frames[301]["callId"], "c1");
    assert_eq!(frames.iter().filter(|f| f["type"] == "token").count(), 600);
    for (i, event) in frames.iter().filter(|f| f["type"] == "token").enumerate() {
        assert_eq!(event["content"], i.to_string());
    }
    assert!(
        flags.delivery_failed.load(Ordering::Acquire),
        "unread client should replay"
    );
    assert_eq!(
        result.unwrap().content_text,
        (0..600).map(|i| i.to_string()).collect::<String>()
    );
}

#[tokio::test]
async fn lagging_acp_live_stream_replays_while_batch_persistence_continues() {
    assert_acp_live_replay(1, ACP_LIVE_QUEUE_BYTES).await;
    assert_acp_live_replay(8, 100).await;
}

async fn assert_acp_live_replay(frame_limit: usize, byte_limit: usize) {
    use futures_util::StreamExt;

    let fixture = Fixture::new(false, 1, ChatLimits::default()).await;
    let (sender, receiver) = mpsc::channel(frame_limit);
    let (terminal, terminal_receiver) = ChatStreamEnd::channel();
    let cancellation = ProcessCancellation::default();
    let store =
        SqliteTurnStore::new(fixture.auth.clone(), "owner".into(), "session".into()).unwrap();
    let batch = event_batch_sink(
        sender,
        cancellation.clone(),
        ChatLimits::default(),
        store,
        Arc::new(tokio::sync::Mutex::new(())),
        StreamFlags {
            acp_live: Some(AcpLiveStream {
                terminal: terminal.clone(),
                bytes: Arc::new(Semaphore::new(byte_limit)),
            }),
            ..StreamFlags::default()
        },
        None,
    );
    let tokens = |content: &[&str]| {
        content
            .iter()
            .map(|text| json!({"type":"token","content":text}))
            .collect()
    };
    batch(tokens(&["one"])).await.unwrap();
    // Leaving the live response unread fills the queue. The second batch
    // must return promptly and close that response without cancelling the turn.
    tokio::time::timeout(Duration::from_secs(2), batch(tokens(&["two", "three"])))
        .await
        .expect("persistence should not wait for a lagging ACP client")
        .unwrap();
    let mut stream = ChatStream {
        receiver,
        terminal: Some(terminal_receiver),
        ready_terminal: None,
    };
    let first = stream.next().await.unwrap().unwrap();
    assert_eq!(frames(&first)[0]["content"], "one");
    let marker = stream.next().await.unwrap().unwrap();
    assert_eq!(frames(&marker)[0]["type"], "replay_required");
    assert!(stream.next().await.is_none());
    assert!(!cancellation.is_cancelled());

    batch(tokens(&["four", "five"])).await.unwrap();
    let saved = fixture
        .auth
        .with_database(|db| {
            let mut query = db.prepare(
                "SELECT payload FROM session_events WHERE session_id='session'                  AND type='rust.chat.stream' ORDER BY log_id",
            )?;
            Ok(query
                .query_map([], |row| row.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?)
        })
        .await
        .unwrap();
    let saved: Vec<Value> = saved
        .iter()
        .map(|row| serde_json::from_str(row).unwrap())
        .collect();
    assert_eq!(
        saved
            .iter()
            .map(|row| row["content"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["one", "two", "three", "four", "five"]
    );
    fixture.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn abandoned_sink_keeps_serial_guard_until_started_write_finishes() {
    let fixture = Fixture::new(false, 1, ChatLimits::default()).await;
    let (started_tx, started_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    fixture
        .auth
        .worker()
        .run_mut(move |db| {
            let mut started = Some(started_tx);
            db.progress_handler(
                1,
                Some(move || {
                    if let Some(started) = started.take() {
                        let _ = started.send(());
                        let _ = release_rx.recv();
                    }
                    false
                }),
            )?;
            Ok(())
        })
        .await
        .unwrap();
    let serial = Arc::new(tokio::sync::Mutex::new(()));
    let (sender, _receiver) = mpsc::channel(1);
    let store =
        SqliteTurnStore::new(fixture.auth.clone(), "owner".into(), "session".into()).unwrap();
    let sink = event_sink(
        sender,
        ProcessCancellation::default(),
        ChatLimits::default(),
        store,
        serial.clone(),
        StreamFlags::default(),
        None,
    );
    let task = tokio::spawn(async move { sink(json!({"type":"token","content":"partial"})).await });
    started_rx.await.unwrap();
    task.abort();
    let _ = task.await;
    assert!(
        serial.try_lock().is_err(),
        "finalization must wait for the started write"
    );
    release_tx.send(()).unwrap();
    let guard = tokio::time::timeout(Duration::from_secs(3), serial.lock())
        .await
        .unwrap();
    drop(guard);
    fixture.auth.worker().run_mut(|db| {
        db.progress_handler(0, None::<fn() -> bool>)?;
        let count: i64 = db.query_row(
            "SELECT count(*) FROM session_events WHERE session_id='session' AND type='rust.chat.stream' AND payload LIKE '%partial%'",
            [], |row| row.get(0))?;
        assert_eq!(count, 1);
        Ok(())
    }).await.unwrap();
    fixture.finish().await;
}

#[tokio::test]
async fn shutdown_closes_new_turn_admission() {
    let fixture = Fixture::new(false, 1, ChatLimits::default()).await;
    fixture.routes.shutdown().await.unwrap();
    assert_eq!(
        fixture
            .post("/api/chat")
            .json(&json!({"sessionId":"session","content":"hi"}))
            .send()
            .await
            .unwrap()
            .status(),
        503
    );
    assert_eq!(fixture.factory.calls.load(Ordering::SeqCst), 0);
    fixture.finish().await;
}

#[tokio::test]
async fn completed_turn_delivers_terminal_even_if_adapter_retains_sink_clone() {
    let fixture = Fixture::new(false, 1, ChatLimits::default()).await;
    fixture
        .factory
        .provider
        .retain
        .store(true, Ordering::SeqCst);
    let response = fixture
        .post("/api/chat")
        .json(&json!({"sessionId":"session","content":"hi"}))
        .send()
        .await
        .unwrap();
    let text = tokio::time::timeout(Duration::from_secs(2), response.text())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(frames(&text).last().unwrap()["type"], "done");
    assert!(fixture.factory.provider.retained.lock().unwrap().is_some());
    fixture.finish().await;
}

// ---------------------------------------------------------------------------
// GET /api/sessions/{id}/stream — browser subscription over the durable log
// ---------------------------------------------------------------------------
/// Read SSE bytes until `min_frames` `data:` frames arrive, the stream ends, or
/// five seconds pass, whichever happens first.
async fn read_frames(mut response: reqwest::Response, min_frames: usize) -> String {
    let mut text = String::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while text.matches("data: ").count() < min_frames {
        let left = deadline.saturating_duration_since(tokio::time::Instant::now());
        match tokio::time::timeout(left, response.chunk()).await {
            Ok(Ok(Some(chunk))) => text.push_str(&String::from_utf8_lossy(&chunk)),
            _ => break,
        }
    }
    text
}

/// Read until a frame of one of `kinds` has arrived. The turn log records the
/// user request before the provider runs, so counting frames races that entry;
/// tests that assert on provider output wait for the type instead.
async fn read_until_type(mut response: reqwest::Response, kinds: &[&str]) -> String {
    let mut text = String::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let found = frame_payloads(&text)
            .iter()
            .any(|payload| kinds.iter().any(|kind| payload["type"] == *kind));
        if found {
            return text;
        }
        let left = deadline.saturating_duration_since(tokio::time::Instant::now());
        match tokio::time::timeout(left, response.chunk()).await {
            Ok(Ok(Some(chunk))) => text.push_str(&String::from_utf8_lossy(&chunk)),
            _ => return text,
        }
    }
}

/// Frame ids in arrival order: the browser resumes from the last one it saw.
fn frame_ids(body: &str) -> Vec<i64> {
    body.split("\n\n")
        .filter_map(|frame| {
            frame
                .lines()
                .find_map(|line| line.strip_prefix("id: "))
                .and_then(|id| id.trim().parse::<i64>().ok())
        })
        .collect()
}

fn frame_payloads(body: &str) -> Vec<Value> {
    body.split("\n\n")
        .filter_map(|frame| {
            frame
                .lines()
                .find_map(|line| line.strip_prefix("data: "))
                .filter(|data| data.starts_with('{'))
                .and_then(|data| serde_json::from_str::<Value>(data).ok())
        })
        .collect()
}

#[tokio::test]
async fn stream_replays_durable_events_with_ascending_ids() {
    let fixture = Fixture::new(false, 2, ChatLimits::default()).await;
    let turn = fixture
        .post("/api/chat")
        .json(&json!({"session_id":"session","message":"hi"}))
        .send()
        .await
        .unwrap();
    assert_eq!(turn.status(), 200);
    turn.bytes().await.unwrap();
    let durable: Vec<i64> = fixture.auth.with_database(|db| {
        let mut stmt = db.prepare("SELECT log_id FROM session_events WHERE session_id='session' AND type='rust.chat.stream' ORDER BY log_id")?;
        let rows = stmt.query_map([], |row| row.get(0))?.collect::<Result<Vec<i64>, _>>()?;
        Ok(rows)
    }).await.unwrap();
    assert!(!durable.is_empty(), "a completed turn persists UI frames");

    let stream = fixture
        .get("/api/sessions/session/events")
        .header("Last-Event-ID", "0")
        .send()
        .await
        .unwrap();
    assert_eq!(stream.status(), 200);
    assert_eq!(
        stream.headers().get(header::CONTENT_TYPE).unwrap(),
        "text/event-stream"
    );
    let body = read_frames(stream, durable.len()).await;
    assert_eq!(
        frame_ids(&body),
        durable,
        "replay must reproduce the durable sequence from the start"
    );
    let payloads = frame_payloads(&body);
    assert_eq!(payloads.len(), frame_ids(&body).len());
    assert!(payloads.iter().all(|payload| payload.get("type").is_some()));
    assert!(payloads.iter().all(|payload| payload["replay"] == true));
    fixture.finish().await;
}

#[tokio::test]
async fn provisional_identity_survives_http_snapshot_and_reconnect() {
    let fixture = Fixture::new(true, 0, ChatLimits::default()).await;
    fixture
        .factory
        .provider
        .retain
        .store(true, Ordering::SeqCst);
    let turn = fixture
        .post("/api/chat")
        .json(&json!({"session_id":"session","message":"hi"}))
        .send()
        .await
        .unwrap();
    assert_eq!(turn.status(), 200);
    let sink = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if let Some(sink) = fixture.factory.provider.retained.lock().unwrap().clone() {
                break sink;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let mut decoder = SseDecoder::default();
    let first = format!(
        "data: {}\n\n",
        json!({"choices":[{"delta":{"tool_calls":[{"index":4,"function":{"name":"file_"}}]}}]})
    );
    for event in decoder.feed(first.as_bytes()).unwrap() {
        sink(event).await.unwrap();
    }
    let projection: Value = fixture
        .get("/api/sessions/session/messages?limit=5")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let calls = projection["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|m| m["toolCalls"].as_array().filter(|calls| !calls.is_empty()))
        .unwrap();
    assert_eq!(calls[0]["callId"], "pending-0");
    assert_eq!(calls[0]["streamIndex"], 4);
    assert_eq!(calls[0]["provisional"], true);
    let before: i64 = fixture.auth.with_database(|db| Ok(db.query_row(
        "SELECT MAX(log_id) FROM session_events WHERE session_id='session' AND type='rust.chat.stream'", [], |row| row.get(0)
    )?)).await.unwrap();
    let second = format!(
        "data: {}\n\n",
        json!({"choices":[{"delta":{"tool_calls":[{"index":4,"id":"real-4","function":{"name":"read"}}]}}]})
    );
    for event in decoder.feed(second.as_bytes()).unwrap() {
        sink(event).await.unwrap();
    }
    let stream = fixture
        .get("/api/sessions/session/events")
        .header("Last-Event-ID", before.to_string())
        .send()
        .await
        .unwrap();
    let body = read_frames(stream, 1).await;
    let payloads = frame_payloads(&body);
    assert_eq!(payloads[0]["call_id"], "real-4");
    assert_eq!(payloads[0]["provisional"], false);
    let projection: Value = fixture
        .get("/api/sessions/session/messages?limit=5")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let calls = projection["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|m| m["toolCalls"].as_array().filter(|calls| !calls.is_empty()))
        .unwrap();
    assert_eq!(calls[0]["callId"], "real-4");
    assert_eq!(calls[0]["provisional"], false);
    assert_eq!(calls[0]["tool"], "file_read");
    // Exercise the explicit identity contract independently of the provider's
    // current compatibility guard for pending-prefixed real IDs.
    sink(json!({"type":"tool_call_delta","call_id":"pending-1","index":7,"provisional":true,"name_delta":"other_"})).await.unwrap();
    sink(json!({"type":"tool_call_delta","call_id":"pending-3","index":7,"provisional":false,"name_delta":"tool"})).await.unwrap();
    let projection: Value = fixture
        .get("/api/sessions/session/messages?limit=5")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let calls = projection["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|m| m["toolCalls"].as_array().filter(|calls| calls.len() == 2))
        .unwrap();
    assert_eq!(calls[1]["callId"], "pending-3");
    assert_eq!(calls[1]["provisional"], false);
    assert_eq!(calls[1]["tool"], "other_tool");
    drop(turn);
    fixture.finish().await;
}

#[tokio::test]
async fn ui_events_route_resumes_after_last_event_id() {
    let fixture = Fixture::new(false, 2, ChatLimits::default()).await;
    let turn = fixture
        .post("/api/chat")
        .json(&json!({"session_id":"session","message":"hi"}))
        .send()
        .await
        .unwrap();
    assert_eq!(turn.status(), 200);
    turn.bytes().await.unwrap();
    let durable = fixture.events().await;
    assert!(durable.len() >= 2);

    let stream = fixture
        .get("/api/sessions/session/events")
        .header("Last-Event-ID", "1")
        .send()
        .await
        .unwrap();
    let body = read_frames(stream, durable.len() - 1).await;
    assert_eq!(
        frame_ids(&body),
        (2..=durable.len() as i64).collect::<Vec<_>>(),
        "already-delivered ids must not be replayed"
    );
    fixture.finish().await;
}

#[tokio::test]
async fn stream_gates_authentication_and_session_ownership() {
    let fixture = Fixture::new(false, 1, ChatLimits::default()).await;
    let unauthenticated = fixture
        .client
        .get(format!("{}/api/sessions/session/stream", fixture.url))
        .send()
        .await
        .unwrap();
    assert_eq!(unauthenticated.status(), 401);
    for session in ["foreign", "archived", "missing"] {
        assert_eq!(
            fixture
                .get(&format!("/api/sessions/{session}/stream"))
                .send()
                .await
                .unwrap()
                .status(),
            404,
            "{session} must not expose a stream"
        );
    }
    assert_eq!(
        fixture
            .client
            .get(format!("{}/api/sessions/session/events", fixture.url))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert_eq!(
        fixture
            .get("/api/sessions/foreign/events")
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    fixture.finish().await;
}

#[tokio::test]
async fn stream_delivers_live_events_published_after_subscribe() {
    // The paused provider holds the turn open, so anything observed here was
    // pushed by the bus rather than read back from SQLite.
    let fixture = Fixture::new(true, 1, ChatLimits::default()).await;
    let stream = fixture
        .get("/api/sessions/session/events")
        .send()
        .await
        .unwrap();
    assert_eq!(stream.status(), 200);
    // Keep the POST response alive while observing the independent subscription.
    let turn = fixture
        .post("/api/chat")
        .json(&json!({"session_id":"session","message":"hi"}))
        .send()
        .await
        .unwrap();
    assert_eq!(turn.status(), 200);
    // The turn log records the user request before the provider runs, so this
    // waits for the provider's own frame instead of counting frames.
    let body = read_until_type(stream, &["thinking"]).await;
    let payloads = frame_payloads(&body);
    // The log records the user turn itself as a `request` entry (and closes
    // with `done`); chat_projection treats both as non-projection rows. The
    // subscription point of this test is the provider stream, so skip them.
    let streamed: Vec<_> = payloads
        .iter()
        .filter(|payload| !matches!(payload["type"].as_str(), Some("request" | "done")))
        .collect();
    assert_eq!(
        streamed.first().map(|payload| &payload["type"]),
        Some(&json!("thinking")),
        "a subscriber attached before the turn must receive live provider frames"
    );
    assert!(
        !frame_ids(&body).is_empty(),
        "live frames carry their log id"
    );
    drop(turn);
    fixture.finish().await;
}

#[tokio::test]
async fn joining_mid_stream_snapshot_carries_partial_turn() {
    // The paused provider holds the turn open after emitting its fragments,
    // so a client that opens the chat now must see those fragments in the
    // snapshot (with `streaming: true`) and then resume live frames from
    // the snapshot's `seq` without replaying the fragments it already has.
    let fixture = Fixture::new(true, 2, ChatLimits::default()).await;
    fixture
        .factory
        .provider
        .retain
        .store(true, Ordering::SeqCst);
    let turn = fixture
        .post("/api/chat")
        .json(&json!({"session_id":"session","message":"hi"}))
        .send()
        .await
        .unwrap();
    assert_eq!(turn.status(), 200);
    let sink = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if let Some(sink) = fixture.factory.provider.retained.lock().unwrap().clone() {
                break sink;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    sink(json!({"type":"activity","sessionId":"","kind":"stderr","summary":"provider warning"}))
        .await
        .unwrap();

    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let mut snapshot: Value = fixture
        .get("/api/sessions/session/messages?limit=50")
        .header("accept", "application/vnd.jait.chat-history-summary+json")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    loop {
        let last = snapshot["messages"].as_array().and_then(|m| m.last());
        if snapshot["streaming"] == true
            && last.is_some_and(|m| m["role"] == "assistant")
            && last.unwrap()["content"] == "response fragment response fragment "
        {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "mid-stream snapshot never carried the partial turn: {snapshot}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
        snapshot = fixture
            .get("/api/sessions/session/messages?limit=50")
            .header("accept", "application/vnd.jait.chat-history-summary+json")
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
    }
    let seq = snapshot["seq"]
        .as_i64()
        .expect("snapshot carries its log cursor");
    assert!(
        seq > 0,
        "snapshot cursor must be a real log position: {snapshot}"
    );

    let events = fixture
        .get("/api/sessions/session/events")
        .header("Last-Event-ID", seq.to_string())
        .send()
        .await
        .unwrap();
    assert_eq!(events.status(), 200);
    sink(json!({"type":"token","content":"continued after reconnect"}))
        .await
        .unwrap();
    let cancelled: Value = fixture
        .post("/api/sessions/session/cancel")
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(cancelled["cancelled"], true);
    let body = read_until_type(events, &["done"]).await;
    let payloads = frame_payloads(&body);
    let fragments: Vec<_> = payloads
        .iter()
        .filter(|frame| matches!(frame["type"].as_str(), Some("token" | "thinking")))
        .map(|frame| frame["content"].as_str().unwrap())
        .collect();
    assert_eq!(fragments, ["continued after reconnect"]);
    let ids = frame_ids(&body);
    assert!(
        ids.iter().all(|id| *id > seq),
        "resumed frames must come after the snapshot cursor {seq}: {ids:?}"
    );
    drop(turn);
    fixture.finish().await;
}

#[tokio::test]
async fn shared_stream_delivers_filtered_live_frames_and_revokes() {
    let fixture = Fixture::new(false, 1, ChatLimits::default()).await;
    let mut response = fixture
        .get("/api/sessions/session/shared-stream")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let mut text = String::new();
    tokio::time::timeout(Duration::from_secs(5), async {
        while !text.contains("\n\n") {
            text.push_str(&String::from_utf8_lossy(
                &response.chunk().await.unwrap().unwrap(),
            ));
        }
    })
    .await
    .unwrap();
    assert_eq!(frame_payloads(&text)[0]["type"], "snapshot");

    // Frame zero is already covered by the snapshot cursor. Hidden frames must
    // advance the cursor without exposing their contents or disturbing order.
    for (id, payload) in [
        (0, json!({"type":"token","content":"old-secret"})),
        (
            1,
            json!({"type":"request","content":"hello","authorUserId":"owner","secret":"private"}),
        ),
        (2, json!({"type":"thinking","content":"thinking-secret"})),
        (
            3,
            json!({"type":"request","content":"notice-secret","systemNotice":"malformed"}),
        ),
        (
            4,
            json!({"type":"token","content":"answer","secret":"private"}),
        ),
        (5, json!({"type":"done","secret":"private"})),
    ] {
        fixture
            .routes
            .events
            .publish_serialized("session", id, payload.to_string())
            .unwrap();
    }
    tokio::time::timeout(Duration::from_secs(5), async {
        while frame_payloads(&text).len() < 4 {
            text.push_str(&String::from_utf8_lossy(
                &response.chunk().await.unwrap().unwrap(),
            ));
        }
    })
    .await
    .unwrap();
    assert_eq!(
        frame_payloads(&text),
        vec![
            json!({"type":"snapshot","messages":[],"streaming":false}),
            json!({"type":"request","content":"hello","authorUserId":"owner"}),
            json!({"type":"token","content":"answer"}),
            json!({"type":"done"}),
        ]
    );
    fixture
        .auth
        .with_database(|db| {
            db.execute(
                "UPDATE sessions SET status='archived' WHERE id='session'",
                [],
            )?;
            Ok(())
        })
        .await
        .unwrap();
    fixture
        .routes
        .events
        .publish_serialized(
            "session",
            6,
            json!({"type":"token","content":"after-revocation"}).to_string(),
        )
        .unwrap();
    assert!(
        tokio::time::timeout(Duration::from_secs(5), response.chunk())
            .await
            .unwrap()
            .unwrap()
            .is_none()
    );
    drop(response);
    fixture.finish().await;
}

#[tokio::test]
async fn shared_stream_receives_real_turn_events() {
    let fixture = Fixture::new(true, 1, ChatLimits::default()).await;
    let stream = fixture
        .get("/api/sessions/session/shared-stream")
        .send()
        .await
        .unwrap();
    assert_eq!(stream.status(), 200);
    let turn = fixture
        .post("/api/chat")
        .json(&json!({"session_id":"session","message":"hi"}))
        .send()
        .await
        .unwrap();
    assert_eq!(turn.status(), 200);
    let body = read_until_type(stream, &["token"]).await;
    let values = frame_payloads(&body);
    assert!(
        values
            .iter()
            .any(|value| value["type"] == "request" && value["content"] == "hi")
    );
    assert!(
        values
            .iter()
            .any(|value| value["type"] == "token" && value["content"] == "response fragment ")
    );
    assert!(!body.contains("thinking") && !body.contains("reason"));
    drop(turn);
    fixture.finish().await;
}

#[tokio::test]
async fn snapshot_retries_when_session_lease_completes_during_projection() {
    let fixture = Fixture::new(false, 0, ChatLimits::default()).await;
    let lease = fixture.routes.admit("owner", "session", false).unwrap();
    let started = Arc::new(tokio::sync::Barrier::new(2));
    let resume = Arc::new(tokio::sync::Barrier::new(2));
    let attempts = Arc::new(AtomicUsize::new(0));
    let active = fixture.routes.active.clone();
    let task = {
        let (started, resume, attempts) = (started.clone(), resume.clone(), attempts.clone());
        tokio::spawn(async move {
            consistent_snapshot(&active, "owner", "session", || {
                let (started, resume, attempts) =
                    (started.clone(), resume.clone(), attempts.clone());
                async move {
                    let attempt = attempts.fetch_add(1, Ordering::SeqCst);
                    if attempt == 0 {
                        started.wait().await;
                        resume.wait().await;
                    }
                    Ok::<_, ()>(json!({"seq": attempt}))
                }
            })
            .await
            .unwrap()
            .unwrap()
        })
    };
    started.wait().await;
    drop(lease);
    resume.wait().await;
    let value = task.await.unwrap();
    assert_eq!(attempts.load(Ordering::SeqCst), 2);
    assert_eq!(value["seq"], 1);
    assert_eq!(value["streaming"], false);
    assert!(fixture.routes.active.snapshots.lock().unwrap().is_empty());
    fixture.finish().await;
}

#[tokio::test]
async fn independent_session_activity_does_not_retry_snapshot() {
    let fixture = Fixture::new(false, 0, ChatLimits::default()).await;
    let started = Arc::new(tokio::sync::Barrier::new(2));
    let resume = Arc::new(tokio::sync::Barrier::new(2));
    let attempts = Arc::new(AtomicUsize::new(0));
    let active = fixture.routes.active.clone();
    let task = {
        let (started, resume, attempts) = (started.clone(), resume.clone(), attempts.clone());
        tokio::spawn(async move {
            consistent_snapshot(&active, "owner", "session", || {
                let (started, resume, attempts) =
                    (started.clone(), resume.clone(), attempts.clone());
                async move {
                    if attempts.fetch_add(1, Ordering::SeqCst) == 0 {
                        started.wait().await;
                        resume.wait().await;
                    }
                    Ok::<_, ()>(json!({"seq": 7}))
                }
            })
            .await
            .unwrap()
            .unwrap()
        })
    };
    started.wait().await;
    for _ in 0..4 {
        drop(
            fixture
                .routes
                .admit("owner", "other-session", false)
                .unwrap(),
        );
    }
    resume.wait().await;
    let value = task.await.unwrap();
    assert_eq!(attempts.load(Ordering::SeqCst), 1);
    assert_eq!(value["seq"], 7);
    assert_eq!(value["streaming"], false);
    assert!(fixture.routes.active.snapshots.lock().unwrap().is_empty());
    fixture.finish().await;
}

#[tokio::test]
async fn snapshot_detects_a_complete_lease_between_projection_boundaries() {
    let fixture = Fixture::new(false, 0, ChatLimits::default()).await;
    let started = Arc::new(tokio::sync::Barrier::new(2));
    let resume = Arc::new(tokio::sync::Barrier::new(2));
    let attempts = Arc::new(AtomicUsize::new(0));
    let active = fixture.routes.active.clone();
    let task = {
        let (started, resume, attempts) = (started.clone(), resume.clone(), attempts.clone());
        tokio::spawn(async move {
            consistent_snapshot(&active, "owner", "session", || {
                let (started, resume, attempts) =
                    (started.clone(), resume.clone(), attempts.clone());
                async move {
                    let attempt = attempts.fetch_add(1, Ordering::SeqCst);
                    if attempt == 0 {
                        started.wait().await;
                        resume.wait().await;
                    }
                    Ok::<_, ()>(json!({"seq": attempt}))
                }
            })
            .await
            .unwrap()
            .unwrap()
        })
    };
    started.wait().await;
    drop(fixture.routes.admit("owner", "session", false).unwrap());
    resume.wait().await;
    let value = task.await.unwrap();
    assert_eq!(attempts.load(Ordering::SeqCst), 2);
    assert_eq!(value["seq"], 1);
    assert_eq!(value["streaming"], false);
    fixture.finish().await;
}

#[tokio::test]
async fn repeated_same_session_changes_exhaust_snapshot_retries() {
    let fixture = Fixture::new(false, 0, ChatLimits::default()).await;
    let routes = fixture.routes.clone();
    let attempts = AtomicUsize::new(0);
    let result = consistent_snapshot(&fixture.routes.active, "owner", "session", || {
        attempts.fetch_add(1, Ordering::SeqCst);
        drop(routes.admit("owner", "session", false).unwrap());
        async { Ok::<_, ()>(json!({"seq": 0})) }
    })
    .await
    .unwrap();
    assert!(result.is_none());
    assert_eq!(attempts.load(Ordering::SeqCst), 3);
    assert!(fixture.routes.active.snapshots.lock().unwrap().is_empty());
    fixture.finish().await;
}

#[tokio::test]
async fn close_cancels_admitted_turn_and_rejects_new_turns() {
    let fixture = Fixture::new(false, 0, ChatLimits::default()).await;
    let lease = fixture.routes.admit("owner", "session", false).unwrap();
    let cancellation = lease.cancellation.clone();
    fixture.routes.close();
    assert!(cancellation.is_cancelled());
    assert!(fixture.routes.admit("owner", "other", false).is_err());
    drop(lease);
    fixture.routes.shutdown().await.unwrap();
    let _ = fixture.shutdown.send(());
    fixture.server.await.unwrap().unwrap();
    fixture.auth.shutdown().await.unwrap();
}

#[tokio::test]
async fn device_change_and_turn_admission_are_exclusive_per_session() {
    let fixture = Fixture::new(false, 1, ChatLimits::default()).await;
    let change = fixture.routes.reserve_idle_session("session").unwrap();
    assert!(fixture.routes.reserve_idle_session("session").is_none());
    let blocked = fixture
        .post("/api/chat")
        .json(&json!({"sessionId":"session","content":"hi"}))
        .send()
        .await
        .unwrap();
    assert_eq!(blocked.status(), 409);
    assert_eq!(fixture.factory.calls.load(Ordering::SeqCst), 0);
    let other = fixture
        .routes
        .admit("owner", "other-session", false)
        .unwrap();
    drop(other);
    drop(change);
    let turn = fixture.routes.admit("owner", "session", false).unwrap();
    assert!(fixture.routes.reserve_idle_session("session").is_none());
    drop(turn);
    assert!(fixture.routes.reserve_idle_session("session").is_some());
    fixture.finish().await;
}

#[tokio::test]
async fn chat_edit_keeps_its_admission_reservation_after_request_drops() {
    let fixture = Fixture::new(false, 1, ChatLimits::default()).await;
    fixture
        .auth
        .with_database(|db| {
            db.execute(
                "INSERT INTO messages(id,session_id,role,content,created_at)
                 VALUES ('original','session','user','original prompt','2026-01-01T00:00:00Z')",
                [],
            )?;
            Ok(())
        })
        .await
        .unwrap();
    let (entered, retired) = oneshot::channel();
    let (release, wait_for_release) = oneshot::channel();
    *fixture.factory.next_retirement.lock().unwrap() = Some(TestRetirementGate {
        entered,
        release: wait_for_release,
    });

    let request = axum::http::Request::builder()
        .method("POST")
        .uri("/api/sessions/session/restart-from")
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {}", fixture.token))
        .body(axum::body::Body::from(
            json!({"messageId":"session-0","expectedContent":"original prompt"}).to_string(),
        ))
        .unwrap();
    let edit = tokio::spawn(session_restart_from(
        State(fixture.routes.clone()),
        Path("session".into()),
        request,
    ));
    let session = tokio::time::timeout(Duration::from_secs(3), retired)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(session, "session");
    edit.abort();
    assert!(edit.await.unwrap_err().is_cancelled());

    let blocked = fixture
        .post("/api/chat")
        .json(&json!({"sessionId":"session","content":"corrected prompt"}))
        .send()
        .await
        .unwrap();
    assert_eq!(blocked.status(), 409);
    assert_eq!(fixture.factory.calls.load(Ordering::SeqCst), 0);
    drop(fixture.routes.admit("owner", "unrelated", false).unwrap());

    let settled = fixture.routes.active.admission_changed.notified();
    release.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(3), settled)
        .await
        .unwrap();
    let rows = fixture
        .auth
        .with_database(|db| {
            Ok(db.query_row(
                "SELECT count(*) FROM messages WHERE session_id='session'",
                [],
                |row| row.get::<_, i64>(0),
            )?)
        })
        .await
        .unwrap();
    assert_eq!(rows, 0);
    drop(fixture.routes.admit("owner", "session", false).unwrap());
    fixture.finish().await;
}

#[tokio::test]
async fn halt_cancels_only_the_owners_thread_leases() {
    let fixture = Fixture::new(false, 0, ChatLimits::default()).await;
    let thread = fixture.routes.admit("owner", "thread", true).unwrap();
    let chat = fixture.routes.admit("owner", "chat", false).unwrap();
    let other = fixture.routes.admit("other", "other-thread", true).unwrap();
    fixture.routes.cancel_owner_threads("owner");
    assert!(thread.cancellation.is_cancelled());
    assert!(!chat.cancellation.is_cancelled());
    assert!(!other.cancellation.is_cancelled());
    drop((thread, chat, other));
    assert!(fixture.routes.active.turns.lock().unwrap().is_empty());
    fixture.finish().await;
}

#[tokio::test]
async fn starting_assigned_todo_runs_one_delivery_thread_and_preserves_its_review_link() {
    use crate::services::repositories::RepositoryService;

    struct WorktreeFixture(PathBuf);
    impl Drop for WorktreeFixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    async fn git(root: &std::path::Path, args: &[&str]) -> String {
        let output = tokio::process::Command::new("git")
            .current_dir(root)
            .args(["-c", "core.hooksPath=/dev/null"])
            .args(args)
            .output()
            .await
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }

    async fn json_response(request: reqwest::RequestBuilder) -> Value {
        let response = request.send().await.unwrap();
        let status = response.status();
        let body = response.json().await.unwrap();
        assert!(status.is_success(), "{status}: {body}");
        body
    }

    let fixture = Fixture::new(false, 1, ChatLimits::default()).await;
    let scratch = WorktreeFixture(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/disposable")
            .join(format!("todo-start-{}", uuid::Uuid::new_v4())),
    );
    let repo = scratch.0.join("source");
    std::fs::create_dir_all(&repo).unwrap();
    let repo = repo.canonicalize().unwrap();
    git(&repo, &["init", "--initial-branch=main"]).await;
    std::fs::write(repo.join("fixture.txt"), "base commit\n").unwrap();
    git(&repo, &["add", "fixture.txt"]).await;
    git(
        &repo,
        &[
            "-c",
            "user.name=Todo Test",
            "-c",
            "user.email=todo@example.test",
            "commit",
            "-m",
            "Fixture",
        ],
    )
    .await;
    let base = git(&repo, &["rev-parse", "HEAD"]).await;
    let repo_root = repo.to_string_lossy().into_owned();
    let repo_id = fixture.auth.with_database(move |db| {
        db.execute(
            "INSERT INTO persona_agents VALUES ('delivery-agent','owner',?1,'now')",
            [json!({"providerId":"jait","model":"configured-model","persona":"Check the fixture file."}).to_string()],
        )?;
        Ok(RepositoryService::new(db).create(serde_json::from_value(json!({
            "name":"Delivery fixture", "localPath":repo_root, "defaultBranch":"main", "userId":"owner"
        }))?)?.id)
    }).await.unwrap();

    let ticket = "Deliver the assigned Todo";
    let created = json_response(
        fixture
            .post(&format!("/api/repos/{repo_id}/todos"))
            .json(&json!({"message":ticket})),
    )
    .await;
    let todo_id = created["todo"]["id"].as_str().unwrap();
    let work_path = format!("/api/jait-todos/{todo_id}/work");
    let start_path = format!("/api/jait-todos/{todo_id}/start");
    let work = |body: Value| json_response(fixture.post(&work_path).json(&body));
    let assigned = work(json!({"action":"assign","agentId":"delivery-agent","revision":0})).await;
    let start_payload = |revision: &Value| json!({"revision":revision});
    let payload = start_payload(&assigned["todo"]["work"]["revision"]);
    let unauthorized = fixture
        .client
        .post(format!("{}{start_path}", fixture.url))
        .json(&payload)
        .send()
        .await
        .unwrap();
    assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);
    let start = || fixture.post(&start_path).json(&payload).send();
    let (a, b) = tokio::join!(start(), start());
    let (a, b) = (a.unwrap(), b.unwrap());
    let (accepted, duplicate) = if a.status().is_success() {
        (a, b)
    } else {
        (b, a)
    };
    assert_eq!(duplicate.status(), StatusCode::CONFLICT);
    let started: Value = accepted.error_for_status().unwrap().json().await.unwrap();
    let claimed = &started["todo"]["work"];
    let thread_id = claimed["threadId"].as_str().unwrap().to_owned();
    assert_eq!(claimed["attemptId"], thread_id);
    assert_eq!(claimed["assigneeId"], "delivery-agent");

    let (path, branch) = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let thread = thread_id.clone();
            let row = fixture.auth.with_database(move |db| {
                Ok(db.query_row(
                    "SELECT working_directory, branch, status FROM agent_threads WHERE id=?1 AND runtime_mode='supervised' AND kind='delivery'",
                    [thread],
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)),
                )?)
            }).await.unwrap();
            if row.2 == "completed" {
                break (row.0, row.1);
            }
            assert_eq!(row.2, "running");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }).await.expect("the delivery thread did not complete");
    let worktree = PathBuf::from(path);
    assert_eq!(worktree.parent(), repo.parent());
    assert_ne!(worktree, repo);
    assert_eq!(branch, format!("jait/todo-{thread_id}"));
    assert_eq!(git(&worktree, &["rev-parse", "HEAD"]).await, base);
    assert!(fixture.factory.provider.started.load(Ordering::SeqCst));

    let retry = json_response(
        fixture
            .post(&start_path)
            .json(&start_payload(&claimed["revision"])),
    )
    .await;
    assert_eq!(retry["todo"]["work"], *claimed);
    assert_eq!(fixture.factory.calls.load(Ordering::SeqCst), 1);
    let thread = thread_id.clone();
    let activities = fixture.auth.with_database(move |db| {
        let mut query = db.prepare("SELECT payload FROM agent_thread_activities WHERE thread_id=?1 AND kind='message' AND json_extract(payload,'$.role')='user'")?;
        Ok(query.query_map([thread], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?)
    }).await.unwrap();
    assert_eq!(activities.len(), 1);
    let activity: Value = serde_json::from_str(&activities[0]).unwrap();
    assert_eq!(activity["content"], ticket);
    assert!(
        activity["fullContent"]
            .as_str()
            .unwrap()
            .contains("Check the fixture file.")
    );

    let review = work(json!({
        "action":"request_review", "revision":claimed["revision"], "attemptId":thread_id, "threadId":thread_id
    })).await;
    assert_eq!(review["todo"]["work"]["reviewState"], "pending");
    let approved = work(json!({
        "action":"review", "revision":review["todo"]["work"]["revision"], "approve":true
    }))
    .await;
    assert_eq!(approved["todo"]["status"], "done");
    assert_eq!(approved["todo"]["work"]["threadId"], thread_id);
    fixture.finish().await;
}

#[tokio::test]
async fn scheduled_check_child_uses_its_recorded_tool_scope() {
    let fixture = Fixture::new(false, 0, ChatLimits::default()).await;
    let root = fixture.routes.project_root.canonicalize().unwrap();
    fixture
        .auth
        .with_database(move |db| {
            let root = root.to_str().unwrap();
            db.execute(
                "INSERT INTO persona_agents VALUES ('agent','owner','{\"name\":\"Agent\",\"providerId\":\"jait\"}','now')",
                [],
            )?;
            for id in ["check", "child", "legacy"] {
                db.execute(
                    "INSERT INTO agent_threads
                     (id,user_id,persona_agent_id,title,provider_id,status,working_directory,created_at,updated_at)
                     VALUES (?1,'owner','agent',?1,'jait','idle',?2,'now','now')",
                    rusqlite::params![id, root],
                )?;
            }
            db.execute(
                "INSERT INTO session_state (session_id,key,value,updated_at) VALUES
                    ('check',?1,'[\"file.read\",\"thread.control\"]','now'),
                    ('check',?2,'true','now')",
                rusqlite::params![
                    crate::services::persona_self_check::PERSONA_SELF_CHECK_SCOPE,
                    crate::services::persona_self_check::SUPERVISED_SELF_CHECK,
                ],
            )?;
            let grant = team_handoff_authority::for_thread(db, "owner", "check")?.unwrap();
            let legacy = team_handoff_authority::ThreadHandoff::relay(
                false,
                grant.allowed_tools.clone(),
                "session",
                None,
            );
            for (id, handoff) in [("child", grant), ("legacy", legacy)] {
                team_handoff_authority::CreatorAuthority {
                    handoff,
                    project_root: root.to_owned(),
                    persona_agent_id: "agent".into(),
                }
                .store(db, id)?;
            }
            Ok(())
        })
        .await
        .unwrap();

    let legacy = fixture
        .post("/api/threads/legacy/start")
        .json(&json!({"message":"Read a file."}))
        .send()
        .await
        .unwrap();
    assert_eq!(legacy.status(), 403);
    assert_eq!(fixture.factory.calls.load(Ordering::SeqCst), 0);

    let child = fixture
        .post("/api/threads/child/start")
        .json(&json!({"message":"Read a file."}))
        .send()
        .await
        .unwrap();
    assert_eq!(child.status(), 200, "{}", child.text().await.unwrap());
    let selections = fixture.factory.selections.lock().unwrap();
    let admitted = selections.last().unwrap();
    assert!(admitted.thread_execution);
    let handoff = admitted.handoff.as_ref().unwrap();
    assert!(handoff.requires_supervision());
    assert_eq!(
        handoff.allowed_tools.as_deref().unwrap(),
        ["file.read", "thread.control"]
    );
    drop(selections);
    fixture.finish().await;
}

#[tokio::test]
async fn thread_start_rolls_back_status_when_the_activity_insert_fails() {
    let fixture = Fixture::new(false, 0, ChatLimits::default()).await;
    fixture
        .auth
        .with_database(|db| {
            db.execute_batch(
                "INSERT INTO agent_threads (id,user_id,session_id,title,provider_id,status,created_at,updated_at)
                 VALUES ('thread','owner','session','test','configured-provider','idle','now','now');
                 CREATE TRIGGER reject_thread_activity BEFORE INSERT ON agent_thread_activities
                 BEGIN SELECT RAISE(ABORT, 'activity insert failed'); END;",
            )?;
            Ok(())
        })
        .await
        .unwrap();
    let start = || {
        fixture
            .post("/api/threads/thread/start")
            .json(&json!({"message":"start"}))
    };
    assert_eq!(
        start().send().await.unwrap().status(),
        StatusCode::INTERNAL_SERVER_ERROR
    );
    assert!(!fixture.factory.provider.started.load(Ordering::SeqCst));
    let status: String = fixture
        .auth
        .with_database(|db| {
            db.execute_batch("DROP TRIGGER reject_thread_activity")?;
            Ok(db.query_row(
                "SELECT status FROM agent_threads WHERE id = 'thread'",
                [],
                |row| row.get(0),
            )?)
        })
        .await
        .unwrap();
    assert_eq!(status, "idle");
    assert_eq!(start().send().await.unwrap().status(), StatusCode::OK);
    fixture.finish().await;
}

#[tokio::test]
async fn halt_interrupts_running_thread_and_resume_allows_another_turn() {
    let fixture = Fixture::new(true, 1, ChatLimits::default()).await;
    fixture.auth.with_database(|db| {
        db.execute("INSERT INTO agent_threads (id,user_id,session_id,title,provider_id,status,created_at,updated_at) VALUES ('thread','owner','session','test','configured-provider','idle','now','now')", [])?;
        Ok(())
    }).await.unwrap();
    assert_eq!(
        fixture
            .post("/api/threads/thread/start")
            .json(&json!({"message":"start"}))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    tokio::time::timeout(Duration::from_secs(5), async {
        while !fixture.factory.provider.started.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("provider did not start");
    assert_eq!(
        fixture
            .post("/api/agent-control/halt")
            .json(&json!({"reason":"test"}))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let status: String = fixture
                .auth
                .with_database(|db| {
                    Ok(db.query_row(
                        "SELECT status FROM agent_threads WHERE id='thread'",
                        [],
                        |row| row.get(0),
                    )?)
                })
                .await
                .unwrap();
            if status == "interrupted" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("halt did not interrupt running thread");
    tokio::time::timeout(Duration::from_secs(5), async {
        while !fixture.routes.active.turns.lock().unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("interrupted turn did not release its lease");
    assert_eq!(
        fixture
            .post("/api/threads/thread/resume")
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .status(),
        409
    );
    assert_eq!(
        fixture
            .post("/api/agent-control/resume")
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    fixture
        .factory
        .provider
        .pause
        .store(false, Ordering::SeqCst);
    assert_eq!(
        fixture
            .post("/api/threads/thread/resume")
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let status: String = fixture
                .auth
                .with_database(|db| {
                    Ok(db.query_row(
                        "SELECT status FROM agent_threads WHERE id='thread'",
                        [],
                        |row| row.get(0),
                    )?)
                })
                .await
                .unwrap();
            if status == "completed" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("resumed thread did not complete");
    fixture.finish().await;
}

#[tokio::test]
async fn resume_during_halt_teardown_does_not_cancel_new_thread() {
    use crate::services::agent_control::AgentStopResult;
    let entered = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let stop: crate::routes::agent_control::StopAgents = {
        let entered = entered.clone();
        let release = release.clone();
        Arc::new(move |_| {
            let entered = entered.clone();
            let release = release.clone();
            Box::pin(async move {
                entered.notify_one();
                release.notified().await;
                Ok(AgentStopResult::Count(0.0))
            })
        })
    };
    let fixture = Fixture::with_stop_hook(true, 1, ChatLimits::default(), Some(stop)).await;
    fixture.auth.with_database(|db| {
        db.execute("INSERT INTO agent_threads (id,user_id,session_id,title,provider_id,status,created_at,updated_at) VALUES ('thread','owner','session','test','configured-provider','idle','now','now')", [])?;
        Ok(())
    }).await.unwrap();
    let old = fixture.routes.admit("owner", "old-session", true).unwrap();
    let halt = fixture.post("/api/agent-control/halt").json(&json!({}));
    let halt = tokio::spawn(async move { halt.send().await.unwrap() });
    tokio::time::timeout(Duration::from_secs(5), entered.notified())
        .await
        .expect("halt did not reach teardown");
    assert!(old.cancellation.is_cancelled());
    drop(old);
    assert_eq!(
        fixture
            .post("/api/agent-control/resume")
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(
        fixture
            .post("/api/threads/thread/start")
            .json(&json!({"message":"new"}))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    tokio::time::timeout(Duration::from_secs(5), async {
        while !fixture.factory.provider.started.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("new thread did not start");
    release.notify_one();
    assert_eq!(halt.await.unwrap().status(), 200);
    {
        let active = fixture.routes.active.turns.lock().unwrap();
        assert!(
            !active
                .get("session")
                .expect("new thread was removed")
                .cancellation
                .is_cancelled()
        );
    }
    fixture.finish().await;
}

type ThreadSelectionRow = (
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
);

async fn seed_selected_thread(fixture: &Fixture, status: &str) {
    let status = status.to_owned();
    fixture
        .auth
        .with_database(move |db| {
            db.execute(
                "INSERT INTO agent_threads (id,user_id,session_id,title,provider_id,model,reasoning_effort,runtime_mode,persona_agent_id,status,provider_session_id,created_at,updated_at) VALUES ('thread','owner','session','test','configured-provider','configured-model','high','supervised','agent-1',?1,'dead-session','now','now')",
                rusqlite::params![status],
            )?;
            Ok(())
        })
        .await
        .unwrap();
}

async fn selected_thread_row(fixture: &Fixture) -> ThreadSelectionRow {
    fixture
        .auth
        .with_database(|db| {
            Ok(db.query_row(
                "SELECT provider_id, model, reasoning_effort, runtime_mode, persona_agent_id, provider_session_id, status FROM agent_threads WHERE id = 'thread'",
                [],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                        row.get(5)?,
                        row.get(6)?,
                    ))
                },
            )?)
        })
        .await
        .unwrap()
}

async fn wait_for_thread_completed(fixture: &Fixture) {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if selected_thread_row(fixture).await.6.as_deref() == Some("completed") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("switched thread did not complete");
}

#[tokio::test]
async fn local_team_steering_preserves_the_delivery_and_respects_newer_stops() {
    use crate::routes::threads::ThreadRoutes;
    use tower::ServiceExt;

    async fn state(fixture: &Fixture) -> (String, String, Vec<Value>) {
        fixture
            .auth
            .with_database(|db| {
                let statuses = db.query_row(
                    "SELECT t.status,d.status FROM agent_threads t
                 JOIN team_room_deliveries d ON d.session_id=t.id WHERE d.id='delivery'",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )?;
                let mut query = db.prepare(
                    "SELECT data FROM team_room_messages WHERE room_id='room' ORDER BY rowid",
                )?;
                let mut messages = Vec::new();
                for row in query.query_map([], |row| row.get::<_, String>(0))? {
                    messages.push(serde_json::from_str(&row?)?);
                }
                assert_eq!(
                    db.query_row(
                        "SELECT status FROM team_room_deliveries WHERE id='independent'",
                        [],
                        |row| row.get::<_, String>(0),
                    )?,
                    "queued"
                );
                Ok((statuses.0, statuses.1, messages))
            })
            .await
            .unwrap()
    }

    let path = "/api/threads/team-thread/steer";
    for (outcome, expected_status) in [
        ("applied", 200),
        ("stop", 409),
        ("scope changed", 409),
        ("refused", 503),
    ] {
        let fixture = Fixture::new(true, 1, ChatLimits::default()).await;
        let session = super::team_execution::start_test_local_assignment(&fixture.routes).await;
        tokio::time::timeout(Duration::from_secs(3), async {
            while !fixture.factory.provider.started.load(Ordering::SeqCst) {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();

        let foreign = sign_auth_token(
            &AuthUser {
                id: "other".into(),
                username: "other".into(),
            },
            "fixture-key",
        )
        .unwrap();
        let request = json!({"message":"Private correction for this Thread."});
        assert_eq!(
            fixture
                .client
                .post(format!("{}{path}", fixture.url))
                .bearer_auth(foreign)
                .json(&request)
                .send()
                .await
                .unwrap()
                .status(),
            404
        );
        assert_eq!(state(&fixture).await.1, "running");

        let gate = Arc::new(TestPrepareGate {
            fail: outcome == "refused",
            ..Default::default()
        });
        *fixture.factory.next_prepare.lock().unwrap() = Some(gate.clone());
        let steer = fixture.post(path).json(&request);
        let pending = tokio::spawn(async move { steer.send().await.unwrap() });
        tokio::time::timeout(Duration::from_secs(3), gate.entered.notified())
            .await
            .unwrap();
        let (thread, delivery, messages) = state(&fixture).await;
        assert_eq!(thread, "interrupted", "{outcome}");
        assert_eq!(delivery, "running", "{outcome}");
        assert_eq!(messages.len(), 1, "{outcome}");

        if outcome == "stop" {
            // Leave provider preparation held until the stop commits. The
            // replacement observes cancellation through its own session lease.
            let routes = fixture.routes.clone();
            let stop = ThreadRoutes::new(fixture.auth.clone())
                .with_turn_cancel(Arc::new(move |owner, session| {
                    routes.cancel_thread_turn(owner, session)
                }))
                .router();
            let stopped = stop
                .oneshot(
                    axum::http::Request::builder()
                        .method("POST")
                        .uri("/api/threads/team-thread/stop")
                        .header("authorization", format!("Bearer {}", fixture.token))
                        .body(axum::body::Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(stopped.status(), 200);
        } else if outcome == "scope changed" {
            fixture.auth.with_database(move |db| {
                db.execute("UPDATE sessions SET metadata=json_set(metadata,'$.teamWork.messageId','changed') WHERE id=?1", [session])?;
                Ok(())
            }).await.unwrap();
        }
        fixture
            .factory
            .provider
            .pause
            .store(false, Ordering::SeqCst);
        gate.release.notify_one();
        let response = pending.await.unwrap();
        // Common preparation returns the existing CHAT_CANCELLED status when
        // Stop signals the replacement lease before it reaches the writer.
        assert_eq!(
            response.status(),
            expected_status,
            "{outcome}: {}",
            response.text().await.unwrap()
        );

        let delivery_status = if outcome == "applied" {
            "completed"
        } else {
            "cancelled"
        };
        let (thread, _, messages) = tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                let snapshot = state(&fixture).await;
                if snapshot.1 == delivery_status {
                    break snapshot;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        if outcome == "applied" {
            assert_eq!(thread, "completed");
            assert_eq!(fixture.bodies().len(), 2);
            assert!(
                fixture.bodies()[1]
                    .to_string()
                    .contains("Private correction")
            );
            assert_eq!(messages.len(), 3);
            assert_eq!(messages[1]["sender"]["kind"], "system");
            assert_eq!(messages[1]["parentMessageId"], "assignment");
            assert_eq!(messages[1]["recipientIds"], json!([]));
            assert_eq!(
                messages[1]["content"],
                "Work on this assignment was redirected."
            );
            assert_eq!(messages[2]["kind"], "result");
        } else {
            assert_eq!(thread, "interrupted");
            assert_eq!(fixture.bodies().len(), 1);
            if outcome == "stop" {
                assert_eq!(messages.len(), 2);
                assert_eq!(
                    messages[1]["content"],
                    "The owner stopped work on this assignment."
                );
            } else {
                assert_eq!(messages.len(), 1);
            }
        }
        fixture.finish().await;
    }
}

#[tokio::test]
async fn thread_send_with_new_provider_continues_the_same_thread() {
    let fixture = Fixture::new(false, 0, ChatLimits::default()).await;
    seed_selected_thread(&fixture, "error").await;
    let response = fixture
        .post("/api/threads/thread/send")
        .json(&json!({
            "message": "Continue please",
            "providerId": "other-configured-provider",
            "model": "other-configured-model",
            "reasoningEffort": null
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["ok"], true);
    assert_eq!(body["threadId"], "thread");
    wait_for_thread_completed(&fixture).await;
    // Same thread, new selection: persona link preserved, dead session retired.
    assert_eq!(
        selected_thread_row(&fixture).await,
        (
            Some("other-configured-provider".into()),
            Some("other-configured-model".into()),
            None,
            Some("supervised".into()),
            Some("agent-1".into()),
            None,
            Some("completed".into()),
        )
    );
    let last_selection = fixture.factory.selections.lock().unwrap().last().cloned();
    assert_eq!(
        last_selection.as_ref(),
        Some(&TurnSelection {
            provider: Some("other-configured-provider".into()),
            model: Some("other-configured-model".into()),
            reasoning_effort: None,
            response_style: None,
            ask_mode: false,
            swarm_mode: false,
            plan_mode: false,
            operator_acp: false,
            terminal_node: None,
            routed_backend: None,
            routed_label: None,
            persona: Default::default(),
            handoff: None,
            assigned_check: None,
            // The stored mode above stays supervised. The provider runs
            // under the existing thread's scope after the switch.
            thread_execution: true,
            temporary_context: None,
            runtime_mode: Some(crate::providers::contracts::RuntimeMode::FullAccess),
        })
    );
    fixture.finish().await;
}

#[tokio::test]
async fn thread_send_with_unconfigured_provider_keeps_the_previous_selection() {
    let fixture = Fixture::new(false, 0, ChatLimits::default()).await;
    seed_selected_thread(&fixture, "error").await;
    let response = fixture
        .post("/api/threads/thread/send")
        .json(&json!({
            "message": "Continue please",
            "providerId": "untrusted",
            "model": "other-configured-model"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        response.json::<Value>().await.unwrap()["error"],
        "PROVIDER_NOT_CONFIGURED"
    );
    assert!(!fixture.factory.provider.started.load(Ordering::SeqCst));
    assert_eq!(
        selected_thread_row(&fixture).await,
        (
            Some("configured-provider".into()),
            Some("configured-model".into()),
            Some("high".into()),
            Some("supervised".into()),
            Some("agent-1".into()),
            Some("dead-session".into()),
            Some("error".into()),
        )
    );
    fixture.finish().await;
}

#[tokio::test]
async fn thread_resume_with_new_provider_and_message_continues_the_same_thread() {
    let fixture = Fixture::new(false, 0, ChatLimits::default()).await;
    seed_selected_thread(&fixture, "error").await;
    let response = fixture
        .post("/api/threads/thread/resume")
        .json(&json!({
            "message": "Continue please",
            "providerId": "other-configured-provider",
            "model": null
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK, "{response:?}");
    wait_for_thread_completed(&fixture).await;
    // Explicit null model is the new provider's default; the old provider's
    // model/effort pins do not leak across the switch.
    assert_eq!(
        selected_thread_row(&fixture).await,
        (
            Some("other-configured-provider".into()),
            None,
            None,
            Some("supervised".into()),
            Some("agent-1".into()),
            None,
            Some("completed".into()),
        )
    );
    let payload: String = fixture
        .auth
        .with_database(|db| {
            Ok(db.query_row(
                "SELECT payload FROM agent_thread_activities WHERE thread_id = 'thread' AND kind = 'message' ORDER BY rowid DESC LIMIT 1",
                [],
                |row| row.get(0),
            )?)
        })
        .await
        .unwrap();
    let payload: Value = serde_json::from_str(&payload).unwrap();
    assert_eq!(payload["fullContent"], "Continue please");
    assert_eq!(payload["content"], "Continue from where you left off.");
    fixture.finish().await;
}

#[tokio::test]
async fn thread_send_switch_while_running_refuses_without_mutating() {
    let fixture = Fixture::new(false, 0, ChatLimits::default()).await;
    seed_selected_thread(&fixture, "running").await;
    let response = fixture
        .post("/api/threads/thread/send")
        .json(&json!({
            "message": "Continue please",
            "providerId": "other-configured-provider"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert_eq!(fixture.factory.calls.load(Ordering::SeqCst), 0);
    assert_eq!(
        selected_thread_row(&fixture).await,
        (
            Some("configured-provider".into()),
            Some("configured-model".into()),
            Some("high".into()),
            Some("supervised".into()),
            Some("agent-1".into()),
            Some("dead-session".into()),
            Some("running".into()),
        )
    );
    fixture.finish().await;
}

#[tokio::test]
async fn thread_resume_without_provider_pick_uses_persona_profile_provider() {
    let fixture = Fixture::new(false, 0, ChatLimits::default()).await;
    seed_selected_thread(&fixture, "error").await;
    fixture
        .auth
        .with_database(|db| {
            db.execute(
                "INSERT INTO persona_agents (id,user_id,data,updated_at) VALUES ('agent-1','owner',?1,'now')",
                rusqlite::params![json!({
                    "providerId": "other-configured-provider",
                    "model": "other-configured-model"
                })
                .to_string()],
            )?;
            Ok(())
        })
        .await
        .unwrap();
    let response = fixture
        .post("/api/threads/thread/resume")
        .json(&json!({"message": "Continue please"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    wait_for_thread_completed(&fixture).await;
    assert_eq!(
        selected_thread_row(&fixture).await,
        (
            Some("other-configured-provider".into()),
            Some("other-configured-model".into()),
            None,
            Some("supervised".into()),
            Some("agent-1".into()),
            None,
            Some("completed".into()),
        )
    );
    fixture.finish().await;
}

#[tokio::test]
async fn queued_thread_message_drains_into_next_thread_turn() {
    use crate::services::json_state::SessionStateService;
    let fixture = Fixture::new(false, 0, ChatLimits::default()).await;
    seed_selected_thread(&fixture, "error").await;
    fixture
        .auth
        .with_database(|db| {
            db.execute(
                "UPDATE agent_threads SET provider_session_id=NULL WHERE id='thread'",
                [],
            )?;
            let mut state = serde_json::Map::new();
            state.insert(
                "queued_thread_messages".into(),
                json!({
                    "thread": [{
                        "id": "queued-1",
                        "content": "Queued follow-up",
                        "fullContent": "Queued follow-up",
                        "providerId": "configured-provider",
                        "model": "configured-model",
                        "reasoningEffort": "high",
                        "queuedAt": 1
                    }]
                }),
            );
            SessionStateService::new(db).set("session", &state)?;
            Ok(())
        })
        .await
        .unwrap();
    fixture
        .routes
        .drain_queued_threads("owner", "session")
        .await;
    wait_for_thread_completed(&fixture).await;
    let calls = fixture.factory.calls.load(Ordering::SeqCst);
    assert!(calls >= 1, "drained queued message did not run a turn");
    let cleared = fixture
        .auth
        .with_database(|db| {
            let values = SessionStateService::new(db).get("session", None)?;
            // TS parity: persisting the normalized null state deletes the
            // session-state row (session-state.ts set()), so get() omits the
            // key instead of returning it as null.
            Ok(values
                .get("queued_thread_messages")
                .is_none_or(|value| value.is_null()))
        })
        .await
        .unwrap();
    assert!(cleared, "drained queued message was not cleared");
    fixture.finish().await;
}

#[test]
fn auto_chat_node_matches_type_script_project_and_personal_precedence() {
    assert_eq!(
        resolve_auto_chat_node(
            Some("project"),
            Some(" linux-a "),
            Some(r#"{"chat":{"nodeId":"mac-a"}}"#)
        ),
        "linux-a"
    );
    assert_eq!(
        resolve_auto_chat_node(
            Some("project"),
            None,
            Some(r#"{"chat":{"nodeId":"mac-a"}}"#)
        ),
        "gateway"
    );
    assert_eq!(
        resolve_auto_chat_node(Some("project"), Some("   "), None),
        "gateway"
    );
    assert_eq!(
        resolve_auto_chat_node(
            None,
            Some("linux-a"),
            Some(r#"{"chat":{"nodeId":" mac-a "}}"#)
        ),
        "mac-a"
    );
    assert_eq!(
        resolve_auto_chat_node(None, None, Some("not json")),
        "gateway"
    );
    assert_eq!(
        resolve_auto_chat_node(None, None, Some(r#"{"chat":{"nodeId":"   "}}"#)),
        "gateway"
    );
    assert_eq!(
        resolve_auto_chat_node(None, None, Some(r#"{"chat":null}"#)),
        "gateway"
    );
}

#[test]
fn select_remote_node_matches_type_script_rules() {
    let nodes = vec![
        json!({"id":"gateway","isGateway":true,"platform":"linux","providers":["claude-code"]}),
        json!({"id":"linux-a","platform":"linux","providers":["codex"]}),
        json!({"id":"win-a","platform":"windows","providers":["claude-code","codex"]}),
        json!({"id":"mac-a","platform":"macos","providers":["claude-code:account"]}),
    ];
    assert_eq!(
        select_remote_node_for_provider(&nodes, "/remote/project", "claude-code", None).as_deref(),
        Some("win-a")
    );
    assert_eq!(
        select_remote_node_for_provider(&nodes, r"C:\work\project", "claude-code", None).as_deref(),
        Some("win-a")
    );
    assert_eq!(
        select_remote_node_for_provider(&nodes, "/remote/project", "codex", None).as_deref(),
        Some("linux-a")
    );
    assert_eq!(
        select_remote_node_for_provider(&nodes, "/remote/project", "claude-code:account", None)
            .as_deref(),
        Some("win-a")
    );
    assert_eq!(
        select_remote_node_for_provider(&nodes, "/remote/project", "claude-code", Some("mac-a"))
            .as_deref(),
        Some("mac-a")
    );
    assert_eq!(
        select_remote_node_for_provider(
            &nodes,
            "/remote/project",
            "claude-code:other",
            Some("mac-a")
        ),
        None
    );
    assert_eq!(
        select_remote_node_for_provider(&nodes, "/remote/project", "codex", Some("mac-a")),
        None
    );
    assert_eq!(
        select_remote_node_for_provider(&nodes, r"C:\work\project", "codex", Some("linux-a")),
        None
    );
    assert_eq!(
        select_remote_node_for_provider(&nodes, "C:/work/project", "auto", Some("linux-a")),
        None
    );
    assert_eq!(
        select_remote_node_for_provider(&nodes, "C:/work/project", "auto", Some("win-a"))
            .as_deref(),
        Some("win-a")
    );
    assert_eq!(
        select_remote_node_for_provider(&nodes, "/remote/project", "auto", Some("mac-a"))
            .as_deref(),
        Some("mac-a")
    );
    assert_eq!(
        select_remote_node_for_provider(&nodes, "/remote/project", "auto", None),
        None
    );
}

#[test]
fn thread_repository_device_matches_only_owned_paired_repository_subdirectories() {
    let db = db::open_database(std::path::Path::new(":memory:")).unwrap();
    db::migrate_database(&db).unwrap();
    db.execute_batch(
        "INSERT INTO users (id, username, password_hash, created_at, updated_at)
            VALUES ('owner', 'owner', 'fixture', 'old', 'old');
         INSERT INTO automation_repositories
            (id, user_id, device_id, name, default_branch, local_path, created_at, updated_at)
            VALUES
            ('parent', 'owner', 'node-parent', 'Project', 'main', '/remote/project', 'old', 'old'),
            ('nested', 'owner', 'node-nested', 'Web', 'main', '/remote/project/apps/web', 'old', 'old'),
            ('windows', 'owner', 'node-windows', 'Windows', 'main', 'C:\\Work\\Repo', 'old', 'old'),
            ('local', 'owner', 'gateway', 'Local', 'main', '/local/project', 'old', 'old'),
            ('other', 'other', 'node-other', 'Other', 'main', '/remote/project/other', 'old', 'old');",
    )
    .unwrap();
    assert_eq!(
        thread_repository_device(&db, "owner", "/remote/project/src")
            .unwrap()
            .as_deref(),
        Some("node-parent")
    );
    assert_eq!(
        thread_repository_device(&db, "owner", "/remote/project/apps/web/pages")
            .unwrap()
            .as_deref(),
        Some("node-nested")
    );
    assert_eq!(
        thread_repository_device(&db, "owner", "/remote/project-other/src").unwrap(),
        None
    );
    assert_eq!(
        thread_repository_device(&db, "owner", "/remote/project/other").unwrap(),
        None
    );
    assert_eq!(
        thread_repository_device(&db, "owner", "/remote/project/other/src").unwrap(),
        None
    );
    assert_eq!(
        thread_repository_device(&db, "owner", "/remote/project/otherwise").unwrap(),
        Some("node-parent".to_owned())
    );
    assert_eq!(
        thread_repository_device(&db, "owner", r"c:\WORK\repo\subdir")
            .unwrap()
            .as_deref(),
        Some("node-windows")
    );
    assert_eq!(
        thread_repository_device(&db, "owner", "/local/project/src").unwrap(),
        None
    );
}

#[tokio::test]
async fn oversized_tool_frames_are_bounded_and_persist_without_failing_turn() {
    let fixture = Fixture::new(false, 1, ChatLimits::default()).await;
    let (sender, mut receiver) = mpsc::channel(16);
    let drain = tokio::spawn(async move { while receiver.recv().await.is_some() {} });
    let cancellation = ProcessCancellation::default();
    let flags = StreamFlags::default();
    let store =
        SqliteTurnStore::new(fixture.auth.clone(), "owner".into(), "session".into()).unwrap();
    let sink = event_sink(
        sender,
        cancellation.clone(),
        ChatLimits::default(),
        store,
        Arc::new(tokio::sync::Mutex::new(())),
        flags.clone(),
        None,
    );
    let huge = "a".repeat(chat_store::MAX_STREAM_EVENT_BYTES + 128 * 1024);
    for event in [
        json!({
            "type": "tool.start",
            "sessionId": "session",
            "callId": "call-big-start",
            "tool": "read",
            "args": {
                "Path": "/repo/large.rs",
                "content": [{"type": "content", "content": {"type": "text", "text": huge}}]
            }
        }),
        json!({
            "type": "tool.output",
            "sessionId": "session",
            "callId": "call-big-output",
            "content": huge
        }),
        json!({
            "type": "tool.result",
            "sessionId": "session",
            "callId": "call-big-result",
            "tool": "read",
            "ok": true,
            "message": huge,
            "data": {"raw": huge}
        }),
        json!({
            "type": "activity",
            "sessionId": "session",
            "kind": "plan",
            "summary": "Large plan update",
            "payload": {"blob": huge}
        }),
    ] {
        sink(event)
            .await
            .expect("oversized tool frame should be bounded and persisted");
    }
    assert!(!flags.stream_failed.load(Ordering::Acquire));
    assert!(!cancellation.is_cancelled());
    let persisted: i64 = fixture
        .auth
        .with_database(|db| {
            Ok(db.query_row(
                "SELECT count(*) FROM session_events WHERE session_id='session' AND type='rust.chat.stream'",
                [],
                |row| row.get(0),
            )?)
        })
        .await
        .unwrap();
    assert_eq!(persisted, 4);
    drop(sink);
    let _ = drain.await;
    fixture.finish().await;
}

#[tokio::test]
async fn default_chat_limits_sustain_multi_megabyte_tool_turns() {
    let fixture = Fixture::new(false, 1, ChatLimits::default()).await;
    let (sender, mut receiver) = mpsc::channel(32);
    let drain = tokio::spawn(async move { while receiver.recv().await.is_some() {} });
    let cancellation = ProcessCancellation::default();
    let flags = StreamFlags::default();
    let store =
        SqliteTurnStore::new(fixture.auth.clone(), "owner".into(), "session".into()).unwrap();
    let sink = event_sink(
        sender,
        cancellation.clone(),
        ChatLimits::default(),
        store,
        Arc::new(tokio::sync::Mutex::new(())),
        flags.clone(),
        None,
    );
    let chunk = "x".repeat(120 * 1024);
    for idx in 0..20 {
        sink(json!({
            "type": "tool.output",
            "sessionId": "session",
            "callId": format!("call-{idx}"),
            "content": chunk
        }))
        .await
        .expect("multi-megabyte tool turn should not hit the per-turn stream limit");
    }
    assert!(!flags.stream_failed.load(Ordering::Acquire));
    assert!(!cancellation.is_cancelled());
    drop(sink);
    let _ = drain.await;
    fixture.finish().await;
}

#[tokio::test]
async fn supervision_stopping_a_side_question_keeps_the_parent_streaming() {
    let fixture = Fixture::new(true, 1, ChatLimits::default()).await;
    let mut parent = fixture
        .post("/api/chat")
        .json(&json!({"sessionId":"session","content":"start work"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    parent.chunk().await.unwrap().unwrap();
    let branch: Value = fixture
        .post("/api/sessions/session/fork?kind=side")
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = branch["id"].as_str().unwrap();
    let mut side = fixture
        .post("/api/chat")
        .json(&json!({"sessionId":id,"content":"what changed?"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    side.chunk().await.unwrap().unwrap();
    for (session, stream) in [(id, side), ("session", parent)] {
        let cancelled: Value = fixture
            .post(&format!("/api/sessions/{session}/cancel"))
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(cancelled["cancelled"], true);
        let rest = stream.text().await.unwrap();
        assert!(
            frames(&rest)
                .iter()
                .any(|e| e["type"] == "done" && e["cancelled"] == true)
        );
        if session == id {
            let source: Value = fixture
                .get("/api/sessions/session/messages")
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            assert_eq!(source["streaming"], true);
            assert!(!source.to_string().contains("what changed?"));
        }
    }
    fixture.finish().await;
}

#[tokio::test]
async fn supervision_review_rechecks_retained_sources_at_each_request() {
    let fixture = Fixture::new(false, 1, ChatLimits::default()).await;
    fixture
        .auth
        .with_database(|db| {
            db.execute_batch(
                "INSERT INTO messages(id,session_id,role,content,created_at)
             VALUES ('first-user','session','user','original prompt','now'),
                    ('assistant','session','assistant','original answer','now'),
                    ('foreign-user','foreign','user','foreign prompt','now');",
            )?;
            let calls = json!([
                {"callId":"original-call","result":"private output"},
                {"callId":"keep-call","result":"another output"},
                {"callId":"ambiguous-call"},{"callId":"ambiguous-call"}
            ]);
            db.execute(
                "UPDATE messages SET tool_calls=?1 WHERE id='assistant'",
                [calls.to_string()],
            )?;

            for id in 1..=4 {
                let boundary = match id {
                    3 => json!({"chatId":"foreign","firstRetainedMessageId":"first-user"}),
                    4 => json!({"chatId":"session","firstRetainedMessageId":"foreign-user"}),
                    _ => json!({"chatId":"session","firstRetainedMessageId":"first-user"}),
                };
                let mut checkpoint = boundary;
                checkpoint["selectionReason"] = json!("compacted-conversation-history");
                checkpoint["estimatedTokens"] = json!(17);
                checkpoint["shortened"] = json!(false);
                let tool_source = |chat, call| {
                    json!({
                        "trace":{"chatId":chat,"messageId":"assistant","callId":call},
                        "selectionReason":"paired-tool-result","estimatedTokens":25,"shortened":true
                    })
                };
                let tool_sources = if id == 3 {
                    vec![
                        tool_source("foreign", "original-call"),
                        tool_source("session", ""),
                    ]
                } else {
                    vec![
                        tool_source("session", "original-call"),
                        tool_source("session", "ambiguous-call"),
                    ]
                };
                let (prior_chat, prior_id) = match id {
                    3 => ("foreign", "first-user"),
                    4 => ("session", "assistant"),
                    _ => ("session", "first-user"),
                };
                let event = json!({
                    "type":"context_usage","total":116,
                    "composition":{
                        "checkpointSource":checkpoint,
                        "toolSources":tool_sources,
                        "priorUserSource":{"chatId":prior_chat,"messageId":prior_id,
                            "selectionReason":"retained-prior-instruction","estimatedTokens":12}
                    }
                });
                db.execute(
                    "INSERT INTO session_events(session_id,log_id,type,payload,created_at)
                 VALUES('session',?1,'rust.chat.stream',?2,?1)",
                    rusqlite::params![id, event.to_string()],
                )?;
            }
            Ok(())
        })
        .await
        .unwrap();

    let read = || async {
        fixture
            .get("/api/sessions/session/review")
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()
    };
    let before = read().await;
    for index in 0..2 {
        let composition = &before["requests"][index]["composition"];
        assert_eq!(composition["checkpointSource"]["availability"], "available");
        assert_eq!(
            composition["checkpointSource"]["firstRetainedMessageId"],
            "first-user"
        );
        assert_eq!(composition["priorUserSource"]["availability"], "available");
        assert_eq!(composition["priorUserSource"]["messageId"], "first-user");
        assert_eq!(composition["toolSources"][0]["availability"], "available");
        assert_eq!(
            composition["toolSources"][0]["trace"]["callId"],
            "original-call"
        );
        assert_eq!(composition["toolSources"][1]["availability"], "unavailable");
        assert!(composition["toolSources"][1].get("trace").is_none());
    }
    for index in 2..4 {
        let composition = &before["requests"][index]["composition"];
        let prior = &composition["priorUserSource"];
        assert_eq!(prior["availability"], "unavailable");
        assert!(prior.get("messageId").is_none());
        assert!(prior.get("chatId").is_none());
        let boundary = &composition["checkpointSource"];
        assert_eq!(boundary["availability"], "unavailable");
        assert!(boundary.get("firstRetainedMessageId").is_none());
        assert!(boundary.get("chatId").is_none());
    }
    for source in before["requests"][2]["composition"]["toolSources"]
        .as_array()
        .unwrap()
    {
        assert_eq!(source["availability"], "unavailable");
        assert!(source.get("trace").is_none());
    }
    assert!(!before.to_string().contains("private output"));
    let denied = fixture
        .get("/api/sessions/foreign/review")
        .send()
        .await
        .unwrap();
    assert_eq!(denied.status(), 404);
    assert_eq!(
        denied.json::<Value>().await.unwrap(),
        json!({"error":"NOT_FOUND"})
    );

    fixture
        .auth
        .with_database(|db| {
            db.execute_batch("DELETE FROM messages WHERE id='first-user';")?;
            db.execute(
                "UPDATE messages SET tool_calls=?1 WHERE id='assistant'",
                [json!([{"callId":"keep-call"}]).to_string()],
            )?;
            Ok(())
        })
        .await
        .unwrap();

    let after = read().await;
    for index in 0..2 {
        let request = &after["requests"][index];
        assert_eq!(request["tokens"], before["requests"][index]["tokens"]);
        assert_eq!(
            request["composition"]["checkpointSource"],
            json!({
                "availability":"unavailable","selectionReason":"compacted-conversation-history",
                "estimatedTokens":17,"shortened":false
            })
        );
        assert_eq!(
            request["composition"]["priorUserSource"],
            json!({
                "availability":"unavailable","selectionReason":"retained-prior-instruction",
                "estimatedTokens":12
            })
        );
        assert_eq!(
            request["composition"]["toolSources"][0],
            json!({
                "availability":"unavailable","selectionReason":"paired-tool-result",
                "estimatedTokens":25,"shortened":true
            })
        );
    }
    assert!(!after.to_string().contains("original-call"));
    fixture.finish().await;
}

#[tokio::test]
async fn supervision_worker_question_is_frozen_and_has_its_own_history() {
    let fixture = Fixture::new(false, 1, ChatLimits::default()).await;
    fixture.auth.with_database(|db| {
        db.execute_batch("INSERT INTO agent_threads(id,user_id,title,provider_id,status,created_at,updated_at) VALUES('worker','owner','Task','jait','running','now','now'),('other-worker','other','Private','jait','running','now','now');
            INSERT INTO agent_thread_activities(id,thread_id,kind,summary,created_at) VALUES('a','worker','message','original progress','now');")?;
        Ok(())
    }).await.unwrap();
    assert_eq!(
        fixture
            .get("/api/sessions/foreign/review")
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(
        fixture
            .post("/api/threads/other-worker/question")
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(
        fixture
            .get("/api/threads/other-worker/review")
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    fixture.auth.with_database(|db| {
        db.execute("INSERT INTO agent_thread_activities(id,thread_id,kind,summary,payload,created_at)
            VALUES('b','worker','tool.result','Running',?1,'now')",
            [json!({"tool":"terminal","callId":"first","ok":true,"data":{"executionId":"e","yielded":true}}).to_string()])?;
        Ok(())
    }).await.unwrap();
    let checkpoint: Value = fixture
        .get("/api/threads/worker/review")
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        checkpoint["recovery"]["records"][0]["outcome"],
        "Outstanding"
    );
    let branch: Value = fixture
        .post("/api/threads/worker/question")
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = branch["id"].as_str().unwrap();
    let metadata: Value = serde_json::from_str(branch["metadata"].as_str().unwrap()).unwrap();
    assert_eq!(metadata["branch"]["kind"], "question");
    fixture.auth.with_database(|db| {
        db.execute("UPDATE agent_thread_activities SET summary='later progress' WHERE thread_id='worker'", [])?;
        Ok(())
    }).await.unwrap();
    for question in ["How far?", "What next?"] {
        let response = fixture
            .post("/api/chat")
            .json(&json!({"sessionId":id,"content":question}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        let body = response.text().await.unwrap();
        assert_eq!(frames(&body).last().unwrap()["type"], "done");
    }
    let sent = fixture.bodies().last().unwrap().to_string();
    assert!(
        sent.contains("original progress")
            && sent.contains("How far?")
            && !sent.contains("later progress")
    );
    let review: Value = fixture
        .get(&format!("/api/sessions/{id}/review"))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(review["state"], "completed");
    fixture.finish().await;
}

#[tokio::test]
async fn repro_chat_reliability_serve_replay_handles_max_size_stored_frame() {
    let fixture = Fixture::new(false, 1, ChatLimits::default()).await;
    let large = json!({
        "type": "token",
        "content": "x".repeat(chat_store::MAX_STREAM_EVENT_BYTES - 128)
    })
    .to_string();
    assert!(large.len() <= chat_store::MAX_STREAM_EVENT_BYTES);
    fixture
        .auth
        .with_database(move |db| {
            db.execute(
                "INSERT INTO session_events(session_id,log_id,type,payload,created_at) VALUES('session',1,'rust.chat.stream',?,0)",
                [r#"{"type":"request","content":"hi"}"#],
            )?;
            db.execute(
                "INSERT INTO session_events(session_id,log_id,type,payload,created_at) VALUES('session',2,'rust.chat.stream',?,0)",
                [&large],
            )?;
            Ok(())
        })
        .await
        .unwrap();
    let events = fixture
        .get("/api/sessions/session/events")
        .header("Last-Event-ID", "1")
        .send()
        .await
        .unwrap();
    assert_eq!(events.status(), 200);
    let body = read_until_type(events, &["token", "replay_required"]).await;
    let payloads = frame_payloads(&body);
    assert_eq!(
        payloads.first().map(|p| &p["type"]),
        Some(&json!("token")),
        "a valid stored frame near MAX_STREAM_EVENT_BYTES must replay instead of stalling on replay_required: {payloads:?}"
    );
    fixture.finish().await;
}

#[tokio::test]
async fn repro_chat_reliability_steer_idempotency_display_segments_and_queue_cleanup() {
    let synced: Arc<Mutex<Vec<(String, Value)>>> = Arc::new(Mutex::new(Vec::new()));
    let synced_capture = synced.clone();
    let fixture = Fixture::with_customizer(true, 1, ChatLimits::default(), None, move |routes| {
        routes.session_events = Some(Arc::new(move |_owner, _session, kind, payload| {
            synced_capture
                .lock()
                .unwrap()
                .push((kind.to_owned(), payload));
        }));
    })
    .await;
    let routes = &fixture.routes;
    let lease = routes.admit("owner", "session", false).unwrap();
    let (acp_tx, mut acp_rx) = mpsc::channel(4);
    {
        let mut turns = routes.active.turns.lock().unwrap();
        let turn = turns.get_mut("session").unwrap();
        turn.stream_turn_id = Some("stream-idem".into());
        turn.steering = Some(SteeringSender::Acp(acp_tx));
    }
    fixture
        .auth
        .with_database(|db| {
            SessionStateService::new(db).set(
                "session",
                &serde_json::Map::from_iter([(
                    "queued_messages".to_owned(),
                    json!([{
                        "id": "q-steer-1",
                        "content": "pivot",
                        "pendingSteer": true,
                        "steerQueuedMessageId": "steer-idem-1"
                    }]),
                )]),
            )?;
            Ok(())
        })
        .await
        .unwrap();
    let payload = json!({
        "message": "pivot",
        "queuedMessageId": "steer-idem-1",
        "displaySegments": [{"type": "text", "text": "pivot"}]
    });
    let first = fixture
        .post("/api/sessions/session/steer")
        .json(&payload)
        .send()
        .await
        .unwrap();
    assert_eq!(first.status(), 200);
    let second = fixture
        .post("/api/sessions/session/steer")
        .json(&payload)
        .send()
        .await
        .unwrap();
    assert_eq!(second.status(), 200);
    let delivered = acp_rx.try_recv().expect("first steer should enqueue");
    assert!(
        acp_rx.try_recv().is_err(),
        "duplicate steer with same queuedMessageId must be idempotent"
    );
    assert_eq!(
        delivered.receipt["displaySegments"]
            .as_array()
            .map(Vec::len),
        Some(1),
        "steering receipt must carry displaySegments: {}",
        delivered.receipt
    );
    let store = SqliteTurnStore::new(fixture.auth.clone(), "owner".into(), "session".into())
        .unwrap()
        .with_events(routes.events.clone())
        .with_request_context(None, 0, routes.session_events.clone())
        .with_turn();
    store
        .append(TurnEvent::User {
            content: "hi".into(),
        })
        .await
        .unwrap();
    store.append_stream_event(delivered.receipt).await.unwrap();
    let (remaining_queue, consumed) = fixture
        .auth
        .with_database(|db| Ok(chat_queue::read(db, "session")?))
        .await
        .unwrap();
    assert!(
        remaining_queue.is_empty(),
        "persisting a steering receipt must remove matching entry from queued_messages: {remaining_queue:?}"
    );
    assert!(
        consumed.iter().any(|id| id == "steer-idem-1"),
        "persisting a steering receipt must record queuedMessageId in consumed ids: {consumed:?}"
    );
    assert!(
        synced
            .lock()
            .unwrap()
            .iter()
            .any(|(kind, payload)| kind == "ui.state-sync"
                && payload == &json!({"key":"queued_messages","value":null}))
    );
    drop(lease);
    fixture.finish().await;
}

#[tokio::test]
async fn repro_chat_reliability_native_steering_large_image_fits_event_limit() {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use image::{ImageFormat, Rgb, RgbImage};
    let fixture = Fixture::new(false, 1, ChatLimits::default()).await;
    let rgb = RgbImage::from_pixel(600, 400, Rgb([21, 111, 200]));
    let mut bytes = std::io::Cursor::new(Vec::new());
    rgb.write_to(&mut bytes, ImageFormat::Png).unwrap();
    let mut bytes = bytes.into_inner();
    bytes.resize(1_100_000, 0);
    let encoded = STANDARD.encode(&bytes);
    let content = native_steering_content(
        "look at this",
        &[json!({"name":"big.png","mimeType":"image/png","data":encoded})],
    );
    let store = SqliteTurnStore::new(fixture.auth.clone(), "owner".into(), "session".into())
        .unwrap()
        .with_turn();
    store
        .append(TurnEvent::User {
            content: "hi".into(),
        })
        .await
        .unwrap();
    store
        .append(TurnEvent::Steering {
            content,
            receipt: json!({
                "type": "steering",
                "sessionId": "session",
                "message": "look at this",
                "queuedMessageId": "steer-big-native"
            }),
        })
        .await
        .expect("large image in native steering must be bounded to fit MAX_EVENT_BYTES");
    fixture.finish().await;
}

#[tokio::test]
async fn repro_chat_reliability_turn_end_releases_lease_before_done_and_drains_without_blocking_on_completion()
 {
    let gate = Arc::new(tokio::sync::Notify::new());
    let gate_hook = gate.clone();
    let fixture = Fixture::with_customizer(false, 1, ChatLimits::default(), None, move |routes| {
        routes.completion = Some(Arc::new(move |_turn| {
            let gate = gate_hook.clone();
            Box::pin(async move {
                gate.notified().await;
            })
        }));
    })
    .await;
    // Part A: when `done` arrives on /events, the lease must already be released so an immediate follow-up starts with 200.
    let events = fixture
        .get("/api/sessions/session/events")
        .send()
        .await
        .unwrap();
    assert_eq!(events.status(), 200);
    let turn1 = fixture
        .post("/api/chat")
        .json(&json!({"sessionId":"session","content":"turn 1"}))
        .send()
        .await
        .unwrap();
    assert_eq!(turn1.status(), 200);
    let _ = read_until_type(events, &["done"]).await;
    let snapshot: Value = fixture
        .get("/api/sessions/session/messages?limit=10")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        snapshot["streaming"],
        json!(false),
        "after done arrives on /events, snapshot must not report streaming:true"
    );
    let turn2 = fixture
        .post("/api/chat")
        .json(&json!({"sessionId":"session","content":"turn 2 immediate"}))
        .send()
        .await
        .unwrap();
    assert_eq!(
        turn2.status(),
        200,
        "follow-up sent immediately after done must start with 200 instead of racing the lease into 202 queued"
    );
    assert_eq!(
        frames(&turn2.text().await.unwrap()).last().unwrap()["type"],
        "done"
    );
    let _ = turn1.text().await;

    // Part B: a queued message must drain promptly even when completion() is blocked.
    fixture
        .auth
        .with_database(|db| {
            SessionStateService::new(db).set(
                "session",
                &serde_json::Map::from_iter([(
                    "queued_messages".to_owned(),
                    json!([{"id":"q-drain-fast","content":"turn 3 queued"}]),
                )]),
            )?;
            Ok(())
        })
        .await
        .unwrap();
    let turn3_trigger = fixture
        .post("/api/chat")
        .json(&json!({"sessionId":"session","content":"turn 3 trigger"}))
        .send()
        .await
        .unwrap();
    assert_eq!(turn3_trigger.status(), 200);
    let _ = turn3_trigger.text().await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    loop {
        let seen = fixture
            .bodies()
            .iter()
            .any(|body| body.to_string().contains("turn 3 queued"));
        if seen {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "queued message was blocked from draining while completion() was pending"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    gate.notify_waiters();
    fixture.finish().await;
}

#[tokio::test]
async fn repro_chat_reliability_request_sse_frame_carries_turn_metadata() {
    let fixture = Fixture::with_customizer(false, 1, ChatLimits::default(), None, |routes| {
        routes.upload_slots = Some(Arc::new(tokio::sync::Semaphore::new(2)));
    })
    .await;
    let events = fixture
        .get("/api/sessions/session/events")
        .send()
        .await
        .unwrap();
    assert_eq!(events.status(), 200);
    let turn = fixture
        .post("/api/chat")
        .json(&json!({
            "sessionId": "session",
            "content": "check metadata",
            "queuedMessageId": "q-meta-1",
            "displaySegments": [{"type": "text", "text": "check metadata"}],
            "attachments": [{"name": "note.txt", "mimeType": "text/plain", "data": "aGk="}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(turn.status(), 200);
    let body = read_until_type(events, &["done"]).await;
    let payloads = frame_payloads(&body);
    let req = payloads
        .iter()
        .find(|p| p["type"] == "request")
        .expect("expected request SSE frame");
    assert_eq!(
        req["authorUserId"], "owner",
        "request frame missing authorUserId: {req}"
    );
    assert!(
        req["turnId"].as_str().is_some_and(|s| !s.is_empty()),
        "request frame missing turnId: {req}"
    );
    assert_eq!(
        req["queuedMessageId"], "q-meta-1",
        "request frame missing queuedMessageId: {req}"
    );
    assert_eq!(
        req["attachmentCount"], 1,
        "request frame missing attachmentCount: {req}"
    );
    assert!(
        req["displaySegments"]
            .as_array()
            .is_some_and(|a| !a.is_empty()),
        "request frame missing displaySegments: {req}"
    );
    let _ = turn.text().await;
    fixture.finish().await;
}

#[test]
fn chat_history_import_restarts_keep_supervision_without_granting_access() {
    use crate::providers::contracts::RuntimeMode;
    let mut saved = imported_selection(
        &json!({"provider":"codex","model":"recorded","mode":"ask","runtimeMode":"full-access"}),
        &json!({"responseStyle":"normal"}),
    )
    .unwrap();
    for _ in 0..2 {
        let selection = RestartSelection::decode(&saved).unwrap().selection;
        assert_eq!(selection.runtime_mode, Some(RuntimeMode::Supervised));
        assert!(selection.ask_mode);
        saved = RestartSelection::encode(&selection, false).unwrap();
    }
    let legacy = RestartSelection::decode(r#"{"provider":"codex","runtime_mode":"full-access"}"#)
        .unwrap()
        .selection;
    assert_eq!(legacy.runtime_mode, None);
    assert_eq!(legacy.provider.as_deref(), Some("codex"));
}

#[tokio::test]
async fn redeploy_resumes_background_followup_once_without_a_user_bubble() {
    let fixture = Fixture::new(true, 1, ChatLimits::default()).await;
    SqliteTurnStore::new(fixture.auth.clone(), "owner".into(), "session".into())
        .unwrap()
        .append(TurnEvent::User {
            content: "Check the build".into(),
        })
        .await
        .unwrap();
    let mut input = parse_chat_request(json!({
        "sessionId":"session","content":"","_systemNotification":"Build finished",
        "provider":"configured-provider","model":"configured-model","mode":"ask"
    }))
    .unwrap();
    input.background_terminal_continuation = true;
    let lease = fixture.routes.admit("owner", "session", false).unwrap();
    let response = start_turn(
        &fixture.routes,
        AuthUser {
            id: "owner".into(),
            username: "owner".into(),
        },
        input,
        lease,
        Admission::Synthetic,
    )
    .await;
    assert_eq!(response.status(), 200);
    tokio::time::timeout(Duration::from_secs(3), async {
        while !fixture.factory.provider.started.load(Ordering::SeqCst) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    fixture.routes.shutdown().await.unwrap();
    drop(response);
    chat_store::reconcile_startup_owned(&fixture.auth, Arc::new(()))
        .await
        .unwrap();
    fixture
        .factory
        .provider
        .pause
        .store(false, Ordering::SeqCst);
    let restarted = ChatRoutes::new(
        fixture.auth.clone(),
        fixture.factory.clone(),
        SessionTurnManager::new(NonZeroU16::new(4).unwrap()),
        fixture.routes.project_root.clone(),
    )
    .unwrap();
    let stopped = ProcessCancellation::default();
    restarted.recover_interrupted_chats(&stopped).await;
    tokio::time::timeout(Duration::from_secs(3), async {
        while restarted.turn_active("session") {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    restarted.recover_interrupted_chats(&stopped).await;
    let bodies = fixture.bodies();
    assert_eq!(bodies.len(), 2);
    let messages = bodies[1]["messages"].as_array().unwrap();
    assert!(messages.iter().any(|m| m["content"] == "Check the build"));
    assert_eq!(messages.last().unwrap()["content"], RECOVERY_PROMPT);
    let selections = fixture.factory.selections.lock().unwrap().clone();
    assert_eq!(selections[0], selections[1]);
    assert!(matches!(
        fixture.events().await.last(),
        Some(TurnEvent::Assistant { .. })
    ));
    assert!(
        !fixture.events().await.iter().any(
            |event| matches!(event, TurnEvent::User { content } if content == RECOVERY_PROMPT)
        )
    );
    restarted.shutdown().await.unwrap();
    fixture.finish().await;
}
