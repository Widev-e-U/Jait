use super::*;
use crate::services::thread_recovery;
use axum::{
    Json, Router,
    http::{HeaderMap, StatusCode, Uri, header},
};
use std::num::NonZeroU16;
use tokio::{
    net::TcpListener,
    sync::{mpsc, oneshot},
    task::JoinHandle,
    time::timeout,
};

struct ModelRequest {
    path: String,
    authorization: Option<String>,
    body: Value,
    reply: oneshot::Sender<(StatusCode, Value)>,
}

impl ModelRequest {
    fn complete(self, content: &str) {
        self.reply
            .send((
                StatusCode::OK,
                json!({"choices": [{"message": {"content": content}}]}),
            ))
            .unwrap();
    }
}

struct Fixture {
    service: Arc<PersonaSelfCheck>,
    owner: String,
    base: String,
    requests: mpsc::Receiver<ModelRequest>,
    launched_prompts: mpsc::UnboundedReceiver<String>,
    server: JoinHandle<()>,
}

impl Fixture {
    async fn start(system_one: bool) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let (send, requests) = mpsc::channel(4);
        let router = Router::new().fallback(
            move |uri: Uri, headers: HeaderMap, Json(body): Json<Value>| {
                let send = send.clone();
                async move {
                    let (reply, response) = oneshot::channel();
                    let request = ModelRequest {
                        path: uri.path().to_owned(),
                        authorization: headers
                            .get(header::AUTHORIZATION)
                            .and_then(|header| header.to_str().ok())
                            .map(str::to_owned),
                        body,
                        reply,
                    };
                    if send.send(request).await.is_err() {
                        return (StatusCode::INTERNAL_SERVER_ERROR, Json(Value::Null));
                    }
                    let (status, data) = response
                        .await
                        .unwrap_or((StatusCode::INTERNAL_SERVER_ERROR, Value::Null));
                    (status, Json(data))
                }
            },
        );
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let db = Connection::open_in_memory().unwrap();
        crate::db::migrate_database(&db).unwrap();
        let owner = UserService::new(&db)
            .create_user_with_hash("owner", "fixture-password-hash")
            .unwrap()
            .id;
        let settings = json!({
            "SYSTEM_ONE_BASE_URL": if system_one { format!("{base}/decision") } else { String::new() },
            "OPENAI_BASE_URL": format!("{base}/original/v1"),
            "OPENAI_API_KEY": "original-key",
        });
        db.execute(
            "UPDATE user_settings SET api_keys=?1, selected_model='chat-selection' WHERE user_id=?2",
            params![settings.to_string(), owner],
        )
        .unwrap();
        let profile = json!({
            "name": "James",
            "providerId": "jait",
            "model": "original-model",
            "persona": "Review the original calendar.",
        });
        db.execute(
            "INSERT INTO persona_agents (id,user_id,data,updated_at) VALUES ('james',?1,?2,?3)",
            params![owner, profile.to_string(), "2026-01-01T00:00:00Z"],
        )
        .unwrap();
        let worker = DatabaseWorker::new(db, NonZeroU16::new(4).unwrap()).unwrap();
        let (launch, launched_prompts) = mpsc::unbounded_channel();
        let service = PersonaSelfCheck::new(worker).with_starter(Arc::new(move |check| {
            let _ = launch.send(check.prompt());
            Box::pin(async { Ok(()) })
        }));
        Self {
            service: Arc::new(service),
            owner,
            base,
            requests,
            launched_prompts,
            server,
        }
    }

    fn sweep(&self) -> JoinHandle<()> {
        let service = self.service.clone();
        tokio::spawn(async move { service.sweep().await })
    }

    async fn next_request(&mut self) -> ModelRequest {
        timeout(Duration::from_secs(5), self.requests.recv())
            .await
            .expect("expected a self-check decision request")
            .unwrap()
    }

    async fn threads(&self) -> Vec<(String, String, String)> {
        self.service
            .db
            .run(|db| {
                let mut stmt =
                    db.prepare("SELECT user_id,model,runtime_mode FROM agent_threads")?;
                Ok(stmt
                    .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
                    .collect::<rusqlite::Result<Vec<_>>>()?)
            })
            .await
            .unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.server.abort();
    }
}

async fn finish(sweep: JoinHandle<()>) {
    timeout(Duration::from_secs(5), sweep)
        .await
        .expect("self-check sweep did not settle")
        .unwrap();
}

#[tokio::test]
async fn failed_system_one_uses_the_refreshed_owned_model_and_evidence() {
    let mut fixture = Fixture::start(true).await;
    let sweep = fixture.sweep();
    let decision = fixture.next_request().await;
    assert_eq!(decision.path, "/decision/chat/completions");
    let owner = fixture.owner.clone();
    let settings = json!({
        "OPENAI_BASE_URL": format!("{}/current/v1", fixture.base),
        "OPENAI_API_KEY": "current-key",
    });
    fixture
        .service
        .db
        .run_mut(move |db| {
            let tx = db.transaction()?;
            tx.execute(
                "UPDATE user_settings SET api_keys=?1 WHERE user_id=?2",
                params![settings.to_string(), owner],
            )?;
            tx.execute(
                "UPDATE persona_agents SET data=json_set(data,'$.model','current-model','$.persona','Review the current calendar.'),
                 updated_at='2026-01-02T00:00:00Z' WHERE id='james' AND user_id=?1",
                [&owner],
            )?;
            tx.commit()?;
            Ok(())
        })
        .await
        .unwrap();
    decision
        .reply
        .send((StatusCode::BAD_GATEWAY, Value::Null))
        .unwrap();

    let fallback = fixture.next_request().await;
    assert_eq!(fallback.path, "/current/v1/chat/completions");
    assert_eq!(
        fallback.authorization.as_deref(),
        Some("Bearer current-key")
    );
    assert_eq!(fallback.body["model"], "current-model");
    assert_eq!(fallback.body["stream"], false);
    assert!(fallback.body.get("tools").is_none());
    let evidence = fallback.body["messages"][1]["content"].as_str().unwrap();
    assert!(evidence.contains("Review the current calendar."));
    assert!(!evidence.contains("Review the original calendar."));
    fallback.complete(" Update\n");
    finish(sweep).await;
    assert_eq!(
        fixture.threads().await,
        vec![(
            fixture.owner.clone(),
            "current-model".into(),
            "supervised".into()
        )]
    );
}

#[tokio::test]
async fn both_decision_models_and_the_supervised_turn_get_bounded_masked_evidence() {
    let mut fixture = Fixture::start(true).await;
    let owner = fixture.owner.clone();
    fixture.service.db.run(move |db| {
        let chat = SessionService::new(db).create(CreateSession {
            user_id: Some(owner.clone()),
            ..Default::default()
        })?;
        let persona = format!("Review the calendar.{}", "\u{1}".repeat(5_000));
        db.execute(
            "UPDATE persona_agents SET data=json_set(data,'$.chatSessionId',?2,'$.persona',?3)
             WHERE id='james' AND user_id=?1",
            params![owner, chat.id, persona],
        )?;
        db.execute(
            "INSERT INTO agent_threads (id,user_id,session_id,persona_agent_id,title,provider_id,status,error,created_at,updated_at)
             VALUES ('finished-check',?1,?2,'james','Earlier calendar review','jait','error',?3,?4,?4)",
            params![owner, chat.id, "Calendar failed: token=fixture-thread-private", "2026-01-03T00:00:00Z"],
        )?;
        let excerpt = format!("Calendar password=fixture-chat-private {}", "🗓".repeat(300));
        for index in 0..8 {
            let role = if index % 2 == 0 { "user" } else { "assistant" };
            db.execute(
                "INSERT INTO messages (id,session_id,role,content,created_at) VALUES (?1,?2,?3,?4,?5)",
                params![format!("message-{index}"), chat.id, role, excerpt, "2026-01-04T00:00:00Z"],
            )?;
        }
        Ok(())
    }).await.unwrap();

    let sweep = fixture.sweep();
    let decision = fixture.next_request().await;
    assert_eq!(decision.path, "/decision/chat/completions");
    let request = decision.body["messages"][1]["content"].as_str().unwrap();
    let (state, _) = request.split_once("\n\nQuestions:\n").unwrap();
    assert!(state.encode_utf16().count() <= 24_000);
    let (_, evidence) = state.split_once('\n').unwrap();
    let parsed: Value = serde_json::from_str(evidence).unwrap();
    assert!(
        parsed["profile"]["instructions"]
            .as_str()
            .unwrap()
            .starts_with("Review the calendar.")
    );
    assert_eq!(
        parsed["recentThreads"][0]["error"],
        "Calendar failed: token=[redacted]"
    );
    let messages = parsed["directChat"].as_array().unwrap();
    assert_eq!(messages.len(), 8);
    for message in messages {
        assert!(
            message["content"]
                .as_str()
                .unwrap()
                .starts_with("Calendar password=[redacted] 🗓")
        );
    }
    assert!(!state.contains("fixture-chat-private") && !state.contains("fixture-thread-private"));
    decision.complete("invalid decision");

    let fallback = fixture.next_request().await;
    assert_eq!(fallback.path, "/original/v1/chat/completions");
    let state = fallback.body["messages"][1]["content"].as_str().unwrap();
    let expected = parsed.to_string();
    assert_eq!(state.split_once('\n').unwrap().1, expected);
    fallback.complete("update");
    finish(sweep).await;
    let prompt = fixture.launched_prompts.try_recv().unwrap();
    assert_eq!(prompt.split_once("\n\n").unwrap().1, expected);
}

#[tokio::test]
async fn an_edit_hidden_by_masking_invalidates_the_decision() {
    let mut fixture = Fixture::start(false).await;
    let owner = fixture.owner.clone();
    fixture.service.db.run(move |db| {
        let chat = SessionService::new(db).create(CreateSession {
            user_id: Some(owner.clone()),
            ..Default::default()
        })?;
        db.execute(
            "UPDATE persona_agents SET data=json_set(data,'$.chatSessionId',?2) WHERE id='james' AND user_id=?1",
            params![owner, chat.id],
        )?;
        db.execute(
            "INSERT INTO messages (id,session_id,role,content,created_at)
             VALUES ('editable-message',?1,'user','Calendar password=fixture-previous','2026-01-04T00:00:00Z')",
            [&chat.id],
        )?;
        Ok(())
    }).await.unwrap();

    let sweep = fixture.sweep();
    let fallback = fixture.next_request().await;
    let state = fallback.body["messages"][1]["content"].as_str().unwrap();
    assert!(state.contains("Calendar password=[redacted]"));
    fixture.service.db.run(|db| {
        db.execute(
            "UPDATE messages SET content='Calendar password=fixture-current' WHERE id='editable-message'",
            [],
        )?;
        Ok(())
    }).await.unwrap();
    fallback.complete("update");
    finish(sweep).await;
    assert!(fixture.launched_prompts.try_recv().is_err());
    assert!(fixture.threads().await.is_empty());
}

#[tokio::test]
async fn valid_system_one_idle_skips_the_assigned_model() {
    let mut fixture = Fixture::start(true).await;
    let sweep = fixture.sweep();
    let decision = fixture.next_request().await;
    assert_eq!(decision.path, "/decision/chat/completions");
    decision.complete(r#"{"answers":{"next":{"type":"choice","choice":"idle","confidence":1}}}"#);
    finish(sweep).await;
    assert!(fixture.requests.try_recv().is_err());
    assert!(fixture.threads().await.is_empty());
}

#[tokio::test]
async fn halt_cancels_the_in_flight_assigned_model_request() {
    let mut fixture = Fixture::start(false).await;
    let sweep = fixture.sweep();
    let fallback = fixture.next_request().await;
    assert_eq!(fallback.path, "/original/v1/chat/completions");
    assert_eq!(fixture.service.halt(&fixture.owner), 1);
    // Keep the mock response pending while the sweep settles.
    finish(sweep).await;
    drop(fallback);
    assert!(fixture.threads().await.is_empty());
}

#[tokio::test]
async fn pausing_the_profile_before_fallback_withholds_the_request() {
    let mut fixture = Fixture::start(true).await;
    let sweep = fixture.sweep();
    let decision = fixture.next_request().await;
    let owner = fixture.owner.clone();
    fixture
        .service
        .db
        .run(move |db| {
            db.execute(
                "UPDATE persona_agents SET data=json_set(data,'$.paused',json('true')) WHERE id='james' AND user_id=?1",
                [&owner],
            )?;
            Ok(())
        })
        .await
        .unwrap();
    decision.complete("invalid decision");
    finish(sweep).await;
    assert!(fixture.requests.try_recv().is_err());
    assert!(fixture.threads().await.is_empty());
}

const PROFILE_FIXTURE_TIME: &str = "2026-01-03T00:00:00.000Z";

fn profile_database() -> (Connection, String, String) {
    let db = Connection::open_in_memory().unwrap();
    crate::db::migrate_database(&db).unwrap();
    let users = UserService::new(&db);
    let owner = users
        .create_user_with_hash("owner", "fixture-password-hash")
        .unwrap()
        .id;
    let other = users
        .create_user_with_hash("other", "fixture-password-hash")
        .unwrap()
        .id;
    let profile = json!({
        "id":"james", "name":"James", "avatar":"J", "persona":"Review the calendar.",
        "providerId":"jait", "model":"fixture-model", "paused":false,
        "repositoryIds":[], "skillIds":[], "allowedTools":[],
        "schedule":{"kind":"adaptive","rules":"Check the calendar."},
        "notificationChannels":[], "notificationEvents":[],
    });
    db.execute(
        "INSERT INTO persona_agents (id,user_id,data,updated_at) VALUES ('james',?1,?2,?3)",
        params![owner, profile.to_string(), PROFILE_FIXTURE_TIME],
    )
    .unwrap();
    (db, owner, other)
}

#[test]
fn a_claimed_recovery_keeps_its_agent_busy_until_the_thread_finishes() {
    let (mut db, owner, _) = profile_database();
    let now = parse_iso(PROFILE_FIXTURE_TIME).unwrap();
    let ready = |db: &Connection| {
        build_snapshot(db, &owner, "james", now, DEFAULT_INTERVAL_MS as i64, None)
            .unwrap()
            .is_some()
    };
    db.execute(
        "INSERT INTO agent_threads (id,user_id,persona_agent_id,title,provider_id,status,created_at,updated_at)
         VALUES ('previous',?1,'james','Previous work','jait','interrupted',?2,?2)",
        params![owner, PROFILE_FIXTURE_TIME],
    )
    .unwrap();
    db.execute(
        "INSERT INTO team_room_deliveries (id,room_id,message_id,agent_id,session_id,status)
         VALUES ('delivery','room','message','james','previous','queued')",
        [],
    )
    .unwrap();
    assert!(!ready(&db), "a queued delivery keeps the agent busy");
    db.execute(
        "UPDATE team_room_deliveries SET status = 'blocked' WHERE id = 'delivery'",
        [],
    )
    .unwrap();
    assert!(ready(&db), "the stopped thread left a historical delivery");

    thread_recovery::mark_running(&db, "previous", "provider-session", PROFILE_FIXTURE_TIME)
        .unwrap();
    assert!(!ready(&db), "the thread is running");
    assert_eq!(
        thread_recovery::queue_restart_recovery(&mut db, PROFILE_FIXTURE_TIME).unwrap(),
        ["previous"]
    );
    assert!(!ready(&db), "recovery is queued");
    assert!(thread_recovery::claim_recovery(&db, "previous").unwrap());
    assert!(
        !ready(&db),
        "recovery was claimed before the provider started"
    );

    assert_eq!(
        thread_recovery::queue_restart_recovery(&mut db, PROFILE_FIXTURE_TIME).unwrap(),
        ["previous"]
    );
    assert!(thread_recovery::claim_recovery(&db, "previous").unwrap());
    assert!(thread_recovery::mark_completed(&db, "previous", PROFILE_FIXTURE_TIME).unwrap());
    assert!(ready(&db), "completion cleared the recovery record");
}

#[test]
fn a_saved_agent_can_check_while_another_owner_or_persona_recovers() {
    let (db, owner, other) = profile_database();
    db.execute(
        "INSERT INTO agent_threads (id,user_id,persona_agent_id,title,provider_id,status,created_at,updated_at)
         VALUES ('other-owner',?2,'james','Other owner','jait','interrupted',?3,?3),
                ('other-persona',?1,'robin','Other persona','jait','interrupted',?3,?3)",
        params![owner, other, PROFILE_FIXTURE_TIME],
    )
    .unwrap();
    db.execute_batch(
        "INSERT INTO thread_recovery (thread_id,attempts,pending) VALUES
             ('other-owner',1,0), ('other-persona',1,0);
         INSERT INTO team_room_deliveries (id,room_id,message_id,agent_id,session_id,status) VALUES
             ('first-delivery','room','message','james','other-owner','queued'),
             ('second-delivery','room','message','robin','other-persona','running');",
    )
    .unwrap();
    let now = parse_iso(PROFILE_FIXTURE_TIME).unwrap();
    let snapshot = build_snapshot(&db, &owner, "james", now, DEFAULT_INTERVAL_MS as i64, None)
        .unwrap()
        .unwrap();
    assert_eq!(snapshot.user_id, owner);
    assert_eq!(snapshot.agent_id, "james");
}

fn reserve_failure_fixture(db: &Connection, owner: &str) -> SelfCheckLaunch {
    let now = parse_iso(PROFILE_FIXTURE_TIME).unwrap();
    let cooldown_ms = DEFAULT_INTERVAL_MS as i64;
    let snapshot = build_snapshot(db, owner, "james", now, cooldown_ms, None)
        .unwrap()
        .unwrap();
    let (thread_id, session_id) =
        record_self_check_thread(db, &snapshot, PROFILE_FIXTURE_TIME).unwrap();
    SelfCheckLaunch {
        thread_id,
        session_id,
        cancellation: ProcessCancellation::default(),
        choice: SelfCheckChoice::Update,
        snapshot,
        clock: Arc::new(move || now),
        cooldown_ms,
    }
}

#[test]
fn startup_failure_posts_one_masked_owner_reply_and_excludes_it_from_evidence() {
    let (mut db, owner, other) = profile_database();
    let launch = reserve_failure_fixture(&db, &owner);
    let error = format!(
        "api_key=synthetic-fixture-key\r\n\tCould not start `{}`",
        "🗓".repeat(400)
    );
    assert!(
        settle_failed_start(&mut db, &launch, Some(&error), None, PROFILE_FIXTURE_TIME)
            .unwrap()
            .is_some()
    );
    assert!(
        settle_failed_start(&mut db, &launch, Some(&error), None, PROFILE_FIXTURE_TIME)
            .unwrap()
            .is_none()
    );

    let id = format!("{FAILURE_REPLY_PREFIX}{}", launch.thread_id);
    let (session, role, content, persona): (String, String, String, String) = db
        .query_row(
            "SELECT session_id,role,content,persona FROM messages WHERE id=?1",
            [&id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap();
    assert_ne!(session, launch.session_id);
    assert_eq!(role, "assistant");
    let detail = content
        .strip_prefix("My 30-minute self-check failed. The error was `")
        .unwrap()
        .strip_suffix("`.")
        .unwrap();
    assert!(detail.contains("[redacted]"));
    assert!(!detail.contains("synthetic-fixture-key"));
    assert!(!detail.contains(['\r', '\n', '\t', '`']));
    assert_eq!(detail.encode_utf16().count(), 350);
    let persona: Value = serde_json::from_str(&persona).unwrap();
    assert_eq!(persona["id"], "james");
    assert_eq!(persona["sourceThreadId"], launch.thread_id);
    assert!(
        SessionService::new(&db)
            .get(&session, Some(&other))
            .unwrap()
            .is_none()
    );
    assert!(
        !SessionService::new(&db)
            .get(&session, Some(&owner))
            .unwrap()
            .unwrap()
            .shared_with_project
    );
    let registered: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM rust_chat_briefings WHERE session_id=?1 AND message_id=?2",
            params![session, id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(registered, 1);
    db.execute(
        "INSERT INTO messages(id,session_id,role,content,created_at)
         VALUES('ordinary-user-message',?1,'user','Review tomorrow',?2)",
        params![session, PROFILE_FIXTURE_TIME],
    )
    .unwrap();
    let snapshot = build_snapshot(
        &db,
        &owner,
        "james",
        (launch.clock)(),
        launch.cooldown_ms,
        Some(&launch.thread_id),
    )
    .unwrap()
    .unwrap();
    let evidence: Value = serde_json::from_str(&snapshot.state).unwrap();
    let conversation = evidence["directChat"].as_array().unwrap();
    assert_eq!(conversation.len(), 1);
    assert_eq!(conversation[0]["content"], "Review tomorrow");
}

#[test]
fn stopped_or_changed_self_check_does_not_post_a_failure_reply() {
    for pause_profile in [false, true] {
        let (mut db, owner, _) = profile_database();
        let launch = reserve_failure_fixture(&db, &owner);
        if pause_profile {
            db.execute(
                "UPDATE persona_agents SET data=json_set(data,'$.paused',json('true')) WHERE id='james' AND user_id=?1",
                [&owner],
            ).unwrap();
        } else {
            launch.cancellation.cancel();
        }
        assert!(
            settle_failed_start(
                &mut db,
                &launch,
                Some("Start failed"),
                None,
                PROFILE_FIXTURE_TIME
            )
            .unwrap()
            .is_none()
        );
        let (status, error): (String, Option<String>) = db
            .query_row(
                "SELECT status,error FROM agent_threads WHERE id=?1",
                [&launch.thread_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(status, "interrupted");
        assert!(error.is_none());
        let messages: i64 = db
            .query_row("SELECT COUNT(*) FROM messages", [], |row| row.get(0))
            .unwrap();
        assert_eq!(messages, 0);
    }
}

#[test]
fn startup_failure_cannot_post_to_a_shared_profile_chat() {
    let (mut db, owner, _) = profile_database();
    let destination = SessionService::new(&db)
        .create(CreateSession {
            user_id: Some(owner.clone()),
            project_id: None,
            project_path: None,
            name: Some("Shared chat".into()),
            metadata: Some(
                [("chatPersonaAgentId".into(), json!("james"))]
                    .into_iter()
                    .collect(),
            ),
        })
        .unwrap();
    db.execute(
        "UPDATE sessions SET shared_with_project=1 WHERE id=?1",
        [&destination.id],
    )
    .unwrap();
    db.execute(
        "UPDATE persona_agents SET data=json_set(data,'$.chatSessionId',?1) WHERE id='james' AND user_id=?2",
        params![destination.id, owner],
    ).unwrap();
    let launch = reserve_failure_fixture(&db, &owner);
    assert!(
        settle_failed_start(
            &mut db,
            &launch,
            Some("Start failed"),
            None,
            PROFILE_FIXTURE_TIME
        )
        .unwrap()
        .is_none()
    );
    let messages: i64 = db
        .query_row("SELECT COUNT(*) FROM messages", [], |row| row.get(0))
        .unwrap();
    assert_eq!(messages, 0);
    let status: String = db
        .query_row(
            "SELECT status FROM agent_threads WHERE id=?1",
            [&launch.thread_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(status, "error");
}
