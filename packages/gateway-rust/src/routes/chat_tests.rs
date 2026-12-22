use super::*;
use crate::{
    db,
    providers::openai_stream::{ParsedStream, SseDecoder, StreamFailure},
    runtime::chat_turn::TurnEvent,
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
    use crate::providers::openai_stream::format_llm_error;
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
    assert_eq!(public_error(&unknown), "Chat turn could not complete");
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
            self.bodies.lock().unwrap().push(body);
            self.started.store(true, Ordering::SeqCst);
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
struct TestFactory {
    provider: Arc<TestProvider>,
    calls: AtomicUsize,
    selections: Mutex<Vec<super::TurnSelection>>,
}
impl ChatFactory for TestFactory {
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
        Box::pin(async {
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
                pause: AtomicBool::new(pause),
                started: AtomicBool::new(false),
                burst,
                retain: AtomicBool::new(false),
                retained: Mutex::new(None),
                bodies: Mutex::new(Vec::new()),
            }),
            calls: AtomicUsize::new(0),
            selections: Mutex::new(Vec::new()),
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
        let routes = routes.with_user_events(Arc::new(move |_, kind, payload| {
            if kind == "chat.updated" {
                updates.lock().unwrap().push(payload["session"].clone());
            }
        }));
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
async fn chat_recovery_keeps_the_stricter_access_mode_and_preserves_choices() {
    use crate::runtime::chat_turn::TurnPersistence;
    use ProviderRuntimeMode::{FullAccess, Supervised};

    for (recorded, preference, expected) in [
        (None, FullAccess, Supervised),
        (Some(Supervised), FullAccess, Supervised),
        (Some(FullAccess), Supervised, Supervised),
        (Some(FullAccess), FullAccess, FullAccess),
    ] {
        let fixture = Fixture::new(true, 1, ChatLimits::default()).await;
        let mut selection = json!({
            "provider": "configured-provider",
            "model": "other-configured-model",
            "response_style": "simple",
        });
        if let Some(recorded) = recorded {
            selection["runtime_mode"] = json!(recorded);
        }
        SqliteTurnStore::new(fixture.auth.clone(), "owner".into(), "session".into())
            .unwrap()
            .with_turn()
            .with_recovery(selection.to_string(), 0)
            .append(TurnEvent::User {
                content: "Interrupted work".into(),
            })
            .await
            .unwrap();
        fixture
            .auth
            .with_database(move |db| {
                let settings = json!({"chat.providerRuntimeMode": preference});
                SessionStateService::new(db).set("session", settings.as_object().unwrap())?;
                Ok(())
            })
            .await
            .unwrap();
        chat_store::reconcile_startup_owned(&fixture.auth, Arc::new(()))
            .await
            .unwrap();
        fixture
            .routes
            .recover_interrupted_chats(&ProcessCancellation::default())
            .await;
        wait_for_running_turn(&fixture, RECOVERY_PROMPT).await;
        {
            let calls = fixture.factory.selections.lock().unwrap();
            assert_eq!(calls.len(), 1);
            let recovery = &calls[0];
            assert_eq!(recovery.provider.as_deref(), Some("configured-provider"));
            assert_eq!(recovery.model.as_deref(), Some("other-configured-model"));
            assert_eq!(recovery.response_style.as_deref(), Some("simple"));
            assert_eq!(recovery.runtime_mode, Some(expected));
        }
        let (saved, attempts, current): (String, i64, Option<String>) = fixture
            .auth
            .with_database(|db| {
                let (saved, attempts) = db.query_row(
                    "SELECT selection, attempts FROM rust_chat_recovery WHERE session_id='session'",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )?;
                let current =
                    resolve_chat_selection(Some("session"), Some(&SessionStateService::new(db)))?
                        .runtime_mode;
                Ok((saved, attempts, current))
            })
            .await
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&saved).unwrap()["runtime_mode"],
            json!(expected)
        );
        assert_eq!(attempts, 1);
        assert_eq!(current.as_deref(), Some(preference.as_str()));
        fixture.finish().await;
    }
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
    let blocker = match fixture.routes.try_admit("owner", "other-session", None) {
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
        .try_admit("owner", "other-session", None)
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
    let device_change = fixture.routes.device_change_lease("session").unwrap();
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
            routed_backend: None,
            routed_label: None,
            persona: persona::Choice::Clear,
            handoff: None,
            runtime_mode: None,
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
        .claim_send("session", Some("q-x"), "same", &Default::default(), None)
        .await
        .unwrap();
    assert!(
        matches!(first, Claim::Claimed(Some(queue)) if queue == vec![json!({"id":"q-b","content":"other"})])
    );
    let again = fixture
        .routes
        .claim_send(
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
fn stop_and_send_failed_queue_write_preserves_pending_steer() {
    let mut pending = crate::providers::steering_dispatcher::PendingSteers::default();
    let ticket = pending.register("selected");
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
    let lease = fixture.routes.admit("owner", "session", None).unwrap();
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
                .admit("owner", "other-session", None)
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
    drop(fixture.routes.admit("owner", "session", None).unwrap());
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
        drop(routes.admit("owner", "session", None).unwrap());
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
    let lease = fixture.routes.admit("owner", "session", None).unwrap();
    let cancellation = lease.cancellation.clone();
    fixture.routes.close();
    assert!(cancellation.is_cancelled());
    assert!(fixture.routes.admit("owner", "other", None).is_err());
    drop(lease);
    fixture.routes.shutdown().await.unwrap();
    let _ = fixture.shutdown.send(());
    fixture.server.await.unwrap().unwrap();
    fixture.auth.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_new_chat_turn_cancels_the_previous_notification_only() {
    let fixture = Fixture::new(false, 0, ChatLimits::default()).await;
    let first = fixture.routes.admit("owner", "session", None).unwrap();
    let pending = first.pending_notification();
    drop(first);
    assert!(!pending.cancellation.is_cancelled());

    let (sender, _) = mpsc::channel(1);
    let stream = ReceiptStream {
        sender: sender.downgrade(),
        serial: Arc::new(tokio::sync::Mutex::new(())),
        flags: StreamFlags::default(),
    };
    let other = fixture.routes.admit("owner", "other", None).unwrap();
    other.start_streaming(Admission::Direct, "other-turn", stream.clone(), None);
    assert!(!pending.cancellation.is_cancelled());
    drop(other);

    let next = fixture.routes.admit("owner", "session", None).unwrap();
    next.start_streaming(Admission::Direct, "next-turn", stream, None);
    assert!(pending.cancellation.is_cancelled());
    let replacement = next.pending_notification();
    drop(pending);
    drop(next);
    fixture.routes.close();
    assert!(replacement.cancellation.is_cancelled());
    drop(replacement);
    fixture.finish().await;
}

#[tokio::test]
async fn device_change_and_turn_admission_are_exclusive_per_session() {
    let fixture = Fixture::new(false, 1, ChatLimits::default()).await;
    let change = fixture.routes.device_change_lease("session").unwrap();
    assert!(fixture.routes.device_change_lease("session").is_none());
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
        .admit("owner", "other-session", None)
        .unwrap();
    drop(other);
    drop(change);
    let turn = fixture.routes.admit("owner", "session", None).unwrap();
    assert!(fixture.routes.device_change_lease("session").is_none());
    drop(turn);
    assert!(fixture.routes.device_change_lease("session").is_some());
    fixture.finish().await;
}

#[tokio::test]
async fn halt_cancels_only_the_owners_thread_leases() {
    let fixture = Fixture::new(false, 0, ChatLimits::default()).await;
    let thread = fixture
        .routes
        .admit("owner", "thread", Some("thread"))
        .unwrap();
    let chat = fixture.routes.admit("owner", "chat", None).unwrap();
    let other = fixture
        .routes
        .admit("other", "other-thread", Some("other-thread"))
        .unwrap();
    fixture.routes.cancel_owner_threads("owner");
    assert!(thread.cancellation.is_cancelled());
    assert!(!chat.cancellation.is_cancelled());
    assert!(!other.cancellation.is_cancelled());
    drop((thread, chat, other));
    assert!(fixture.routes.active.turns.lock().unwrap().is_empty());
    fixture.finish().await;
}

#[tokio::test]
async fn stop_cancels_only_the_exact_thread_turn_in_the_session() {
    let fixture = Fixture::new(false, 0, ChatLimits::default()).await;
    let turn = fixture
        .routes
        .admit("owner", "session", Some("thread"))
        .unwrap();
    let cancel = fixture.routes.active.thread_turn_canceller();
    assert!(cancel("foreign", "session", "thread").is_none());
    assert!(cancel("owner", "foreign", "thread").is_none());
    assert!(cancel("owner", "session", "other-thread").is_none());
    assert!(!turn.cancellation.is_cancelled());
    let mut drained = cancel("owner", "session", "thread").unwrap();
    assert!(turn.cancellation.is_cancelled());
    assert!(!*drained.borrow_and_update());
    drop(turn);
    drained.changed().await.unwrap();
    assert!(*drained.borrow());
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
async fn thread_guard_checkpoint_commits_with_the_blocked_status_under_the_stop_fence() {
    let fixture = Fixture::new(false, 0, ChatLimits::default()).await;
    fixture.auth.with_database(|db| {
        db.execute(
            "INSERT INTO agent_threads (id,user_id,session_id,title,provider_id,status,created_at,updated_at)
             VALUES ('thread','owner','session','test','configured-provider','running','now','now')",
            [],
        )?;
        Ok(())
    }).await.unwrap();
    let tool_failure = "The requested document is unavailable";
    let mut execution_guard = crate::services::execution_guard::ExecutionGuard::default();
    assert!(execution_guard.before_call().is_none());
    assert!(
        execution_guard
            .record("file.read", true, "A file was read", None)
            .is_none()
    );
    for _ in 0..3 {
        assert!(execution_guard.before_call().is_none());
        execution_guard.record("file.read", false, tool_failure, None);
    }
    let checkpoint = execution_guard.snapshot();
    let reason = checkpoint.stop_reason.as_deref().unwrap();
    assert_eq!(checkpoint.evidence.len(), 1);
    let store = SqliteTurnStore::new(fixture.auth.clone(), "owner".into(), "session".into())
        .unwrap()
        .with_thread_turn("thread".into(), ProcessCancellation::default(), None);
    store.append_stream_event(json!({
        "type":"tool_result","call_id":"trigger","tool":"file.read","ok":false,"message":tool_failure
    })).await.unwrap();
    let finish = |session_id: &str| {
        write_thread_status(
            &fixture.auth,
            "owner",
            "thread",
            "blocked",
            Some(reason),
            None,
            ThreadStatusGuard::Finish {
                session_id: session_id.into(),
                delivery: None,
                recovered: false,
                checkpoint: Some(Box::new(checkpoint.clone())),
            },
            None,
        )
    };
    assert!(matches!(
        finish("foreign").await,
        Ok(ThreadStatusWrite::Unavailable)
    ));
    fixture
        .auth
        .with_database(|db| {
            thread_recovery::mark_interrupted(db, "thread", "owner", "now")?;
            Ok(())
        })
        .await
        .unwrap();
    assert!(matches!(
        finish("session").await,
        Ok(ThreadStatusWrite::Unavailable)
    ));

    fixture
        .auth
        .with_database(|db| {
            db.execute_batch(
                "UPDATE agent_threads SET status='running', error=NULL WHERE id='thread';
             CREATE TRIGGER reject_terminal_activity BEFORE INSERT ON agent_thread_activities
                 WHEN NEW.kind = 'error' BEGIN SELECT RAISE(ABORT, 'fixture write failure'); END;",
            )?;
            Ok(())
        })
        .await
        .unwrap();
    assert!(finish("session").await.is_err());
    fixture
        .auth
        .with_database(|db| {
            let status: String = db.query_row(
                "SELECT status FROM agent_threads WHERE id='thread'",
                [],
                |row| row.get(0),
            )?;
            let activity_count: i64 = db.query_row(
                "SELECT count(*) FROM agent_thread_activities WHERE thread_id='thread'",
                [],
                |row| row.get(0),
            )?;
            assert_eq!((status.as_str(), activity_count), ("running", 1));
            assert!(thread_recovery::get_recovery(db, "thread")?.is_none());
            db.execute_batch("DROP TRIGGER reject_terminal_activity")?;
            Ok(())
        })
        .await
        .unwrap();

    assert!(matches!(
        finish("session").await,
        Ok(ThreadStatusWrite::Saved(_))
    ));
    let (status, error, activities) = fixture.auth.with_database(|db| {
        let (status, error) = db.query_row(
            "SELECT status,error FROM agent_threads WHERE id='thread'", [],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        )?;
        let mut query = db.prepare(
            "SELECT kind,payload FROM agent_thread_activities WHERE thread_id='thread' ORDER BY rowid",
        )?;
        let activities = query.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok((status, error, activities))
    }).await.unwrap();
    assert_eq!((status.as_str(), error.as_str()), ("blocked", reason));
    assert_eq!(
        activities
            .iter()
            .map(|(kind, _)| kind.as_str())
            .collect::<Vec<_>>(),
        ["tool.error", "execution.checkpoint", "error"]
    );
    let result: Value = serde_json::from_str(activities[0].1.as_deref().unwrap()).unwrap();
    assert_eq!(result["callId"], "trigger");
    assert_eq!(result["message"], tool_failure);
    let restored: ExecutionCheckpoint =
        serde_json::from_str(activities[1].1.as_deref().unwrap()).unwrap();
    assert_eq!(restored, checkpoint);
    fixture.finish().await;
}

#[tokio::test]
async fn local_guard_claim_restores_only_the_current_incident_and_preserves_its_attempt_limit() {
    let fixture = Fixture::new(false, 0, ChatLimits::default()).await;
    fixture.auth.with_database(|db| {
        db.execute(
            "INSERT INTO agent_threads (id,user_id,session_id,title,provider_id,status,execution_node_id,created_at,updated_at)
             VALUES ('thread','owner','session','test','configured-provider','running','gateway','now','now')",
            [],
        )?;
        Ok(())
    }).await.unwrap();
    let reason = "Execution blocked: repeated failures reading a document";
    let blocked_checkpoint = ExecutionCheckpoint {
        calls: 17,
        window_calls: 8,
        evidence: vec!["prior evidence".into()],
        window_progress: true,
        failures: [("missing document".into(), 3)].into(),
        infrastructure_failures: Some(5),
        failure_by_tool: [("file.read".into(), "missing document".into())].into(),
        last_action: Some("file.read: failed".into()),
        stop_reason: Some(reason.into()),
    };
    let block = || {
        write_thread_status(
            &fixture.auth,
            "owner",
            "thread",
            "blocked",
            Some(reason),
            None,
            ThreadStatusGuard::Finish {
                session_id: "session".into(),
                delivery: None,
                recovered: false,
                checkpoint: Some(Box::new(blocked_checkpoint.clone())),
            },
            None,
        )
    };
    assert!(matches!(block().await, Ok(ThreadStatusWrite::Saved(_))));
    let recover = |status, session_id: &str, stopped| {
        write_thread_status(
            &fixture.auth,
            "owner",
            "thread",
            status,
            None,
            (status == "running")
                .then(|| thread_message_activity(&Value::Null, BLOCKED_RECOVERY_PROMPT)),
            ThreadStatusGuard::Recovery {
                handoff: None,
                session_id: session_id.into(),
                stopped,
                turn: None,
            },
            None,
        )
    };
    let cancelled = ProcessCancellation::default();
    cancelled.cancel();
    assert!(matches!(
        recover("running", "session", cancelled).await,
        Ok(ThreadStatusWrite::Unavailable)
    ));
    assert!(matches!(
        recover("running", "foreign", ProcessCancellation::default()).await,
        Ok(ThreadStatusWrite::Unavailable)
    ));

    fixture
        .auth
        .with_database(|db| {
            assert_eq!(
                thread_recovery::pending_owned_recovery(db, "thread", "owner", "session")?
                    .unwrap()
                    .attempts,
                0
            );
            db.execute(
                "UPDATE agent_threads SET pr_state='closed' WHERE id='thread'",
                [],
            )?;
            Ok(())
        })
        .await
        .unwrap();
    assert!(matches!(
        recover("running", "session", ProcessCancellation::default()).await,
        Ok(ThreadStatusWrite::Unavailable)
    ));
    fixture
        .auth
        .with_database(|db| {
            db.execute(
                "UPDATE agent_threads SET pr_state=NULL WHERE id='thread'",
                [],
            )?;
            db.execute(
                "UPDATE thread_recovery SET attempts=?1 WHERE thread_id='thread'",
                [MAX_RESTART_ATTEMPTS - 1],
            )?;
            Ok(())
        })
        .await
        .unwrap();

    let Ok(ThreadStatusWrite::Saved(update)) =
        recover("running", "session", ProcessCancellation::default()).await
    else {
        panic!("the current blocked incident should be admitted");
    };
    let restored = *update.recovery_checkpoint.unwrap();
    let expected = ExecutionCheckpoint {
        calls: 17,
        evidence: vec!["prior evidence".into()],
        window_progress: true,
        infrastructure_failures: Some(0),
        last_action: Some("file.read: failed".into()),
        ..ExecutionCheckpoint::default()
    };
    assert_eq!(restored, expected);
    let checkpoint_id = update.message.unwrap()["payload"]["recoveryCheckpointId"]
        .as_str()
        .unwrap()
        .to_owned();
    fixture
        .auth
        .with_database(move |db| {
            let claimed = thread_recovery::get_recovery(db, "thread")?.unwrap();
            assert_eq!(claimed.attempts, MAX_RESTART_ATTEMPTS);
            assert!(!claimed.pending);
            let mut restarted = rusqlite::Connection::open_in_memory()?;
            rusqlite::backup::Backup::new(db, &mut restarted)?.run_to_completion(
                64,
                Duration::ZERO,
                None,
            )?;
            assert_eq!(
                thread_recovery::queue_restart_recovery(&mut restarted, "restart")?,
                ["thread"]
            );
            let tx = restarted.transaction()?;
            let thread_recovery::LocalRecovery::Guard {
                checkpoint_id: resumed,
                checkpoint,
                delivery: None,
                ..
            } = thread_recovery::local_recovery(&tx, "thread", "owner", "session")?
            else {
                panic!("the interrupted recovery should reference its original checkpoint");
            };
            assert_eq!(resumed, checkpoint_id);
            assert_eq!(*checkpoint, expected);
            let pending =
                thread_recovery::pending_owned_recovery(&tx, "thread", "owner", "session")?
                    .unwrap();
            assert_eq!(pending.attempts, MAX_RESTART_ATTEMPTS);
            thread_recovery::clear_recovery(&tx, "thread")?;
            crate::services::thread_activity::append_activity(
                &tx,
                "thread",
                "message",
                "Manual recovery",
                Some(&json!({"role":"user","content":"Manual recovery"})),
            )?;
            assert!(matches!(
                thread_recovery::local_recovery(&tx, "thread", "owner", "session")?,
                thread_recovery::LocalRecovery::Restart
            ));
            Ok(())
        })
        .await
        .unwrap();

    assert!(matches!(block().await, Ok(ThreadStatusWrite::Saved(_))));
    assert!(matches!(
        recover("running", "session", ProcessCancellation::default()).await,
        Ok(ThreadStatusWrite::Unavailable)
    ));
    let Ok(ThreadStatusWrite::Saved(update)) =
        recover("error", "session", ProcessCancellation::default()).await
    else {
        panic!("the capped local incident should settle as an error");
    };
    assert_eq!(
        update.status["error"],
        thread_recovery::BLOCKED_ATTEMPTS_EXHAUSTED
    );
    fixture
        .auth
        .with_database(|db| {
            assert!(thread_recovery::get_recovery(db, "thread")?.is_none());
            Ok(())
        })
        .await
        .unwrap();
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
    let old = fixture.routes.admit("owner", "old-session", Some("thread")).unwrap();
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

#[tokio::test]
async fn automatic_thread_resume_keeps_the_saved_node_when_its_workspace_is_unavailable() {
    use crate::routes::filesystem::{BrowseFuture, FilesystemNodes};

    #[derive(Default)]
    struct PairedNodes(AtomicUsize);

    impl FilesystemNodes for PairedNodes {
        fn register_gateway(&self, _node: Value) {}

        fn nodes<'a>(&'a self, _owner: &'a str) -> BoxFuture<'a, Value> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Box::pin(async { json!([{"id":"other-node","providers":["codex"]}]) })
        }

        fn roots<'a>(&'a self, _owner: &'a str, _node: Value) -> BrowseFuture<'a> {
            panic!("thread recovery requested filesystem roots");
        }

        fn browse<'a>(&'a self, _owner: &'a str, _node: Value, _path: Value) -> BrowseFuture<'a> {
            panic!("thread recovery tried to browse a paired node");
        }
    }

    let fixture = Fixture::new(false, 1, ChatLimits::default()).await;
    let missing_workspace = fixture
        .routes
        .project_root
        .join("unavailable-thread-workspace")
        .to_string_lossy()
        .into_owned();
    fixture
        .auth
        .with_database(move |db| {
            db.execute(
                "INSERT INTO agent_threads (id,user_id,session_id,title,provider_id,status,
                       working_directory,execution_node_id,created_at,updated_at)
                 VALUES ('thread','owner','session','Recover work','codex','interrupted',?1,
                         'gateway','now','now')",
                [missing_workspace],
            )?;
            db.execute(
                "INSERT INTO thread_recovery (thread_id,pending,attempts) VALUES ('thread',1,1)",
                [],
            )?;
            Ok(())
        })
        .await
        .unwrap();

    let nodes = Arc::new(PairedNodes::default());
    let response = admit_thread_turn(
        fixture.routes.clone().with_filesystem_nodes(nodes.clone()),
        AuthUser {
            id: "owner".into(),
            username: "owner".into(),
        },
        "thread".into(),
        ThreadAction::Resume,
        json!({}),
        Some(RestartAdmission {
            session_id: "session",
            stopped: &ProcessCancellation::default(),
        }),
        None,
    )
    .await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(nodes.0.load(Ordering::SeqCst), 0);
    let (node, recovery) = fixture
        .auth
        .with_database(|db| {
            let node: String = db.query_row(
                "SELECT execution_node_id FROM agent_threads WHERE id = 'thread' AND user_id = 'owner'",
                [],
                |row| row.get(0),
            )?;
            Ok((node, thread_recovery::pending_owned_recovery(db, "thread", "owner", "session")?))
        })
        .await
        .unwrap();
    assert_eq!(node, "gateway");
    assert_eq!(recovery.unwrap().attempts, 1);
    fixture.finish().await;
}

#[tokio::test]
async fn exhausted_recovery_publishes_one_owned_terminal_error_and_activity() {
    let fixture = Fixture::new(false, 1, ChatLimits::default()).await;
    fixture.auth.with_database(|db| {
        db.execute_batch("INSERT INTO sessions(id,user_id,created_at,last_active_at,status)
            VALUES ('blocked-chat','owner','now','now','active');
            INSERT INTO agent_threads(id,user_id,session_id,title,provider_id,status,execution_node_id,created_at,updated_at)
            VALUES ('interrupted','owner','session','Recover work','codex','interrupted','gateway','now','now'),
                   ('blocked','owner','blocked-chat','Continue safely','codex','blocked','paired','now','now');
            INSERT INTO agent_control(user_id,halted,updated_at) VALUES ('owner',1,'now');")?;
        db.execute("INSERT INTO thread_recovery(thread_id,pending,attempts,stale_provider_session_id)
            VALUES ('interrupted',1,?1,NULL), ('blocked',1,?1,'retired')", [MAX_RESTART_ATTEMPTS])?;
        crate::services::thread_activity::append_activity(db, "blocked", "error", "Original blocker", None)?;
        Ok(())
    }).await.unwrap();

    let statuses = Arc::new(Mutex::new(Vec::new()));
    let activities = Arc::new(Mutex::new(Vec::new()));
    let routes = fixture
        .routes
        .clone()
        .with_thread_events(Arc::new({
            let statuses = statuses.clone();
            move |kind, body| statuses.lock().unwrap().push((kind.to_owned(), body))
        }))
        .with_user_events(Arc::new({
            let activities = activities.clone();
            move |owner, kind, body| {
                activities
                    .lock()
                    .unwrap()
                    .push((owner.to_owned(), kind.to_owned(), body));
            }
        }));
    let stopped = ProcessCancellation::default();
    routes.recover_interrupted_threads(&stopped).await;
    fixture
        .auth
        .with_database(|db| {
            assert_eq!(thread_recovery::list_restart_candidates(db, None)?.len(), 2);
            db.execute(
                "UPDATE agent_control SET halted=0 WHERE user_id='owner'",
                [],
            )?;
            Ok(())
        })
        .await
        .unwrap();
    let cancelled = ProcessCancellation::default();
    cancelled.cancel();
    routes.recover_interrupted_threads(&cancelled).await;
    assert!(statuses.lock().unwrap().is_empty());
    assert!(activities.lock().unwrap().is_empty());

    tokio::join!(
        routes.recover_interrupted_threads(&stopped),
        routes.recover_interrupted_threads(&stopped),
    );
    assert_eq!(fixture.factory.calls.load(Ordering::SeqCst), 0);
    let expected = [
        (
            "blocked",
            "blocked-chat",
            thread_recovery::BLOCKED_ATTEMPTS_EXHAUSTED,
        ),
        (
            "interrupted",
            "session",
            thread_recovery::RESTART_ATTEMPTS_EXHAUSTED,
        ),
    ];
    fixture.auth.with_database(move |db| {
        for (thread, _, expected_error) in expected {
            let (status, error): (String, String) = db.query_row(
                "SELECT status,error FROM agent_threads WHERE id=?1", [thread],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            assert_eq!(status, "error");
            assert_eq!(error, expected_error);
            let recovery = thread_recovery::get_recovery(db, thread)?;
            if thread == "blocked" {
                let retired = recovery.expect("paired stop retains the retired handle");
                assert!(!retired.pending);
                assert_eq!(retired.stale_provider_session_id.as_deref(), Some("retired"));
                assert_eq!(retired.attempts, MAX_RESTART_ATTEMPTS);
            } else {
                assert!(recovery.is_none());
            }
            let count: i64 = db.query_row(
                "SELECT count(*) FROM agent_thread_activities WHERE thread_id=?1 AND kind='error' AND summary=?2",
                rusqlite::params![thread, expected_error], |row| row.get(0),
            )?;
            assert_eq!(count, 1);
        }
        let blocker_count = db.query_row(
            "SELECT count(*) FROM agent_thread_activities WHERE thread_id='blocked' AND summary='Original blocker'",
            [], |row| row.get::<_, i64>(0),
        )?;
        assert_eq!(blocker_count, 1);
        assert!(thread_recovery::list_restart_candidates(db, None)?.is_empty());
        Ok(())
    }).await.unwrap();
    {
        let statuses = statuses.lock().unwrap();
        let activities = activities.lock().unwrap();
        assert_eq!(statuses.len(), 2);
        assert_eq!(activities.len(), 2);
        for (thread, session, error) in expected {
            assert!(statuses.iter().any(|(kind, body)| kind == "thread.status"
                && body["threadId"] == thread
                && body["status"] == "error"
                && body["error"] == error));
            assert!(activities.iter().any(|(owner, kind, body)| owner == "owner"
                && kind == "thread.activity"
                && body["threadId"] == thread
                && body["event"]
                    == json!({"type":"session.error","sessionId":session,"error":error})
                && body["activity"]["summary"] == error));
        }
    }
    fixture.finish().await;
}

#[tokio::test]
async fn paired_recovery_waits_for_the_original_session_and_rechecks_its_record() {
    assert_paired_recovery("interrupted", Some("previous"), PairedRecoveryEnd::Completed).await;
}

#[tokio::test]
async fn paired_recovery_stops_the_retired_handle_for_an_imported_interruption() {
    assert_paired_recovery("interrupted", None, PairedRecoveryEnd::Completed).await;
}

#[tokio::test]
async fn paired_recovery_stops_the_retired_handle_for_imported_blocked_work() {
    assert_paired_recovery("blocked", None, PairedRecoveryEnd::Disconnected).await;
}

#[tokio::test]
async fn paired_recovery_queues_a_new_guard_block_at_the_current_attempt_limit() {
    for send_event in [false, true] {
        assert_paired_recovery(
            "interrupted",
            None,
            PairedRecoveryEnd::GuardBlocked { send_event },
        )
        .await;
    }
}

#[derive(Clone, Copy)]
enum PairedRecoveryEnd {
    Completed,
    Disconnected,
    GuardBlocked { send_event: bool },
}

async fn assert_paired_recovery(
    status: &'static str,
    initial_session: Option<&'static str>,
    end: PairedRecoveryEnd,
) {
    use crate::{
        providers::paired_mcp::Grants,
        runtime::node_ws::ComposedNodes,
        services::{
            node_permissions::{NodeHello, NodePermissionsService},
            node_state_manager::NodePlatform,
        },
        ws::{WsHub, WsHubConfig},
        ws_user_authority::WsUserAuthority,
    };
    use futures_util::SinkExt;
    use tokio_tungstenite::{
        WebSocketStream,
        tungstenite::{Message, protocol::Role},
    };

    const WAIT: Duration = Duration::from_secs(8);
    type Device = WebSocketStream<tokio::io::DuplexStream>;

    async fn receive(device: &mut Device, kind: &str) -> Value {
        tokio::time::timeout(WAIT, async {
            loop {
                let Message::Text(frame) = device.next().await.unwrap().unwrap() else {
                    continue;
                };
                let frame: Value = serde_json::from_str(&frame).unwrap();
                assert_ne!(frame["type"], "error", "{frame}");
                if frame["type"] == kind {
                    return frame["payload"].clone();
                }
            }
        })
        .await
        .unwrap_or_else(|_| panic!("paired node did not receive {kind}"))
    }

    async fn send(device: &mut Device, frame: Value) {
        device
            .send(Message::Text(frame.to_string().into()))
            .await
            .unwrap();
    }

    async fn stop_request(device: &mut Device, previous_session: &str) -> Value {
        let stop = receive(device, "provider.op-request").await;
        assert_eq!(stop["op"], "stop-session");
        assert_eq!(stop["sessionId"], previous_session);
        stop["requestId"].clone()
    }

    fn recover(routes: &ChatRoutes) -> tokio::task::JoinHandle<Response> {
        let routes = routes.clone();
        tokio::spawn(async move {
            admit_thread_turn(
                routes,
                AuthUser {
                    id: "owner".into(),
                    username: "owner".into(),
                },
                "thread".into(),
                ThreadAction::Resume,
                json!({}),
                Some(RestartAdmission {
                    session_id: "session",
                    stopped: &ProcessCancellation::default(),
                }),
                None,
            )
            .await
        })
    }

    async fn assert_queued(
        auth: &AuthState,
        status: &str,
        live_session: Option<&str>,
        expected_attempts: i64,
        stale_session: &str,
    ) {
        let (thread, entry, activities) = auth
            .with_database(|db| {
                let thread = crate::routes::threads::select_thread(db, "thread")?.unwrap();
                let entry =
                    thread_recovery::pending_owned_recovery(db, "thread", "owner", "session")?
                        .unwrap();
                let candidates = thread_recovery::list_restart_candidates(db, None)?;
                assert_eq!(candidates.len(), 1);
                assert_eq!(candidates[0].thread_id, "thread");
                assert_eq!(candidates[0].session_id, "session");
                assert_eq!(candidates[0].owner.id, "owner");
                assert_eq!(candidates[0].attempts, entry.attempts);
                let activities: i64 = db.query_row(
                    "SELECT count(*) FROM agent_thread_activities WHERE thread_id = 'thread'",
                    [],
                    |row| row.get(0),
                )?;
                Ok((thread, entry, activities))
            })
            .await
            .unwrap();
        assert_eq!(thread["status"], status);
        assert_eq!(thread["executionNodeId"], "device");
        assert_eq!(thread["providerSessionId"], json!(live_session));
        assert_eq!(entry.stale_provider_session_id.as_deref(), Some(stale_session));
        assert_eq!(entry.attempts, expected_attempts);
        assert_eq!(activities, 0);
    }

    let fixture = Fixture::new(false, 1, ChatLimits::default()).await;
    let credential = fixture.auth.with_database(move |db| {
        let permissions = NodePermissionsService::new(Some(db));
        let credential = permissions.enroll_node(
            &NodeHello { id: "device".into(), name: Some("Paired Device".into()), platform: Some("linux".into()), role: Some("remote".into()) },
            "owner",
            u64::MAX,
        )?.unwrap();
        permissions.update_permissions("device", json!({"agent":true}).as_object().unwrap(), None);
        db.execute_batch(
            "INSERT INTO projects (id,user_id,title,root_path,node_id,created_at,last_active_at,status)
             VALUES ('paired-project','owner','Work','/remote/work','device','now','now','active');",
        )?;
        db.execute(
            "INSERT INTO agent_threads (id,user_id,session_id,title,provider_id,status,working_directory,
                                        execution_node_id,provider_session_id,created_at,updated_at)
             VALUES ('thread','owner','session','Recover work','codex',?1,'/remote/work',
                     'device',?2,'now','now')",
            rusqlite::params![status, initial_session],
        )?;
        db.execute(
            "INSERT INTO thread_recovery (thread_id,pending,attempts,stale_provider_session_id)
             VALUES ('thread',1,1,'previous')",
            [],
        )?;
        db.execute(
            "UPDATE sessions SET project_id='paired-project', project_path='/remote/work', metadata=?1
              WHERE id='session'",
            [json!({"chat":{"nodeId":"device"}}).to_string()],
        )?;
        Ok(credential)
    }).await.unwrap();
    let hub = Arc::new(WsHub::new(WsHubConfig {
        nodes: Some(Arc::new(ComposedNodes::new(
            fixture.auth.worker(),
            tokio::runtime::Handle::current(),
            "fixture",
            NodePlatform::Linux,
        ))),
        session_authority: Some(Arc::new(WsUserAuthority::new(fixture.auth.worker(), WAIT))),
        ..Default::default()
    }));
    let mut routes = fixture
        .routes
        .clone()
        .with_ws_hub(Arc::new(Mutex::new(Some(hub.clone()))));
    routes.paired_mcp = Some(Grants::from_public_url("https://gateway.example").unwrap());
    let (server, client) = tokio::io::duplex(8192);
    let connection =
        tokio::spawn(async move { hub.serve_upgraded(server, Some(credential)).await });
    let mut device = WebSocketStream::from_raw_socket(client, Role::Client, None).await;
    assert_eq!(
        receive(&mut device, "session.created").await["authenticated"],
        true
    );
    send(
        &mut device,
        json!({"type":"node.hello","payload":{
            "id":"device","name":"Paired Device","platform":"linux","role":"remote",
            "capabilities":{"surfaces":["filesystem"],"providers":["codex"]}
        }}),
    )
    .await;
    send(
        &mut device,
        json!({"type":"fs.register-node","payload":{
            "id":"device","name":"Paired Device","platform":"linux","providers":["codex"],
            "confirmRegistration":true
        }}),
    )
    .await;
    assert_eq!(receive(&mut device, "node.registration").await["ok"], true);

    let attempt = recover(&routes);
    let request_id = stop_request(&mut device, "previous").await;
    assert_queued(&fixture.auth, status, initial_session, 1, "previous").await;
    send(
        &mut device,
        json!({"type":"provider.op-response","payload":{
            "requestId":request_id,"error":"Worker refused to stop"
        }}),
    )
    .await;
    let result = tokio::time::timeout(WAIT, attempt).await.unwrap().unwrap();
    assert_eq!(result.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_queued(&fixture.auth, status, initial_session, 1, "previous").await;

    let attempt = recover(&routes);
    let request_id = stop_request(&mut device, "previous").await;
    let rebound_session = initial_session.map(|_| "rebound");
    fixture.auth.with_database(move |db| {
        db.execute(
            "UPDATE agent_threads SET provider_session_id=?1 WHERE id='thread'",
            [rebound_session],
        )?;
        db.execute(
            "UPDATE thread_recovery SET stale_provider_session_id='rebound', attempts=2 WHERE thread_id='thread'",
            [],
        )?;
        Ok(())
    }).await.unwrap();
    send(
        &mut device,
        json!({"type":"provider.op-response","payload":{
            "requestId":request_id,"result":{"stopped":true}
        }}),
    )
    .await;
    let result = tokio::time::timeout(WAIT, attempt).await.unwrap().unwrap();
    assert_eq!(result.status(), StatusCode::CONFLICT);
    assert_queued(&fixture.auth, status, rebound_session, 2, "rebound").await;

    let attempt = recover(&routes);
    let request_id = stop_request(&mut device, "rebound").await;
    fixture
        .auth
        .with_database(|db| {
            db.execute(
                "UPDATE agent_threads SET working_directory='/remote/work/new-scope' WHERE id='thread'",
                [],
            )?;
            Ok(())
        })
        .await
        .unwrap();
    send(
        &mut device,
        json!({"type":"provider.op-response","payload":{
            "requestId":request_id,"result":{"stopped":true}
        }}),
    )
    .await;
    let result = tokio::time::timeout(WAIT, attempt).await.unwrap().unwrap();
    assert_eq!(result.status(), StatusCode::CONFLICT);
    assert_queued(&fixture.auth, status, rebound_session, 2, "rebound").await;

    let attempt = recover(&routes);
    let request_id = stop_request(&mut device, "rebound").await;
    send(
        &mut device,
        json!({"type":"provider.op-response","payload":{
            "requestId":request_id,"result":{"stopped":false}
        }}),
    )
    .await;
    let start = receive(&mut device, "provider.op-request").await;
    assert_eq!(start["op"], "start-session");
    assert_ne!(start["sessionId"], "rebound");
    assert_eq!(start["workingDirectory"], "/remote/work/new-scope");
    send(
        &mut device,
        json!({"type":"provider.op-response","payload":{
            "requestId":start["requestId"],"result":{"ok":true}
        }}),
    )
    .await;
    let turn = receive(&mut device, "provider.op-request").await;
    assert_eq!(turn["op"], "send-turn");
    assert_eq!(turn["sessionId"], start["sessionId"]);
    let prompt = turn["message"].as_str().unwrap();
    if status == "blocked" {
        assert!(prompt.starts_with("The execution guard stopped the previous turn."));
        assert!(prompt.contains("thread activity log"));
        assert!(prompt.contains("Do not repeat the same failed tool call."));
    } else {
        assert_eq!(prompt, RECOVERY_PROMPT);
    }
    let claimed = fixture
        .auth
        .with_database(|db| {
            let entry = thread_recovery::get_recovery(db, "thread")?.expect("claimed retry");
            assert_eq!(entry.attempts, MAX_RESTART_ATTEMPTS);
            assert!(!entry.pending);
            assert_eq!(entry.stale_provider_session_id.as_deref(), Some("rebound"));
            assert!(thread_recovery::list_restart_candidates(db, None)?.is_empty());
            Ok(entry)
        })
        .await
        .unwrap();
    let steer = admit_thread_turn(
        routes.clone(),
        AuthUser {
            id: "owner".into(),
            username: "owner".into(),
        },
        "thread".into(),
        ThreadAction::Steer,
        json!({"message":"Keep the partial result"}),
        None,
        None,
    )
    .await;
    assert_eq!(steer.status(), StatusCode::OK);
    send(
        &mut device,
        json!({"type":"provider.op-response","payload":{
            "requestId":turn["requestId"],"result":{"completed":true}
        }}),
    )
    .await;
    let steered = receive(&mut device, "provider.op-request").await;
    assert_eq!(steered["op"], "send-turn");
    assert_eq!(steered["sessionId"], start["sessionId"]);
    assert_eq!(steered["message"], "Keep the partial result");
    let session = steered["sessionId"].as_str().unwrap().to_owned();
    let running_session = session.clone();
    fixture
        .auth
        .with_database(move |db| {
            assert_eq!(thread_recovery::get_recovery(db, "thread")?, Some(claimed));
            // Simulate startup from the in-flight database. The live fixture
            // can still test terminal cleanup when the provider operation ends.
            let mut restarted = rusqlite::Connection::open_in_memory()?;
            rusqlite::backup::Backup::new(db, &mut restarted)?.run_to_completion(
                64,
                Duration::ZERO,
                None,
            )?;
            let queued = thread_recovery::queue_restart_recovery(&mut restarted, "restart")?;
            assert_eq!(queued, ["thread"]);
            let pending =
                thread_recovery::pending_owned_recovery(&restarted, "thread", "owner", "session")?
                    .expect("queued after restart");
            let thread = crate::routes::threads::select_thread(&restarted, "thread")?.unwrap();
            assert_eq!(thread["status"], "interrupted");
            assert_eq!(thread["executionNodeId"], "device");
            assert_eq!(thread["providerSessionId"], running_session);
            assert_eq!(
                pending.stale_provider_session_id.as_deref(),
                Some(running_session.as_str())
            );
            assert_eq!(pending.attempts, MAX_RESTART_ATTEMPTS);
            Ok(())
        })
        .await
        .unwrap();
    const BLOCKER: &str = "Execution blocked: the same tool error persisted";
    let (expected_code, expected_status) = match end {
        PairedRecoveryEnd::Disconnected => {
            device.close(None).await.unwrap();
            (StatusCode::SERVICE_UNAVAILABLE, "error")
        }
        PairedRecoveryEnd::Completed => {
            send(
                &mut device,
                json!({"type":"provider.op-response","payload":{
                    "requestId":steered["requestId"],"result":{"completed":true,"text":"Recovered"}
                }}),
            )
            .await;
            (StatusCode::OK, "completed")
        }
        PairedRecoveryEnd::GuardBlocked { send_event } => {
            if send_event {
                send(
                    &mut device,
                    json!({"type":"provider.event","payload":{
                        "sessionId":session,
                        "event":{"type":"session.error","sessionId":session,"error":BLOCKER}
                    }}),
                )
                .await;
            }
            send(
                &mut device,
                json!({"type":"provider.op-response","payload":{
                    "requestId":steered["requestId"],"error":BLOCKER
                }}),
            )
            .await;
            (StatusCode::BAD_GATEWAY, "blocked")
        }
    };
    let result = tokio::time::timeout(WAIT, attempt).await.unwrap().unwrap();
    assert_eq!(result.status(), expected_code);
    fixture
        .auth
        .with_database(move |db| {
            let thread = crate::routes::threads::select_thread(db, "thread")?.unwrap();
            assert_eq!(thread["status"], expected_status);
            if expected_status == "blocked" {
                assert!(thread["providerSessionId"].is_null());
                assert_eq!(thread["executionNodeId"], "device");
                assert_eq!(thread["error"], BLOCKER);
                let pending = thread_recovery::pending_owned_recovery(db, "thread", "owner", "session")?
                    .expect("paired guard block queued for recovery");
                assert_eq!(pending.stale_provider_session_id.as_deref(), Some(session.as_str()));
                assert_eq!(pending.attempts, MAX_RESTART_ATTEMPTS);
                let activities: i64 = db.query_row(
                    "SELECT count(*) FROM agent_thread_activities
                      WHERE thread_id = 'thread' AND kind = 'error' AND summary = ?1",
                    [BLOCKER],
                    |row| row.get(0),
                )?;
                assert_eq!(activities, 1);
            } else {
                assert_eq!(thread["providerSessionId"], session);
                assert!(thread_recovery::get_recovery(db, "thread")?.is_none());
            }
            Ok(())
        })
        .await
        .unwrap();
    if !matches!(end, PairedRecoveryEnd::Disconnected) {
        device.close(None).await.unwrap();
    }
    tokio::time::timeout(WAIT, connection)
        .await
        .expect("paired node did not disconnect")
        .expect("paired socket task panicked")
        .expect("paired socket did not close cleanly");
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
            routed_backend: None,
            routed_label: None,
            persona: Default::default(),
            handoff: None,
            runtime_mode: None,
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
        select_remote_node_for_provider(&nodes, "/remote/project", "codex", Some("mac-a")),
        None
    );
    assert_eq!(
        select_remote_node_for_provider(&nodes, r"C:\work\project", "codex", Some("linux-a")),
        None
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
        sink(event).await.expect("oversized tool frame should be bounded and persisted");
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
