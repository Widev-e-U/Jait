//! Completion notifications for finished chat turns.
//!
//! The reference (`routes/chat.ts`, after the `done` event) publishes one notification per
//! completed turn: it stores only the identity and read state (`ChatNotificationsService`),
//! sends the full notification to every client of the user as `notification`, and pushes it
//! to the user's phones. Ordinary failures get a fixed message. Cancellations and goal turns
//! get no completion alert. Queued work suppresses successful replies. The read state backs the `root:/chat-notifications`
//! snapshot and `notification.read` on the socket.
//!
//! Use the reply itself unless a direct Agent chat supplies a model summary.
use std::sync::{Arc, Mutex};

use futures_util::future::BoxFuture;
use rusqlite::Connection;
use serde_json::{Value, json};

use crate::ws::WsHub;
use crate::{
    db::worker::DatabaseWorker,
    execution::process_runner::ProcessCancellation,
    services::{
        chat_loops::{ChatLoop, LoopVerificationPause, read_chat_loop},
        chat_notification::{NotificationOptions, generate_chat_notification_detail},
        chat_notifications::ChatNotificationsService,
        jait_llm::{ResolvedJaitLlmConfig, call_jait_llm_completion},
        json_state::SessionStateService,
        mobile_push::MobilePushService,
        sessions::{SessionRecord, SessionService},
    },
};

pub(crate) struct CompletedChatTurn {
    pub owner: String,
    pub session: String,
    pub result: ChatResult,
    pub turn_id: String,
    pub project_id: Option<String>,
    pub project_path: Option<String>,
    pub loop_at_start: Option<ChatLoop>,
}

/// A failed turn cannot supply private text or a model to the summarizer.
pub(crate) enum ChatResult {
    Reply {
        task: String,
        content: String,
        model: Option<ResolvedJaitLlmConfig>,
        profile_selected: bool,
    },
    Failed,
}

/// Called once per completed chat turn. The future settles once the notification decision
/// and its stored state are committed; delivery to phones continues on its own task.
pub(crate) type CompletionSink =
    Arc<dyn Fn(CompletedChatTurn) -> BoxFuture<'static, ()> + Send + Sync>;

fn reply_headline(preview: &str) -> &str {
    if preview.is_empty() {
        return "New reply";
    }
    // Keep the full preview for expanded notifications.
    for (index, _) in preview.match_indices(['.', '?', '!']) {
        if preview[index + 1..].starts_with(' ') {
            return &preview[..=index];
        }
    }
    preview
}

pub(crate) fn chat_notification_link(session: &str, project: Option<&str>) -> String {
    let mut params = url::form_urlencoded::Serializer::new(String::new());
    params.append_pair("sessionId", session);
    if let Some(project) = project.filter(|id| !id.is_empty()) {
        params.append_pair("projectId", project);
    }
    format!("/chat?{}", params.finish())
}

/// Check the same owner, goal and assignment rules for both outcomes.
fn ordinary_chat(
    db: &Connection,
    owner: &str,
    session: &str,
    start: Option<&ChatLoop>,
) -> rusqlite::Result<Option<SessionRecord>> {
    if owner.is_empty() || start.is_some_and(|goal| goal.status == "running") {
        return Ok(None);
    }
    let Some(chat) = SessionService::new(db).get(session, Some(owner))? else {
        return Ok(None);
    };
    if chat.status.as_deref() == Some("deleted") {
        return Ok(None);
    }
    let metadata = chat.metadata.as_deref();
    let Ok(fields) = serde_json::from_str::<Value>(metadata.unwrap_or("{}")) else {
        return Ok(None);
    };
    let current = read_chat_loop(metadata);
    // An unreadable assignment or goal is not evidence that the chat is ordinary.
    if !fields.is_object()
        || !fields["teamWork"].is_null()
        || (!fields["loop"].is_null() && current.is_none())
        || current
            .as_ref()
            .is_some_and(|goal| goal.status == "running")
        || current.as_ref().map(|g| (&g.id, g.revision)) != start.map(|g| (&g.id, g.revision))
        || super::team_chat_mount::has_team_delivery(db, owner, session)?
    {
        return Ok(None);
    }
    Ok(Some(chat))
}

/// Both goal settlement and reply summarization can outlast a subsequent turn.
struct TurnGuard {
    owner: String,
    session: String,
    turn_id: String,
    project_id: Option<String>,
    project_path: Option<String>,
    loop_at_start: Option<ChatLoop>,
}

impl TurnGuard {
    fn current_terminal(&self, db: &Connection) -> rusqlite::Result<Option<i64>> {
        use rusqlite::OptionalExtension;
        let Some(chat) =
            ordinary_chat(db, &self.owner, &self.session, self.loop_at_start.as_ref())?
        else {
            return Ok(None);
        };
        if chat.project_id != self.project_id || chat.project_path != self.project_path {
            return Ok(None);
        }
        // Use the durable request order, including interrupted and in-flight turns.
        db.query_row(
            "SELECT t.terminal_log_id FROM rust_chat_turns t
                WHERE turn_id=?1 AND session_id=?2 AND owner_id=?3
                  AND state='finished' AND terminal_log_id IS NOT NULL
                  AND NOT EXISTS (
                    SELECT 1 FROM rust_chat_turns newer
                    WHERE newer.session_id=t.session_id AND newer.owner_id=t.owner_id
                      AND newer.request_log_id >= t.request_log_id AND newer.turn_id != t.turn_id
                  )
            ",
            rusqlite::params![self.turn_id, self.session, self.owner],
            |row| row.get(0),
        )
        .optional()
    }

    fn eligible_reply(&self, db: &Connection) -> rusqlite::Result<bool> {
        if self.current_terminal(db)?.is_none() {
            return Ok(false);
        }
        use crate::routes::chat_queue::{QUEUE_KEY, is_parked_steer, parse};
        let queue =
            SessionStateService::new(db).get(&self.session, Some(&[QUEUE_KEY.to_owned()]))?;
        Ok(parse(queue.get(QUEUE_KEY)).iter().all(is_parked_steer))
    }

    fn prepare(
        &self,
        db: &Connection,
        profile_selected: bool,
    ) -> rusqlite::Result<Option<(Value, bool)>> {
        let tx = db.unchecked_transaction()?;
        if !self.eligible_reply(&tx)? {
            return Ok(None);
        }
        let summarize = profile_selected
            && super::team_chat_mount::with_service(&tx, |service| {
                service.is_direct_profile_chat(&self.owner, &self.session)
            })?;
        tx.commit()?;
        let session_id = &self.session;
        let replace_id = format!("chat-complete:{session_id}");
        let id = format!("{replace_id}:{}", uuid::Uuid::new_v4());
        let notification = json!({
            "id": id,
            "replaceId": replace_id,
            "kind": "completion",
            "sessionId": session_id,
            "link": chat_notification_link(session_id, self.project_id.as_deref()),
            "body": "",
            "level": "success",
            "includeToast": false,
        });
        Ok(Some((notification, summarize)))
    }

    fn record(&self, db: &Connection, id: &str) -> rusqlite::Result<bool> {
        let tx =
            rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)?;
        if !self.eligible_reply(&tx)? {
            return Ok(false);
        }
        let state = json!({
            "id":id, "sessionId":self.session,
            "replaceId":format!("chat-complete:{}",self.session), "read":false,
        });
        ChatNotificationsService::new(Some(SessionStateService::new(&tx)))
            .set(&self.owner, &state)?;
        tx.commit()?;
        Ok(true)
    }
}

fn record_failure(db: &Connection, turn: &TurnGuard) -> rusqlite::Result<Option<Value>> {
    let tx = rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)?;
    let Some(terminal) = turn.current_terminal(&tx)? else {
        return Ok(None);
    };
    let session = &turn.session;
    // A queued follow-up alone does not supersede an error. Verify the persisted
    // frame without returning its private diagnostic to the notification path.
    let failed: bool = tx.query_row(
        "SELECT EXISTS(
            SELECT 1 FROM session_events WHERE session_id=?1 AND log_id=?2 AND type=?3
            AND CASE WHEN json_valid(payload) THEN json_extract(payload,'$.type')='error' ELSE 0 END
        )",
        rusqlite::params![session, terminal, super::chat_store::STREAM_EVENT_TYPE],
        |row| row.get(0),
    )?;
    if !failed {
        return Ok(None);
    }
    let id = format!("chat-error:{session}:{}", uuid::Uuid::new_v4());
    let replace_id = format!("chat-complete:{session}");
    let state = json!({"id":id,"sessionId":session,"replaceId":replace_id,"read":false});
    ChatNotificationsService::new(Some(SessionStateService::new(&tx))).set(&turn.owner, &state)?;
    tx.commit()?;
    Ok(Some(json!({
        "id":id, "replaceId":replace_id, "sessionId":session,
        "kind":"completion", "level":"error", "includeToast":true,
        "title":"Chat failed", "body":"Open the chat to review the error.",
        "link":chat_notification_link(session,turn.project_id.as_deref()),
    })))
}

/// The production sink: store the read state, tell the user's clients, push to their phones.
pub(crate) fn completion_sink(
    database: DatabaseWorker,
    hub: Arc<Mutex<Option<Arc<WsHub>>>>,
    push: Option<Arc<MobilePushService>>,
) -> CompletionSink {
    Arc::new(move |turn: CompletedChatTurn| -> BoxFuture<'static, ()> {
        let database = database.clone();
        let hub = hub.clone();
        let push = push.clone();
        Box::pin(async move {
            let CompletedChatTurn {
                owner,
                session,
                result,
                turn_id,
                project_id,
                project_path,
                loop_at_start,
            } = turn;
            if loop_at_start
                .as_ref()
                .is_some_and(|state| state.status == "running")
            {
                return;
            }
            let guard = TurnGuard {
                owner: owner.clone(),
                session: session.clone(),
                turn_id,
                project_id,
                project_path,
                loop_at_start,
            };
            let ChatResult::Reply {
                task,
                content,
                model,
                profile_selected,
            } = result
            else {
                if let Ok(Ok(Some(notification))) = tokio::time::timeout(
                    std::time::Duration::from_secs(5),
                    database.run(move |db| Ok(record_failure(db, &guard)?)),
                )
                .await
                {
                    publish_chat(&hub, push, owner, session, notification);
                }
                return;
            };
            let Ok(Ok((guard, Some((mut notification, summarize))))) = tokio::time::timeout(
                std::time::Duration::from_secs(5),
                database.run(move |db| {
                    let prepared = guard.prepare(db, profile_selected)?;
                    Ok((guard, prepared))
                }),
            )
            .await
            else {
                return;
            };
            let preview = reply_preview(&content);
            notification["title"] = json!(reply_headline(&preview));
            if !preview.is_empty() {
                notification["expandedBody"] = json!(preview);
            }
            if summarize && let Some(model) = model {
                let model = &model;
                let session_id = &session;
                let detail = generate_chat_notification_detail(
                    &NotificationOptions {
                        task,
                        response: content,
                        llm: json!(model),
                    },
                    |request| async move {
                        let messages = request
                            .messages
                            .into_iter()
                            .map(|message| {
                                json!({
                                    "role": message.role,
                                    "content": String::from_utf16_lossy(&message.content.0),
                                })
                            })
                            .collect();
                        call_jait_llm_completion(
                            model,
                            messages,
                            Some(request.max_tokens.into()),
                            Some(request.temperature),
                            session_id,
                            &ProcessCancellation::default(),
                        )
                        .await
                    },
                )
                .await;
                if let Some(detail) = detail {
                    notification["title"] = json!(String::from_utf16_lossy(&detail.title.0));
                    notification["body"] = json!("");
                    notification["expandedBody"] = json!(detail.expanded_body);
                }
            }
            let Some(id) = notification["id"].as_str().map(str::to_owned) else {
                return;
            };
            let Ok(Ok(true)) = tokio::time::timeout(
                std::time::Duration::from_secs(5),
                database.run(move |db| Ok(guard.record(db, &id)?)),
            )
            .await
            else {
                return;
            };
            publish_chat(&hub, push, owner, session, notification);
        })
    })
}

fn publish_chat(
    hub: &Mutex<Option<Arc<WsHub>>>,
    push: Option<Arc<MobilePushService>>,
    owner: String,
    session: String,
    notification: Value,
) {
    let hub = hub.lock().ok().and_then(|slot| slot.clone());
    if let Some(hub) = hub {
        hub.broadcast_to_user_session(&owner, &session, "notification", notification.clone());
    }
    if let (Some(push), Value::Object(notification)) = (push, notification) {
        // Best effort, as in the reference.
        tokio::spawn(async move {
            let _ = push.send_saved_chat(&owner, &notification).await;
        });
    }
}

/// A goal-loop notification (`routes/chat.ts:3094` `notifyLoopAttention`).
///
/// The reference sends no completion notification for a goal-loop turn; it sends one of these
/// instead when the loop stops, pauses for verification or its budget, or needs an answer.
/// It reuses the completion `replaceId`, so it replaces that session's last notification.
pub(crate) struct LoopAttention {
    pub owner: String,
    pub session: String,
    pub title: String,
    pub body: String,
    pub verification_pause: Option<LoopVerificationPause>,
}

pub(crate) type LoopAttentionSink = Arc<dyn Fn(LoopAttention) + Send + Sync>;

fn reply_preview(value: &str) -> String {
    let text = clean_preview(value);
    // Only strip affirmative action openings. Keep plans, qualifications and negation.
    static OPENING: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let opening = OPENING.get_or_init(|| {
        regex::Regex::new(concat!(
            r"(?i)^i(?:['’]ve| have)? (?-u:(",
            r"implemented|written|wrote|added|updated|fixed|completed|finished|created|",
            r"built|changed|removed|resolved|tested|verified|drafted|prepared|",
            r"done|started|found|checked|made|deployed|saved|sent|reviewed|",
            r"ran|run|installed|configured|pushed|committed|merged|opened|closed|",
            r"replaced|moved|corrected|refactored|addressed|applied|set up|put together))\b",
        ))
        .unwrap()
    });
    let text = opening.replace(&text, |captures: &regex::Captures<'_>| {
        let verb = &captures[1];
        match verb.to_ascii_lowercase().as_str() {
            "written" => "Wrote".to_owned(),
            "run" if captures[0].eq_ignore_ascii_case("I run") => captures[0].to_owned(),
            "run" => "Ran".to_owned(),
            _ => verb[..1].to_ascii_uppercase() + &verb[1..],
        }
    });
    let mut units = 0;
    for (index, ch) in text.char_indices() {
        units += ch.len_utf16();
        if units > 200 {
            let prefix = &text[..index];
            let end = prefix
                .rfind(' ')
                .filter(|&n| n > 0)
                .unwrap_or_else(|| prefix.char_indices().next_back().unwrap().0);
            return format!("{}…", prefix[..end].trim_end());
        }
    }
    text.into_owned()
}

/// `notificationPreview` from `packages/shared/src/notifications.ts` (line 132).
///
/// Fenced code collapses to ` [code] `, links keep their text, tags and markdown marks go,
/// whitespace collapses, the text is trimmed and the first 200 UTF-16 units are kept.
fn clean_preview(value: &str) -> String {
    static RULES: std::sync::OnceLock<[regex::Regex; 5]> = std::sync::OnceLock::new();
    let rules = RULES.get_or_init(|| {
        [
            regex::Regex::new(r"```[\s\S]*?```").unwrap(),
            regex::Regex::new(r"!?\[([^\]]*)\]\([^)]*\)").unwrap(),
            regex::Regex::new(r"<[^>]*>").unwrap(),
            regex::Regex::new(r"[#*_`~]").unwrap(),
            regex::Regex::new(r"\s+").unwrap(),
        ]
    });
    let mut text = rules[0].replace_all(value, " [code] ").into_owned();
    text = rules[1].replace_all(&text, "$1").into_owned();
    text = rules[2].replace_all(&text, "").into_owned();
    text = rules[3].replace_all(&text, "").into_owned();
    text = rules[4].replace_all(&text, " ").into_owned();
    crate::text::js_trim(&text).to_owned()
}

pub(crate) fn notification_preview(value: &str) -> String {
    let text = clean_preview(value);
    let mut preview = String::new();
    let mut units = 0;
    for character in text.chars() {
        let width = character.len_utf16();
        if units + width > 200 {
            break;
        }
        preview.push(character);
        units += width;
    }
    preview
}

fn record_loop_attention(
    db: &Connection,
    owner: &str,
    state: &Value,
    verification_pause: Option<&LoopVerificationPause>,
) -> rusqlite::Result<Option<Option<String>>> {
    if owner.is_empty() {
        return Ok(None);
    }
    let transaction =
        rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)?;
    let session_id = state["sessionId"].as_str().unwrap_or_default();
    let Some(current) = SessionService::new(&transaction).get(session_id, Some(owner))? else {
        return Ok(None);
    };
    if current.status.as_deref() == Some("deleted")
        || verification_pause.is_some_and(|pause| !pause.matches(current.metadata.as_deref()))
    {
        return Ok(None);
    }
    ChatNotificationsService::new(Some(SessionStateService::new(&transaction)))
        .set(owner, state)?;
    transaction.commit()?;
    Ok(Some(current.project_id))
}

/// Deliver a goal-loop notification the way `publishChatNotification` does: store the read
/// state, publish it to the owner's clients and push it to their phones, all best effort.
pub(crate) fn loop_attention_sink(
    database: DatabaseWorker,
    hub: Arc<Mutex<Option<Arc<WsHub>>>>,
    push: Option<Arc<MobilePushService>>,
) -> LoopAttentionSink {
    Arc::new(move |attention: LoopAttention| {
        let database = database.clone();
        let hub = hub.clone();
        let push = push.clone();
        tokio::spawn(async move {
            let preview = notification_preview(&attention.body);
            // `notificationPreview(body) || "Open the chat to review."`
            let body = if preview.is_empty() {
                "Open the chat to review.".to_owned()
            } else {
                preview
            };
            let owner = attention.owner;
            let session = attention.session;
            let id = format!("chat-loop:{session}:{}", uuid::Uuid::new_v4());
            let replace_id = format!("chat-complete:{session}");
            let state = json!({
                "id": id.clone(),
                "sessionId": session.clone(),
                "replaceId": replace_id.clone(),
                "read": false,
            });
            let store_owner = owner.clone();
            let verification_pause = attention.verification_pause;
            let project = tokio::time::timeout(
                std::time::Duration::from_secs(5),
                database.run(move |db| {
                    Ok(record_loop_attention(
                        db,
                        &store_owner,
                        &state,
                        verification_pause.as_ref(),
                    )?)
                }),
            )
            .await;
            let project = match project {
                Ok(Ok(Some(project))) => project,
                _ => return,
            };
            let notification = json!({
                "id": id,
                "replaceId": replace_id,
                "kind": "attention",
                "sessionId": session,
                "title": attention.title,
                "body": body,
                "link": chat_notification_link(&session, project.as_deref()),
            });
            publish_chat(&hub, push, owner, session, notification);
        });
    })
}

pub(crate) type UserNotificationSink = Arc<dyn Fn(&str, Value) + Send + Sync>;

/// Deliver a persisted user notification to the owner's sockets and phones.
pub(crate) fn user_notification_sink(
    hub: Arc<Mutex<Option<Arc<WsHub>>>>,
    push: Option<Arc<MobilePushService>>,
) -> UserNotificationSink {
    Arc::new(move |owner, notification| {
        if let Some(hub) = hub.lock().ok().and_then(|slot| slot.clone()) {
            hub.broadcast_user_event(
                owner,
                json!({
                    "type": "notification",
                    "sessionId": "",
                    "timestamp": crate::security::protocols::now_iso8601(),
                    "payload": notification,
                }),
            );
        }
        if let (Some(push), Value::Object(notification)) = (push.clone(), notification) {
            let owner = owner.to_owned();
            tokio::spawn(async move {
                let _ = push
                    .send_saved_user_notification(&owner, notification)
                    .await;
            });
        }
    })
}

/// Dismiss a read completion notification on the user's phones (`onChatNotificationRead`).
pub(crate) fn read_sink(push: Arc<MobilePushService>) -> Arc<dyn Fn(String, Value) + Send + Sync> {
    Arc::new(move |user: String, state: Value| {
        let push = push.clone();
        tokio::spawn(async move {
            let text = |key: &str| state[key].as_str().unwrap_or_default();
            let _ = push
                .send_chat_notification_read(
                    &user,
                    text("id"),
                    text("sessionId"),
                    text("replaceId"),
                )
                .await;
        });
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reply_preview_preserves_pending_work_and_uncertainty() {
        assert_eq!(
            reply_preview("**I’ve written** the proposal. Approval pending."),
            "Wrote the proposal. Approval pending."
        );
        assert_eq!(
            reply_preview("I've implemented search."),
            "Implemented search."
        );
        assert_eq!(reply_preview("I've run the tests."), "Ran the tests.");
        for original in [
            "I run tests daily.",
            "I haven't finished.",
            "I have no access.",
            "I'll check.",
            "Can you approve?",
            "已完成。",
        ] {
            assert_eq!(reply_preview(original), original);
        }
        let preview = reply_preview(&"🚀 launch ".repeat(30));
        assert!(preview.ends_with("launch…"));
        assert!(preview.encode_utf16().count() <= 200);
    }

    #[test]
    fn reply_headlines_use_the_first_sentence_or_a_safe_empty_fallback() {
        assert_eq!(
            reply_headline("Version 2.1 shipped. Tests passed."),
            "Version 2.1 shipped."
        );
        assert_eq!(
            reply_headline("Which branch? I need a name."),
            "Which branch?"
        );
        assert_eq!(reply_headline("Backup complete"), "Backup complete");
        assert_eq!(reply_headline(""), "New reply");
    }

    fn chat_db() -> Connection {
        let db = Connection::open_in_memory().unwrap();
        crate::db::migrate_database(&db).unwrap();
        db.execute_batch(
            "INSERT INTO users(id,username,password_hash,created_at,updated_at) VALUES
                ('owner','owner','unused','now','now'),('other','other','unused','now','now');
             INSERT INTO sessions(id,user_id,name,project_path,created_at,last_active_at,status)
                VALUES('chat','owner','test','/fixture','now','now','active');",
        )
        .unwrap();
        db
    }

    #[test]
    fn delayed_reply_rechecks_the_turn_and_authority_before_writing() {
        let db = chat_db();
        crate::runtime::chat_store::ensure_lifecycle_schema(&db).unwrap();
        db.execute_batch(
            "INSERT INTO rust_chat_turns(turn_id,session_id,owner_id,state,request_log_id,terminal_log_id) VALUES
                ('earlier','chat','owner','finished',1,2),
                ('selected','chat','owner','finished',3,4),
                ('unrelated','different','owner','finished',5,6);",
        ).unwrap();
        let reply = TurnGuard {
            owner: "owner".into(),
            session: "chat".into(),
            turn_id: "selected".into(),
            project_id: None,
            project_path: Some("/fixture".into()),
            loop_at_start: None,
        };
        let queue = |entries| {
            SessionStateService::new(&db)
                .set(
                    "chat",
                    &serde_json::Map::from_iter([(
                        crate::routes::chat_queue::QUEUE_KEY.to_owned(),
                        entries,
                    )]),
                )
                .unwrap();
        };
        let parked = json!({"id":"p","content":"guidance","pendingSteer":true});
        queue(json!([parked]));
        let (candidate, summarize) = reply.prepare(&db, false).unwrap().unwrap();
        let id = candidate["id"].as_str().unwrap();
        assert!(!summarize);
        assert!(db.is_autocommit());
        let mut notifications = ChatNotificationsService::new(Some(SessionStateService::new(&db)));
        let read =
            json!({"id":"newer","sessionId":"chat","replaceId":"chat-complete:chat","read":true});
        notifications.set("owner", &read).unwrap();
        let unchanged = || assert_eq!(notifications.get("chat").unwrap().unwrap()["state"], read);
        let suppressed = || {
            assert!(reply.prepare(&db, true).unwrap().is_none());
            assert!(!reply.record(&db, id).unwrap());
            unchanged();
        };
        for status in ["started", "interrupted", "finished"] {
            db.execute("INSERT INTO rust_chat_turns(turn_id,session_id,owner_id,state,request_log_id,terminal_log_id)
                VALUES ('newer','chat','owner',?1,5,CASE WHEN ?1='started' THEN NULL ELSE 6 END)", [status]).unwrap();
            suppressed();
            db.execute("DELETE FROM rust_chat_turns WHERE turn_id='newer'", [])
                .unwrap();
        }
        for mutation in [
            "UPDATE sessions SET user_id='other'",
            "UPDATE sessions SET project_path='/changed'",
            "UPDATE sessions SET status='deleted'",
            "UPDATE sessions SET metadata='invalid'",
            r#"UPDATE sessions SET metadata='{"teamWork":{"roomId":"r","agentId":"a","messageId":"m","deliveryId":"d"}}'"#,
            "UPDATE rust_chat_turns SET terminal_log_id=NULL WHERE turn_id='selected'",
            "UPDATE rust_chat_turns SET owner_id='other' WHERE turn_id='selected'",
            "DELETE FROM rust_chat_turns WHERE turn_id='selected'",
        ] {
            db.execute(mutation, []).unwrap();
            suppressed();
            db.execute_batch("UPDATE sessions SET user_id='owner',project_path='/fixture',status='active',metadata='{}';
                INSERT OR REPLACE INTO rust_chat_turns(turn_id,session_id,owner_id,state,request_log_id,terminal_log_id)
                VALUES('selected','chat','owner','finished',3,4);").unwrap();
        }
        queue(json!([parked,{"content":"new request","id":"ordinary","held":true}]));
        suppressed();
        queue(json!([parked]));
        let loops = crate::services::chat_loops::ChatLoopService::new(&db, Default::default());
        loops
            .goal(
                "chat",
                Some(&json!("Check changes")),
                Some(&json!(["checks pass"])),
                Some("owner"),
            )
            .unwrap();
        suppressed();
        loops.control("chat", "pause", Some("owner")).unwrap();
        suppressed();
        db.execute_batch(
            "UPDATE sessions SET metadata='{}';
            CREATE TEMP VIEW rust_chat_turns AS SELECT 1 AS invalid;",
        )
        .unwrap();
        assert!(reply.prepare(&db, true).is_err());
        assert!(reply.record(&db, id).is_err());
        unchanged();
        db.execute_batch("DROP VIEW temp.rust_chat_turns;").unwrap();
        assert!(reply.record(&db, id).unwrap());
        assert_eq!(
            notifications.get("chat").unwrap().unwrap()["state"],
            json!({"id":id,"sessionId":"chat","replaceId":"chat-complete:chat","read":false})
        );
    }

    fn failed_turn(db: &Connection) -> TurnGuard {
        crate::runtime::chat_store::ensure_lifecycle_schema(db).unwrap();
        db.execute_batch(
            r#"INSERT INTO rust_chat_turns(turn_id,session_id,owner_id,state,request_log_id,terminal_log_id)
                VALUES ('selected','chat','owner','finished',3,4);
               INSERT INTO session_events(session_id,log_id,type,payload,created_at)
                VALUES ('chat',4,'rust.chat.stream','{"type":"error","message":"private diagnostic"}',0);"#,
        ).unwrap();
        TurnGuard {
            owner: "owner".into(),
            session: "chat".into(),
            turn_id: "selected".into(),
            project_id: None,
            project_path: Some("/fixture".into()),
            loop_at_start: None,
        }
    }

    #[test]
    fn delayed_failure_requires_the_current_turn_project_and_error_frame() {
        let db = chat_db();
        let mut turn = failed_turn(&db);
        let mut notifications = ChatNotificationsService::new(Some(SessionStateService::new(&db)));
        let read =
            json!({"id":"newer","sessionId":"chat","replaceId":"chat-complete:chat","read":true});
        notifications.set("owner", &read).unwrap();
        let suppressed = |guard: &TurnGuard| {
            assert!(record_failure(&db, guard).unwrap().is_none());
            assert_eq!(notifications.get("chat").unwrap().unwrap()["state"], read);
        };
        for status in ["started", "interrupted", "finished"] {
            db.execute("INSERT INTO rust_chat_turns(turn_id,session_id,owner_id,state,request_log_id,terminal_log_id)
                VALUES ('later','chat','owner',?1,5,CASE WHEN ?1='started' THEN NULL ELSE 6 END)", [status]).unwrap();
            suppressed(&turn);
            db.execute("DELETE FROM rust_chat_turns WHERE turn_id='later'", [])
                .unwrap();
        }
        turn.project_id = Some("old".into());
        suppressed(&turn);
        turn.project_id = None;
        turn.project_path = Some("/old".into());
        suppressed(&turn);
        turn.project_path = Some("/fixture".into());
        for mutation in [
            "UPDATE rust_chat_turns SET terminal_log_id=NULL",
            "UPDATE rust_chat_turns SET state='interrupted'",
            "UPDATE rust_chat_turns SET owner_id='other'",
            "DELETE FROM rust_chat_turns",
            "DELETE FROM session_events",
            "UPDATE session_events SET type='request'",
            "UPDATE session_events SET payload='invalid'",
            r#"UPDATE session_events SET payload='{"type":"done"}'"#,
        ] {
            let fixture = chat_db();
            let guard = failed_turn(&fixture);
            let mut receipts =
                ChatNotificationsService::new(Some(SessionStateService::new(&fixture)));
            receipts.set("owner", &read).unwrap();
            fixture.execute(mutation, []).unwrap();
            assert!(
                record_failure(&fixture, &guard).unwrap().is_none(),
                "{mutation}"
            );
            assert_eq!(
                receipts.get("chat").unwrap().unwrap()["state"],
                read,
                "{mutation}"
            );
        }
        // Persistence may have failed before writing a separate request frame.
        db.execute(
            "UPDATE rust_chat_turns SET request_log_id=terminal_log_id",
            [],
        )
        .unwrap();
        let saved = record_failure(&db, &turn).unwrap().unwrap();
        assert_eq!(saved["title"], "Chat failed");
        assert!(!saved.to_string().contains("private diagnostic"));
        assert_eq!(
            notifications.get("chat").unwrap().unwrap()["state"],
            json!({"id":saved["id"],"sessionId":"chat","replaceId":"chat-complete:chat","read":false})
        );
    }

    #[test]
    fn failure_preserves_read_state_when_authority_or_assignment_changes() {
        let db = chat_db();
        let mut notifications = ChatNotificationsService::new(Some(SessionStateService::new(&db)));
        let read = json!({"id":"previous","sessionId":"chat","replaceId":"chat-complete:chat","read":true});
        notifications.set("owner", &read).unwrap();
        let mut turn = failed_turn(&db);
        let record = |owner: &str| {
            let guard = TurnGuard {
                owner: owner.to_owned(),
                session: turn.session.clone(),
                turn_id: turn.turn_id.clone(),
                project_id: None,
                project_path: turn.project_path.clone(),
                loop_at_start: None,
            };
            record_failure(&db, &guard).unwrap()
        };
        assert!(record("").is_none());
        assert!(record("other").is_none());
        for mutation in [
            "user_id='other'",
            "status='deleted'",
            "metadata='{\"teamWork\":{\"roomId\":\"r\",\"agentId\":\"a\",\"messageId\":\"m\",\"deliveryId\":\"d\"}}'",
            "metadata='{\"teamWork\":{}}'",
            "metadata='{\"loop\":{}}'",
            "metadata='invalid'",
        ] {
            db.execute(
                &format!("UPDATE sessions SET {mutation} WHERE id='chat'"),
                [],
            )
            .unwrap();
            assert!(record("owner").is_none(), "{mutation}");
            assert_eq!(notifications.get("chat").unwrap().unwrap()["state"], read);
            db.execute(
                "UPDATE sessions SET user_id='owner',status='active',metadata='{}' WHERE id='chat'",
                [],
            )
            .unwrap();
        }
        let loops = crate::services::chat_loops::ChatLoopService::new(&db, Default::default());
        loops
            .goal(
                "chat",
                Some(&json!("Check the change")),
                Some(&json!(["checks pass"])),
                Some("owner"),
            )
            .unwrap();
        let running = loops.get("chat", Some("owner")).unwrap().unwrap();
        assert!(record("owner").is_none());
        loops.control("chat", "pause", Some("owner")).unwrap();
        assert!(record("owner").is_none());
        turn.loop_at_start = Some(running);
        assert!(record_failure(&db, &turn).unwrap().is_none());
        let paused = loops.get("chat", Some("owner")).unwrap().unwrap();
        let mut stale = paused.clone();
        stale.revision -= 1.0;
        turn.loop_at_start = Some(stale);
        assert!(record_failure(&db, &turn).unwrap().is_none());
        turn.loop_at_start = Some(paused);
        db.execute_batch("CREATE TEMP VIEW team_room_deliveries AS SELECT 1 AS invalid;")
            .unwrap();
        assert!(record_failure(&db, &turn).is_err());
        assert_eq!(notifications.get("chat").unwrap().unwrap()["state"], read);
        db.execute_batch("DROP VIEW temp.team_room_deliveries;")
            .unwrap();
        SessionStateService::new(&db)
            .set(
                "chat",
                &serde_json::Map::from_iter([(
                    crate::routes::chat_queue::QUEUE_KEY.to_owned(),
                    json!([{"id":"q","content":"held","queuedAt":1}]),
                )]),
            )
            .unwrap();
        let saved = record_failure(&db, &turn).unwrap().unwrap();
        assert_eq!(
            notifications.get("chat").unwrap().unwrap()["state"]["id"],
            saved["id"]
        );
        db.execute_batch("CREATE TEMP VIEW agent_threads AS SELECT 'chat' AS id,'owner' AS user_id;
            CREATE TEMP VIEW team_rooms AS SELECT 'r' AS id,'owner' AS user_id;
            CREATE TEMP VIEW team_room_deliveries AS SELECT 'chat' AS session_id,'r' AS room_id,'running' AS status,1 AS rowid;").unwrap();
        assert!(record_failure(&db, &turn).unwrap().is_none());
        assert_eq!(
            notifications.get("chat").unwrap().unwrap()["state"]["id"],
            saved["id"]
        );
    }

    #[test]
    fn verification_pause_rechecks_the_owner_and_goal_before_replacing_read_state() {
        use crate::services::chat_loops::ChatLoopService;

        let db = chat_db();
        let loops = ChatLoopService::new(&db, Default::default());
        loops
            .goal(
                "chat",
                Some(&json!("Check the change")),
                Some(&json!(["checks pass"])),
                Some("owner"),
            )
            .unwrap();
        loops.control("chat", "pause", Some("owner")).unwrap();
        db.execute(
            "UPDATE sessions SET metadata=json_set(metadata,
                '$.loop.checkedIteration', 0, '$.loop.completionRetry.paused', json('true')) WHERE id='chat'",
            [],
        ).unwrap();
        let state = loops
            .finish_turn("chat", None, false, None, None, false)
            .unwrap()
            .unwrap();
        let pause = loops
            .verification_pause("chat", "owner", &state)
            .unwrap()
            .unwrap();
        assert!(
            loops
                .verification_pause("chat", "other", &state)
                .unwrap()
                .is_none()
        );

        let saved = SessionService::new(&db)
            .get("chat", Some("owner"))
            .unwrap()
            .unwrap()
            .metadata
            .unwrap();
        let mut notifications = ChatNotificationsService::new(Some(SessionStateService::new(&db)));
        let read = json!({"id":"previous","sessionId":"chat","replaceId":"chat-complete:chat","read":true});
        let alert =
            json!({"id":"alert","sessionId":"chat","replaceId":"chat-complete:chat","read":false});
        notifications.set("owner", &read).unwrap();
        let record = |owner: &str| record_loop_attention(&db, owner, &alert, Some(&pause)).unwrap();
        assert!(record("").is_none());
        assert!(record("other").is_none());
        for mutation in [
            "user_id='other'",
            "status='deleted'",
            "metadata=json_set(metadata,'$.loop.status','running')",
            "metadata=json_set(metadata,'$.loop.id','replacement')",
            "metadata=json_set(metadata,'$.loop.revision',999)",
            "metadata=json_set(metadata,'$.loop.checkedIteration',-1)",
            "metadata=json_remove(metadata,'$.loop.completionRetry')",
            "metadata=json_set(metadata,'$.loop.completionRetry.paused',json('false'))",
            "metadata=json_set(metadata,'$.loop.completionRetry.paused','true')",
        ] {
            db.execute(
                &format!("UPDATE sessions SET {mutation} WHERE id='chat'"),
                [],
            )
            .unwrap();
            assert!(record("owner").is_none(), "{mutation}");
            assert_eq!(
                notifications.get("chat").unwrap().unwrap()["state"],
                read,
                "{mutation}"
            );
            db.execute(
                "UPDATE sessions SET user_id='owner',status='active',metadata=?1 WHERE id='chat'",
                [&saved],
            )
            .unwrap();
        }
        assert!(record("owner").is_some());
        assert_eq!(notifications.get("chat").unwrap().unwrap()["state"], alert);
    }

    #[test]
    fn link_encodes_like_url_search_params() {
        assert_eq!(
            chat_notification_link("s 1&x", None),
            "/chat?sessionId=s+1%26x"
        );
        assert_eq!(
            chat_notification_link("s", Some("p")),
            "/chat?sessionId=s&projectId=p"
        );
        assert_eq!(chat_notification_link("s", Some("")), "/chat?sessionId=s");
    }
}
