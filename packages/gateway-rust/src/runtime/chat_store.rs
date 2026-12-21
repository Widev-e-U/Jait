//! Explicit development turn log on the existing bounded SQLite worker.
//! Ownership is checked in every transaction, including after transfer/deletion.
//! This log is separate from the production UI message/tool projection.
use super::chat_events::{EventBus, client_stream_frame};
use super::chat_projection::{
    has_briefings, has_fork_messages, projected_user_id, require_native_history,
};
use super::{
    chat_history_import::{MAX_SUMMARIZED_PROMPTS, valid_summary},
    chat_turn::{GeneratedCheckpoint, ReplayCheckpoint, TurnEvent, TurnHistory, TurnPersistence},
};
use crate::execution::process_runner::ProcessCancellation;
use crate::providers::todo_result::extract_todo_result_items;
use crate::routes::{
    auth::{AuthState, Error},
    repositories::RepositoryEventSink,
};
use crate::security::consent_executor::ToolResult;
use crate::services::{
    thread_activity::append_committed_activity, thread_provider_events::tool_activity,
};
use futures_util::future::BoxFuture;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use std::sync::Arc;

const EVENT_TYPE: &str = "rust.chat.message";
const MAX_EVENT_BYTES: usize = 1024 * 1024;
const MAX_HISTORY_EVENTS: usize = 16_384;
pub(super) const STREAM_EVENT_TYPE: &str = "rust.chat.stream";
pub(super) const MAX_STREAM_EVENTS: i64 = 8192;
pub(super) const MAX_STREAM_BYTES: i64 = 16 * 1024 * 1024;
pub(crate) const MAX_STREAM_EVENT_BYTES: usize = 64 * 1024;
const MAX_HISTORY_BYTES: usize = 64 * 1024 * 1024;

// Forked tool summaries and system notices remain display-only. Model history is
// seeded with copied user and assistant messages before replaying native events.
const FORK_MODEL_ROWS: &str = "FROM rust_chat_fork_messages f
    JOIN messages m ON m.id=f.message_id AND m.session_id=f.session_id
    WHERE f.session_id=? AND m.role IN ('user','assistant')";

fn history_usage(db: &Connection, session: &str, has_fork: bool) -> Result<(usize, usize), Error> {
    let (mut count, mut bytes): (i64, i64) = db.query_row(
        "SELECT count(*),COALESCE(sum(length(CAST(payload AS BLOB))),0) FROM session_events WHERE session_id=? AND type=?",
        params![session, EVENT_TYPE],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    if has_briefings(db)? {
        let (n,size):(i64,i64)=db.query_row("SELECT count(*),coalesce(sum(length(CAST(m.content AS BLOB))),0) FROM rust_chat_briefings b JOIN messages m ON m.session_id=b.session_id AND m.id=b.message_id WHERE b.session_id=?1",[session],|r|Ok((r.get(0)?,r.get(1)?)))?;
        count = count.saturating_add(n);
        bytes = bytes.saturating_add(size);
    }
    if has_fork {
        let (fork_count, fork_bytes): (i64, i64) = db.query_row(
            &format!("SELECT count(*),COALESCE(sum(length(CAST(m.content AS BLOB)) +
                CASE WHEN m.role='assistant' THEN COALESCE(length(CAST(m.thinking AS BLOB)),0) ELSE 0 END),0) {FORK_MODEL_ROWS}"),
            [session],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        count = count.saturating_add(fork_count);
        bytes = bytes.saturating_add(fork_bytes);
    }
    Ok((
        usize::try_from(count).map_err(|_| "Invalid stored history count")?,
        usize::try_from(bytes).map_err(|_| "Invalid stored history size")?,
    ))
}

pub(crate) fn synthetic_request_frame(notice: Option<&str>) -> Value {
    let mut event = json!({"type": "request", "content": "", "systemNotice": true});
    if let Some(notice) = notice {
        event["noticeText"] = json!(notice);
    }
    event
}

// Serialize directly so lossless JSON fields bypass serde_json::Value. Replay still uses v1.
fn encode_event_envelope<T: serde::Serialize>(event: &T) -> Result<String, serde_json::Error> {
    #[derive(serde::Serialize)]
    struct Envelope<'a, T> {
        version: u8,
        event: &'a T,
    }
    serde_json::to_string(&Envelope { version: 1, event })
}

// Isolated decoder for a future versioned transport. The active reader remains
// v1-only until projection and client delivery can carry the same raw JSON.
#[allow(dead_code)]
enum DecodedEventEnvelope {
    V1(TurnEvent),
    V2(LosslessToolEvent),
}

// This experimental schema covers tool results only. It is not a complete
// replacement for TurnEvent and cannot be mounted as a history reader yet.
#[allow(dead_code)]
struct LosslessToolEvent {
    tool_call_id: String,
    name: String,
    ok: crate::contracts::bounded_json::LosslessJsonValue,
    message: crate::contracts::bounded_json::Utf16Text,
    // None means absent; Some("null") is an explicitly present JSON null.
    data: Option<crate::contracts::bounded_json::LosslessJsonValue>,
}

#[allow(dead_code)]
fn decode_event_envelope(payload: &str) -> Result<DecodedEventEnvelope, &'static str> {
    use crate::contracts::bounded_json::{LosslessJsonValue, Utf16Text};
    if payload.len() > MAX_EVENT_BYTES {
        return Err("Stored turn event exceeds migration runtime limits");
    }
    // Preserve the active v1 reader's parser and nesting behavior. A separate
    // depth limit applies only to the experimental v2 representation.
    if let Ok(value) = serde_json::from_str::<Value>(payload)
        && value["version"] == 1
    {
        let event = serde_json::from_value(value["event"].clone())
            .map_err(|_| "Invalid stored turn event")?;
        return Ok(DecodedEventEnvelope::V1(event));
    }
    let bounded = LosslessJsonValue::parse(payload, MAX_EVENT_BYTES, 64)?;
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct RawEnvelope<'a> {
        version: u8,
        #[serde(borrow)]
        event: &'a serde_json::value::RawValue,
    }
    let envelope: RawEnvelope<'_> =
        serde_json::from_str(bounded.as_json()).map_err(|_| "Invalid stored turn envelope")?;
    if envelope.version != 2 {
        return Err("Unsupported stored turn history version");
    }
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct RawToolEvent {
        #[serde(rename = "type")]
        kind: String,
        tool_call_id: String,
        name: String,
        result: RawToolResult,
    }
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct RawToolResult {
        ok: Box<serde_json::value::RawValue>,
        message: Box<serde_json::value::RawValue>,
        #[serde(default, deserialize_with = "present_raw")]
        data: Option<Box<serde_json::value::RawValue>>,
    }
    fn present_raw<'de, D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<Box<serde_json::value::RawValue>>, D::Error> {
        <Box<serde_json::value::RawValue> as serde::Deserialize>::deserialize(deserializer)
            .map(Some)
    }
    let event: RawToolEvent =
        serde_json::from_str(envelope.event.get()).map_err(|_| "Invalid stored turn event")?;
    if event.kind != "tool" {
        return Err("Unsupported stored turn event");
    }
    Ok(DecodedEventEnvelope::V2(LosslessToolEvent {
        tool_call_id: event.tool_call_id,
        name: event.name,
        ok: LosslessJsonValue::parse(event.result.ok.get(), MAX_EVENT_BYTES, 60)?,
        message: Utf16Text::from_json_literal(event.result.message.get(), MAX_EVENT_BYTES)?,
        data: event
            .result
            .data
            .map(|data| LosslessJsonValue::parse(data.get(), MAX_EVENT_BYTES, 60))
            .transpose()?,
    }))
}

#[derive(Clone)]
struct ThreadActivity {
    id: String,
    cancellation: ProcessCancellation,
    events: Option<RepositoryEventSink>,
}

impl ThreadActivity {
    fn require_running(
        &self,
        db: &rusqlite::Connection,
        owner: &str,
        session: &str,
    ) -> Result<(), crate::routes::auth::Error> {
        let running: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM agent_threads \
             WHERE id=? AND user_id=? AND session_id=? AND status='running')",
            params![self.id, owner, session],
            |row| row.get(0),
        )?;
        if self.cancellation.is_cancelled() || !running {
            return Err("Thread turn is no longer active".into());
        }
        Ok(())
    }

    fn append(
        &self,
        db: &rusqlite::Connection,
        owner: &str,
        session: &str,
        mut event: Value,
        event_type: &str,
    ) -> Result<(Value, Option<Value>), crate::routes::auth::Error> {
        self.require_running(db, owner, session)?;
        if event["type"] == event_type && event["sessionId"].as_str() != Some(session) {
            return Err("Provider event does not match the thread session".into());
        }
        if event_type == "activity" {
            let kind = event["kind"]
                .as_str()
                .ok_or("Missing provider activity kind")?;
            let summary = event["summary"]
                .as_str()
                .ok_or("Missing provider activity summary")?;
            let activity =
                append_committed_activity(db, &self.id, kind, summary, &event["payload"])?;
            event["summary"] = activity["summary"].clone();
            event["payload"] = activity["payload"].clone();
            return Ok((
                json!({"threadId":self.id,"event":event,"activity":activity}),
                None,
            ));
        }
        event["type"] = json!(event_type);
        if let Some(call_id) = event
            .as_object_mut()
            .and_then(|fields| fields.remove("call_id"))
        {
            event["callId"] = call_id;
        }
        let (kind, summary, payload) = tool_activity(&event).ok_or("Invalid thread tool event")?;
        let activity = append_committed_activity(db, &self.id, kind, &summary, &payload)?;
        let todo = if kind == "tool.result"
            && let Some(items) =
                extract_todo_result_items(event["tool"].as_str(), &event["data"], &Value::Null)?
        {
            let saved = append_committed_activity(
                db,
                &self.id,
                "todo",
                "Todo list updated",
                &json!({"items":items}),
            )?;
            Some(json!({"threadId":self.id,"activity":saved}))
        } else {
            None
        };
        let mut event = activity["payload"].as_object().cloned().unwrap_or_default();
        event.insert("type".into(), json!(event_type));
        event.insert("sessionId".into(), json!(session));
        Ok((
            json!({"threadId":self.id,"event":event,"activity":activity}),
            todo,
        ))
    }
}

/// Construct only after HTTP authentication. Neither identity comes from model arguments.
#[derive(Clone)]
pub struct SqliteTurnStore {
    auth: AuthState,
    owner: String,
    session: String,
    events: Arc<EventBus>,
    turn_id: Option<String>,
    recovery: Option<(String, i64)>,
    database_owner: Option<Arc<dyn Send + Sync>>,
    client_message_id: Option<String>,
    display_segments: Option<String>,
    persona: crate::routes::chat::persona::Choice,
    attached_skills: bool,
    submission: Option<crate::routes::chat::actions::Submission>,
    thread_activity: Option<ThreadActivity>,
    project_activity: Option<crate::services::projects::ProjectActivitySink>,
}
impl SqliteTurnStore {
    pub fn new(auth: AuthState, owner: String, session: String) -> Result<Self, String> {
        if owner.is_empty() || session.is_empty() {
            return Err("Authenticated owner and session are required".into());
        }
        Ok(Self {
            auth,
            owner,
            session,
            events: EventBus::new(),
            turn_id: None,
            recovery: None,
            database_owner: None,
            client_message_id: None,
            display_segments: None,
            persona: Default::default(),
            attached_skills: false,
            submission: None,
            thread_activity: None,
            project_activity: None,
        })
    }

    pub(crate) fn with_persona(mut self, persona: crate::routes::chat::persona::Choice) -> Self {
        self.persona = persona;
        self
    }

    pub(crate) fn with_submission(
        mut self,
        submission: Option<crate::routes::chat::actions::Submission>,
    ) -> Self {
        self.submission = submission;
        self
    }

    pub(crate) fn with_skill_context(mut self) -> Self {
        self.attached_skills = true;
        self
    }

    /// Persist this ID as the user message ID of the turn's request. Callers validate the format.
    pub(crate) fn with_client_message_id(mut self, id: Option<String>) -> Self {
        self.client_message_id = id;
        self
    }

    /// The display segments JSON the user message shows. Callers validate the shape.
    pub(crate) fn with_display_segments(mut self, segments: Option<String>) -> Self {
        self.display_segments = segments;
        self
    }

    /// Fan committed events out to a shared bus (the HTTP subscription layer).
    /// Defaults to a private bus so store construction in tests stays unchanged.
    pub(crate) fn with_events(mut self, events: Arc<EventBus>) -> Self {
        self.events = events;
        self
    }

    pub(crate) fn with_project_activity(
        mut self,
        sink: Option<crate::services::projects::ProjectActivitySink>,
    ) -> Self {
        self.project_activity = sink;
        self
    }

    pub(crate) fn with_database_owner(mut self, owner: Option<Arc<dyn Send + Sync>>) -> Self {
        self.database_owner = owner;
        self
    }

    // A cancelled caller may leave a started SQLite job running. Keep ownership
    // inside that job until its transaction has completed or rolled back.
    async fn with_database<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&rusqlite::Connection) -> Result<T, crate::routes::auth::Error>
        + Send
        + 'static,
    ) -> Result<T, crate::routes::auth::Error> {
        let owner = self.database_owner.clone();
        self.auth
            .with_database(move |db| {
                let _owner = owner;
                operation(db)
            })
            .await
    }

    pub(crate) fn with_turn(mut self) -> Self {
        self.turn_id = Some(uuid::Uuid::new_v4().to_string());
        self
    }

    pub(crate) fn with_recovery(mut self, selection: String, attempts: i64) -> Self {
        self.recovery = Some((selection, attempts));
        self
    }

    pub(crate) fn with_thread_turn(
        mut self,
        id: String,
        cancellation: ProcessCancellation,
        events: Option<RepositoryEventSink>,
    ) -> Self {
        self.thread_activity = Some(ThreadActivity {
            id,
            cancellation,
            events,
        });
        self.with_turn()
    }

    pub(crate) fn turn_id(&self) -> Option<&str> {
        self.turn_id.as_deref()
    }

    pub(crate) fn identity(&self) -> (&str, &str) {
        (&self.owner, &self.session)
    }

    /// Returns all candidate turn events or fails: never silently drops old tool context.
    pub async fn load(&self) -> Result<Vec<TurnEvent>, String> {
        self.load_history(false)
            .await
            .map(|history| history.messages)
    }

    pub(super) async fn load_history(
        &self,
        read_checkpoint: bool,
    ) -> Result<TurnHistory<TurnEvent>, String> {
        let owner = self.owner.clone();
        let session = self.session.clone();
        self.with_database(move |db| {
            let tx = db.unchecked_transaction()?;
            require_owner(&tx, &owner, &session)?;
            require_native_history(&tx, &session)?;
            let has_fork = has_fork_messages(&tx)?;
            let (count, bytes) = history_usage(&tx, &session, has_fork)?;
            if count > MAX_HISTORY_EVENTS || bytes > MAX_HISTORY_BYTES {
                return Err("Stored turn history exceeds migration runtime limits".into());
            }
            let mut history = TurnHistory::new(Vec::with_capacity(count));
            super::chat_history_import::load(&tx, &owner, &session, &mut history)?;
            let events = &mut history.messages;
            if has_fork {
                let mut statement = tx.prepare(&format!(
                    "SELECT m.role,m.content,CASE WHEN m.role='assistant' THEN m.thinking END,m.id
                     {FORK_MODEL_ROWS} ORDER BY m.created_at,m.id"
                ))?;
                let mut rows = statement.query([&session])?;
                while let Some(row) = rows.next()? {
                    let content = row.get(1)?;
                    let event = if row.get::<_, String>(0)? == "user" {
                        history.prompts.push((events.len(), row.get(3)?));
                        TurnEvent::User { content }
                    } else {
                        TurnEvent::Assistant {
                            content,
                            thinking: row.get::<_, Option<String>>(2)?.unwrap_or_default(),
                            tool_calls: vec![],
                        }
                    };
                    events.push(event);
                }
            }
            {
                let mut briefings=std::collections::VecDeque::new();
                if has_briefings(&tx)? {
                    let mut statement=tx.prepare("SELECT b.after_log,m.content FROM rust_chat_briefings b JOIN messages m ON m.session_id=b.session_id AND m.id=b.message_id WHERE b.session_id=?1 AND m.role='assistant' ORDER BY b.after_log,b.rowid")?;
                    for row in statement.query_map([&session],|r| Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?)))? {
                        let (log,content)=row?;
                        briefings.push_back((log,TurnEvent::Assistant{content,thinking:String::new(),tool_calls:Vec::new()}));
                    }
                }
                // ACP calls live in the stream log, while gateway-executed calls already
                // have model records. Replay only the bounded tail of provider tool frames.
                let mut statement = tx.prepare(
                    "WITH provider_frames AS (
                       SELECT log_id,type,payload FROM session_events
                       WHERE session_id=?1 AND type=?3
                         AND json_extract(payload,'$.sessionId')=?1
                         AND (json_extract(payload,'$.type') IN ('tool.start','tool.result','tool.output')
                              OR (json_extract(payload,'$.type')='activity' AND json_extract(payload,'$.kind')='plan'))
                       ORDER BY log_id DESC LIMIT 96
                     ), history AS (
                       SELECT log_id,type,payload FROM session_events WHERE session_id=?1 AND type=?2
                       UNION ALL SELECT log_id,type,payload FROM provider_frames
                     )
                     SELECT log_id,type,payload,length(CAST(payload AS BLOB)) FROM history ORDER BY log_id"
                )?;
                let mut rows = statement.query(params![session, EVENT_TYPE, STREAM_EVENT_TYPE])?;
                let mut provider = super::chat_recovery::ProviderHistory::default();
                let mut has_request = false;
                while let Some(row) = rows.next()? {
                    let length: i64 = row.get(3)?;
                    if !(0..=MAX_EVENT_BYTES as i64).contains(&length) {
                        return Err("Stored turn event exceeds migration runtime limits".into());
                    }
                    let value: Value = serde_json::from_str(&row.get::<_, String>(2)?)?;
                    if row.get::<_, String>(1)? == STREAM_EVENT_TYPE {
                        if has_request {
                            provider.observe(row.get(0)?, &value);
                        }
                        continue;
                    }
                    if value["version"] != 1 {
                        return Err("Unsupported stored turn history version".into());
                    }
                    let event = serde_json::from_value(value["event"].clone())?;
                    if matches!(event, TurnEvent::User { .. } | TurnEvent::SyntheticUser { .. }) {
                        provider.finish_turn(events);
                        let log=row.get::<_,i64>(0)?;
                        while briefings.front().is_some_and(|(after,_)|*after<log){
                            let (_,event)=briefings.pop_front().expect("front checked");
                            events.push(event);
                        }
                        if matches!(event, TurnEvent::User { .. }) {
                            history.prompts.push((events.len(), projected_user_id(&session, log)));
                        }
                        has_request = true;
                    }
                    if !matches!(event, TurnEvent::SyntheticUser { .. }) {
                        events.push(event);
                    }
                }
                provider.finish_turn(events);
                events.extend(briefings.into_iter().map(|(_,event)|event));
            }
            if read_checkpoint
                && let Some(saved) = super::chat_history_import::checkpoint(&tx, &owner, &session, false)?
                && !events.iter().any(|event| matches!(event, TurnEvent::HistoryCheckpoint { content } if *content == saved.summary))
                && let Some((index, _)) = history.prompts.iter().find(|(_, id)| *id == saved.first)
            {
                history.checkpoint = Some(ReplayCheckpoint {
                    first_retained: *index,
                    summary: saved.summary,
                    summarized_prompts: saved.summarized_prompts,
                });
            }
            tx.commit()?;
            Ok(history)
        }).await.map_err(|_| "Turn history could not be loaded".into())
    }

    async fn save_checkpoint(
        &self,
        checkpoint: GeneratedCheckpoint,
        cancellation: ProcessCancellation,
    ) -> Result<(), Error> {
        let Some(turn_id) = self.turn_id.clone() else {
            return Ok(());
        };
        if !valid_summary(&checkpoint.summary)
            || checkpoint.summarized_prompts > MAX_SUMMARIZED_PROMPTS
        {
            return Ok(());
        }
        let (owner, session) = (self.owner.clone(), self.session.clone());
        self.with_database(move |db| {
            if cancellation.is_cancelled() {
                return Ok(());
            }
            let tx = db.unchecked_transaction()?;
            require_owner(&tx, &owner, &session)?;
            require_native_history(&tx, &session)?;
            // The request frame follows the durable user event in the same
            // transaction. The active turn supplies the source identity.
            let Some(source_log) = tx.query_row(
                "SELECT request_log_id-1 FROM rust_chat_turns
                 WHERE turn_id=?1 AND session_id=?2 AND owner_id=?3 AND state='started'",
                params![turn_id, session, owner],
                |row| row.get::<_, i64>(0),
            ).optional()? else {
                return Ok(());
            };
            let source = projected_user_id(&session, source_log);
            let first = checkpoint.first_retained_id.as_deref().unwrap_or(&source);
            let value = json!({"summary":checkpoint.summary,"summarizedPrompts":checkpoint.summarized_prompts}).to_string();
            tx.execute(
                "INSERT INTO chat_history_checkpoints (session_id,user_id,first_retained_id,source_prompt_id,summary)
                 SELECT ?1,?2,m.id,p.id,?5 FROM messages m JOIN messages p ON p.session_id=m.session_id
                 WHERE m.session_id=?1 AND m.id=?3 AND p.id=?4 AND m.role='user' AND p.role='user'
                   AND (m.created_at,m.id)<=(p.created_at,p.id)
                 ON CONFLICT(session_id) DO UPDATE SET user_id=excluded.user_id,
                    first_retained_id=excluded.first_retained_id,source_prompt_id=excluded.source_prompt_id,summary=excluded.summary",
                params![session, owner, first, source, value],
            )?;
            if !cancellation.is_cancelled() {
                tx.commit()?;
            }
            Ok(())
        }).await
    }

    /// Check space for one maximum-size ordinary frame and a terminal frame.
    /// Call under the session lease before starting provider effects. This is not
    /// a cross-process reservation and does not reserve an entire turn's output.
    pub(crate) async fn check_stream_capacity(&self) -> Result<(), String> {
        let owner = self.owner.clone();
        let session = self.session.clone();
        self.with_database(move |db| {
            let tx = db.unchecked_transaction()?;
            require_owner(&tx, &owner, &session)?;
            ensure_lifecycle_schema(&tx)?;
            let unresolved: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM rust_chat_turns WHERE session_id=? AND state='started')", [&session], |row| row.get(0))?;
            if unresolved { return Err("A previous turn requires recovery".into()); }
            let (count, bytes): (i64, i64) = tx.query_row(
                "SELECT count(*),COALESCE(sum(length(CAST(payload AS BLOB))),0) FROM session_events WHERE session_id=? AND type=?",
                params![session, STREAM_EVENT_TYPE], |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            if count > MAX_STREAM_EVENTS - 2 || bytes > MAX_STREAM_BYTES - 2 * MAX_STREAM_EVENT_BYTES as i64 {
                return Err("Stored stream has insufficient capacity".into());
            }
            tx.commit()?;
            Ok(())
        }).await.map_err(|_| "Stream capacity could not be admitted".into())
    }

    pub(crate) async fn record_thread_approval_response(&self, event: Value) -> Result<(), String> {
        let Some(thread) = self.thread_activity.clone() else {
            return Ok(());
        };
        let owner = self.owner.clone();
        let session = self.session.clone();
        self.with_database(move |db| {
            let tx = db.unchecked_transaction()?;
            require_owner(&tx, &owner, &session)?;
            thread.require_running(&tx, &owner, &session)?;
            if event["sessionId"].as_str() != Some(&session) {
                return Err("Provider decision does not match the thread session".into());
            }
            let request_id = event["requestId"]
                .as_str()
                .ok_or("Missing approval request ID")?;
            let approved = event["approved"]
                .as_bool()
                .ok_or("Missing approval decision")?;
            let summary = if approved {
                "Tool approved"
            } else {
                "Tool denied"
            };
            let activity = append_committed_activity(
                &tx,
                &thread.id,
                "tool.approval-response",
                summary,
                &json!({"requestId": request_id, "approved": approved}),
            )?;
            tx.commit()?;
            if let Some(publish) = thread.events {
                publish(
                    &owner,
                    "thread.activity",
                    json!({"threadId": thread.id, "activity": activity}),
                );
            }
            Ok(())
        })
        .await
        .map_err(|_| "Thread approval response could not be persisted".into())
    }

    /// Append an ordinary client frame while retaining one terminal frame slot.
    pub(crate) async fn append_stream_event(&self, event: Value) -> Result<(), String> {
        self.append_stream_frame(event, false).await
    }

    /// Append a final done/error frame, which may use the reserved slot.
    pub(crate) async fn append_stream_terminal(&self, event: Value) -> Result<(), String> {
        self.append_stream_frame(event, true).await
    }

    async fn append_stream_frame(&self, event: Value, terminal: bool) -> Result<(), String> {
        let kind = event.get("type").and_then(Value::as_str);
        if !event.is_object()
            || kind.is_none()
            || matches!(kind, Some("done" | "error")) != terminal
        {
            return Err("Invalid stream event".into());
        }
        let data =
            serde_json::to_string(&event).map_err(|_| "Stream event could not be encoded")?;
        if data.len() > MAX_STREAM_EVENT_BYTES {
            return Err("Stream event exceeds persistence limit".into());
        }
        let owner = self.owner.clone();
        let session = self.session.clone();
        let events = self.events.clone();
        let turn_id = self.turn_id.clone();
        let thread_event_type = match kind {
            Some("tool_start" | "tool.start") => Some("tool.start"),
            Some("tool_result" | "tool.result") => Some("tool.result"),
            Some("tool.approval-required") => Some("tool.approval-required"),
            Some("activity")
                if matches!(
                    event["kind"].as_str(),
                    Some(
                        "plan"
                            | "usage_update"
                            | "available_commands_update"
                            | "session_info_update"
                            | "current_mode_update"
                            | "config_option_update"
                            | "user_message_chunk"
                    )
                ) =>
            {
                Some("activity")
            }
            _ => None,
        };
        let client_data = client_stream_frame(&event).map(|frame| frame.to_string());
        let thread_activity = self.thread_activity.clone().zip(thread_event_type);
        let project_activity = if terminal {
            self.project_activity.clone()
        } else {
            None
        };
        self.with_database(move |db| {
            let tx = db.unchecked_transaction()?;
            require_owner(&tx, &owner, &session)?;
            let mut turn_started = false;
            if let Some(ref turn_id) = turn_id {
                ensure_lifecycle_schema(&tx)?;
                let recorded: Option<(String, String, String)> = tx.query_row(
                    "SELECT session_id,owner_id,state FROM rust_chat_turns WHERE turn_id=?",
                    [turn_id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                ).optional()?;
                // An early failure may occur before a turn record is created.
                // Once recorded, closed or mismatched turns must never emit frames.
                turn_started = recorded.is_some();
                match recorded {
                    Some((recorded_session, recorded_owner, state))
                        if recorded_session != session || recorded_owner != owner || state != "started" =>
                    {
                        return Err("Chat turn is no longer active".into());
                    }
                    None if !terminal => return Err("Chat turn has not started".into()),
                    _ => {}
                }
            }
            let (count, bytes): (i64, i64) = tx
                .prepare_cached(
                    "SELECT count(*),COALESCE(sum(length(CAST(payload AS BLOB))),0) FROM session_events WHERE session_id=? AND type=?",
                )?
                .query_row(params![session, STREAM_EVENT_TYPE], |row| {
                    Ok((row.get(0)?, row.get(1)?))
                })?;
            let reserve_count = if terminal { 0 } else { 1 };
            let reserve_bytes = if terminal { 0 } else { MAX_STREAM_EVENT_BYTES as i64 };
            if count >= MAX_STREAM_EVENTS - reserve_count || bytes + data.len() as i64 > MAX_STREAM_BYTES - reserve_bytes {
                return Err("Stored stream exceeds persistence limits".into());
            }
            let next: i64 = tx
                .prepare_cached(
                    "SELECT COALESCE(MAX(log_id),0)+1 FROM session_events WHERE session_id=?",
                )?
                .query_row([&session], |row| row.get(0))?;
            tx
                .prepare_cached(
                    "INSERT INTO session_events(session_id,log_id,type,payload,created_at) VALUES(?,?,?,?,?)",
                )?
                .execute(params![session, next, STREAM_EVENT_TYPE, data, chrono::Utc::now().timestamp_millis()])?;
            if terminal && let Some(turn_id) = turn_id {
                tx.execute("DELETE FROM rust_chat_recovery WHERE session_id=? AND turn_id=?", params![session, turn_id])?;
                // A terminal before request persistence still closes this turn. The
                // terminal's log ID is used as its lifecycle anchor; no request exists.
                tx.execute("INSERT INTO rust_chat_turns(turn_id,session_id,owner_id,state,request_log_id,terminal_log_id) VALUES(?,?,?,'finished',?,?) ON CONFLICT(turn_id) DO UPDATE SET state='finished', terminal_log_id=excluded.terminal_log_id WHERE session_id=excluded.session_id AND owner_id=excluded.owner_id AND state='started'", params![turn_id, session, owner, next, next])?;
            }
            // A provider frame and its manager-thread activity become visible together.
            let activity = match thread_activity {
                Some((thread, event_type)) => {
                    let (activity, todo) = thread.append(&tx, &owner, &session, event, event_type)?;
                    thread.events.map(|publish| (publish, activity, todo))
                }
                None => None,
            };
            tx.commit()?;
            if turn_started && let Some(sink) = project_activity.as_ref() {
                record_project_activity(db, &owner, &session, sink);
            }
            let _ = events.publish_serialized(&session, next, client_data.unwrap_or(data));
            if let Some((publish, activity, todo)) = activity {
                publish(&owner, "thread.activity", activity);
                if let Some(todo) = todo {
                    publish(&owner, "thread.activity", todo);
                }
            }
            Ok(())
        }).await.map_err(|_| "Stream event could not be persisted".into())
    }

    async fn append_event(&self, event: TurnEvent) -> Result<(), String> {
        let start = match &event {
            TurnEvent::User { content } => Some(json!({"type":"request","content":content})),
            // Preserve the turn boundary and reconnect cursor without exposing model-only text.
            TurnEvent::SyntheticUser { notice, .. } => {
                Some(synthetic_request_frame(notice.as_deref()))
            }
            _ => None,
        }
        .map(|mut frame| {
            if let Some(persona) = self.persona.snapshot() {
                frame["persona"] = persona.clone();
            }
            frame.to_string()
        });
        let steering = match &event {
            TurnEvent::Steering { receipt, .. } => Some(receipt.to_string()),
            _ => None,
        };
        if start
            .as_ref()
            .or(steering.as_ref())
            .is_some_and(|data| data.len() > MAX_STREAM_EVENT_BYTES)
        {
            return Err("Stream event exceeds persistence limit".into());
        }
        let submission = start.as_ref().and(self.submission.clone());
        let persona = start.as_ref().map(|_| self.persona.clone());
        let attached_skills = self.attached_skills;
        let payload = if let Some(public) = persona.as_ref().and_then(|p| p.snapshot()) {
            json!({"version":1,"event":event,"persona":public}).to_string()
        } else {
            encode_event_envelope(&event).map_err(|_| "Turn event could not be encoded")?
        };
        if payload.len() > MAX_EVENT_BYTES {
            return Err("Turn event exceeds persistence limit".into());
        }
        let owner = self.owner.clone();
        let session = self.session.clone();
        let events = self.events.clone();
        let turn_id = self.turn_id.clone();
        let project_activity = if start.is_some() {
            self.project_activity.clone()
        } else {
            None
        };
        let client_id = if start.is_some() {
            self.client_message_id.clone()
        } else {
            None
        };
        let recovery = self.recovery.clone();
        // The turn's first entry is the user message, so only the starting append carries segments.
        let segments = if start.is_some() {
            self.display_segments.clone()
        } else {
            None
        };
        self.with_database(move |db| {
            let tx = db.unchecked_transaction()?;
            require_owner(&tx, &owner, &session)?;
            require_native_history(&tx, &session)?;
            if submission.as_ref().is_some_and(|guard|!guard.current(&tx,&owner,&session)) {
                return Err("Chat changed before submission".into());
            }
            if let Some(profile)=persona && !profile.bind(&tx,&owner,&session,attached_skills)? {
                return Err("Chat profile changed before admission".into());
            }
            if start.is_none() && let Some(ref turn_id) = turn_id {
                ensure_lifecycle_schema(&tx)?;
                let active: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM rust_chat_turns WHERE turn_id=? AND session_id=? AND owner_id=? AND state='started')",
                    params![turn_id, session, owner], |row| row.get(0),
                )?;
                if !active { return Err("Chat turn is no longer active".into()); }
            }
            let (count, bytes) = history_usage(&tx, &session, has_fork_messages(&tx)?)?;
            if count >= MAX_HISTORY_EVENTS || bytes.saturating_add(payload.len()) > MAX_HISTORY_BYTES {
                return Err("Stored turn history exceeds migration runtime limits".into());
            }
            // Allocate against every event type to preserve the shared append-only sequence.
            let next: i64 = tx
                .prepare_cached(
                    "SELECT COALESCE(MAX(log_id),0)+1 FROM session_events WHERE session_id=?",
                )?
                .query_row([&session], |row| row.get(0))?;
            let now = chrono::Utc::now();
            // A steering receipt and its model history entry share one transaction.
            // Store the receipt first, so reconnect's stream tail starts after the projected segment.
            let event_id = next + i64::from(steering.is_some());
            tx
                .prepare_cached(
                    "INSERT INTO session_events(session_id,log_id,type,payload,created_at) VALUES(?,?,?,?,?)",
                )?
                .execute(params![session,event_id,EVENT_TYPE,payload,now.timestamp_millis()])?;
            if start.is_some() && let Some(turn_id) = &turn_id {
                ensure_lifecycle_schema(&tx)?;
                tx.execute("INSERT INTO rust_chat_turns(turn_id,session_id,owner_id,state,request_log_id) VALUES(?,?,?,'started',?)", params![turn_id,session,owner,next+1])?;
                if let Some((selection, attempts)) = recovery {
                    tx.execute("INSERT INTO rust_chat_recovery(session_id,turn_id,selection,attempts) VALUES(?,?,?,?)
                        ON CONFLICT(session_id) DO UPDATE SET turn_id=excluded.turn_id, selection=excluded.selection, attempts=excluded.attempts",
                        params![session,turn_id,selection,attempts])?;
                }
            }
            let frame = start.map(|data| (next + 1, data)).or(steering.map(|data| (next, data)));
            if let Some((id, data)) = &frame {
                let (count, bytes): (i64, i64) = tx
                    .prepare_cached(
                        "SELECT count(*),COALESCE(sum(length(CAST(payload AS BLOB))),0) FROM session_events WHERE session_id=? AND type=?",
                    )?
                    .query_row(params![session, STREAM_EVENT_TYPE], |row| {
                        Ok((row.get(0)?, row.get(1)?))
                    })?;
                if count >= MAX_STREAM_EVENTS - 1 || bytes + data.len() as i64 > MAX_STREAM_BYTES - MAX_STREAM_EVENT_BYTES as i64 {
                    return Err("Stored stream exceeds persistence limits".into());
                }
                tx
                    .prepare_cached(
                        "INSERT INTO session_events(session_id,log_id,type,payload,created_at) VALUES(?,?,?,?,?)",
                    )?
                    .execute(params![session,id,STREAM_EVENT_TYPE,data,now.timestamp_millis()])?;
            }
            if let Some(client_id) = &client_id {
                tx.execute_batch(super::chat_projection::CLIENT_IDS_SCHEMA)?;
                let taken: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM messages WHERE id=?1) OR EXISTS(SELECT 1 FROM rust_chat_client_ids WHERE client_id=?1)", [client_id], |row| row.get(0))?;
                if taken { return Err("Client message ID already exists".into()); }
                tx.execute("INSERT INTO rust_chat_client_ids(client_id,session_id,log_id) VALUES(?,?,?)", params![client_id,session,next])?;
            }
            if let Some(segments) = &segments {
                tx.execute_batch(super::chat_projection::USER_SEGMENTS_SCHEMA)?;
                tx.execute("INSERT INTO rust_chat_user_segments(session_id,log_id,segments) VALUES(?,?,?)", params![session,next,segments])?;
            }
            tx.execute("UPDATE sessions SET last_active_at=? WHERE id=? AND user_id=?", params![now.to_rfc3339_opts(chrono::SecondsFormat::Millis,true),session,owner])?;
            super::chat_projection::project_log(&tx,&session)?;
            tx.commit()?;
            if let Some(guard)=submission {guard.confirm_commit();}
            if let Some(sink) = project_activity.as_ref() {
                record_project_activity(db, &owner, &session, sink);
            }
            if let Some((id, data)) = frame { let _ = events.publish_serialized(&session, id, data); }
            Ok(())
        }).await.map_err(|_| "Turn event could not be persisted".into())
    }
}
// Chat activity is best effort. A failed sidebar update cannot hide a committed
// user message or prevent delivery of a committed terminal frame.
fn record_project_activity(
    db: &rusqlite::Connection,
    owner: &str,
    session: &str,
    sink: &crate::services::projects::ProjectActivitySink,
) {
    let project = db
        .query_row(
            "SELECT project_id FROM sessions WHERE id=?1 AND user_id=?2 AND project_id IS NOT NULL",
            params![session, owner],
            |row| row.get::<_, String>(0),
        )
        .optional();
    let result = project.and_then(|project| {
        if let Some(project) = project {
            crate::services::projects::ProjectService::new(db)
                .touch_and_publish(&project, Some(sink))?;
        }
        Ok(())
    });
    if let Err(error) = result {
        eprintln!("Could not record chat project activity: {error}");
    }
}

impl TurnPersistence for SqliteTurnStore {
    /// The application session lease spans this preflight and all subsequent appends.
    /// This is admission under that exclusive lease, not a cross-process reservation.
    fn check_capacity(
        &self,
        events: usize,
        bytes: usize,
        max_event_bytes: usize,
    ) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            if events > MAX_HISTORY_EVENTS
                || bytes > MAX_HISTORY_BYTES
                || max_event_bytes > MAX_EVENT_BYTES
            {
                return Err("Turn batch exceeds persistence limits".into());
            }
            let owner = self.owner.clone();
            let session = self.session.clone();
            self.with_database(move |db| {
                require_owner(db, &owner, &session)?;
                let (count, stored_bytes) = history_usage(db, &session, has_fork_messages(db)?)?;
                if count.saturating_add(events) > MAX_HISTORY_EVENTS
                    || stored_bytes.saturating_add(bytes) > MAX_HISTORY_BYTES
                {
                    return Err("Stored turn history has insufficient capacity".into());
                }
                Ok(())
            })
            .await
            .map_err(|_| "Turn batch could not be admitted".into())
        })
    }
    fn check_authority(&self) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            let thread = self.thread_activity.clone();
            let failure = if thread.is_some() {
                "Thread turn is no longer active"
            } else {
                "Turn is no longer active"
            };
            let (owner, session) = (self.owner.clone(), self.session.clone());
            self.with_database(move |db| {
                require_owner(db, &owner, &session)?;
                if let Some(thread) = thread {
                    thread.require_running(db, &owner, &session)?;
                }
                Ok(())
            })
            .await
            .map_err(|_| failure.into())
        })
    }

    fn append(&self, event: TurnEvent) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(self.append_event(event))
    }
    fn save_history_checkpoint(
        &self,
        checkpoint: GeneratedCheckpoint,
        cancellation: ProcessCancellation,
    ) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            let _ = self.save_checkpoint(checkpoint, cancellation).await;
        })
    }
}
// Runtime-private metadata: no production schema version is claimed by this opt-in runtime.
fn ensure_lifecycle_schema(db: &rusqlite::Connection) -> Result<(), crate::routes::auth::Error> {
    let installed: bool = db
        .prepare_cached(
            "SELECT count(*)=4 FROM main.sqlite_schema WHERE
         (type='table' AND name IN ('rust_chat_turns','rust_chat_recovery')) OR
         (type='index' AND name IN ('rust_chat_turns_active','rust_chat_turns_recent'))",
        )?
        .query_row([], |row| row.get(0))?;
    if installed {
        return Ok(());
    }
    db.execute_batch("CREATE TABLE IF NOT EXISTS rust_chat_turns (turn_id TEXT PRIMARY KEY, session_id TEXT NOT NULL, owner_id TEXT NOT NULL, state TEXT NOT NULL, request_log_id INTEGER NOT NULL, terminal_log_id INTEGER); CREATE UNIQUE INDEX IF NOT EXISTS rust_chat_turns_active ON rust_chat_turns(session_id) WHERE state='started';
        CREATE INDEX IF NOT EXISTS rust_chat_turns_recent ON rust_chat_turns(session_id,owner_id,request_log_id DESC);
        CREATE TABLE IF NOT EXISTS rust_chat_recovery (
            session_id TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,
            turn_id TEXT NOT NULL REFERENCES rust_chat_turns(turn_id),
            selection TEXT NOT NULL,
            attempts INTEGER NOT NULL
        );")?;
    Ok(())
}

/// Read only the last owner-bound lifecycle row and its terminal event.
/// Older databases may have no native turns yet. A half-recorded turn is
/// interrupted unless a live stream supersedes this durable snapshot.
pub(crate) fn latest_turn_state(
    db: &Connection,
    owner: &str,
    session: &str,
) -> rusqlite::Result<Option<&'static str>> {
    if !db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='rust_chat_turns' AND type='table')",
        [],
        |row| row.get::<_, bool>(0),
    )? {
        return Ok(None);
    }
    let latest:Option<(String,Option<String>)>=db.query_row(
        "SELECT t.state, e.payload FROM rust_chat_turns t LEFT JOIN session_events e ON e.session_id=t.session_id AND e.log_id=t.terminal_log_id AND e.type=?3
          WHERE t.session_id=?1 AND t.owner_id=?2 ORDER BY t.request_log_id DESC LIMIT 1",
        params![session,owner,STREAM_EVENT_TYPE],|row|Ok((row.get(0)?,row.get(1)?))).optional()?;
    Ok(latest.map(|(state, event)| match state.as_str() {
        "started" => "started",
        "finished" => {
            let value = event
                .and_then(|payload| serde_json::from_str::<Value>(&payload).ok())
                .unwrap_or_default();
            match value["type"].as_str() {
                Some("error") => "failed",
                Some("done") if value["cancelled"] != true => "completed",
                _ => "interrupted",
            }
        }
        _ => "interrupted",
    }))
}

pub(crate) struct RestartCandidate {
    pub session_id: String,
    pub turn_id: String,
    pub owner: crate::security::http_auth::AuthUser,
    pub selection: String,
    pub attempts: i64,
}

const PENDING_CHAT: &str = "t.state='interrupted' AND s.status='active' AND t.owner_id=s.user_id";

pub(crate) fn list_restart_candidates(
    db: &Connection,
    after: Option<&str>,
) -> rusqlite::Result<Vec<RestartCandidate>> {
    let mut statement = db.prepare(&format!(
        "SELECT r.session_id, r.turn_id, u.id, u.username, r.selection, r.attempts
         FROM rust_chat_recovery r JOIN rust_chat_turns t ON t.turn_id=r.turn_id
         JOIN sessions s ON s.id=r.session_id JOIN users u ON u.id=s.user_id
         WHERE {PENDING_CHAT} AND r.attempts < ?2 AND (?1 IS NULL OR r.session_id > ?1)
         ORDER BY r.session_id LIMIT 32"
    ))?;
    statement
        .query_map(
            params![after, super::execution_sessions::MAX_RESTART_ATTEMPTS],
            |row| {
                Ok(RestartCandidate {
                    session_id: row.get(0)?,
                    turn_id: row.get(1)?,
                    owner: crate::security::http_auth::AuthUser {
                        id: row.get(2)?,
                        username: row.get(3)?,
                    },
                    selection: row.get(4)?,
                    attempts: row.get(5)?,
                })
            },
        )?
        .collect()
}

pub(crate) fn claim_restart(
    db: &Connection,
    candidate: &RestartCandidate,
) -> rusqlite::Result<bool> {
    Ok(db.execute(&format!(
        "UPDATE rust_chat_recovery AS r SET attempts=attempts+1
         WHERE r.session_id=?1 AND r.turn_id=?2 AND r.attempts=?3 AND r.attempts < ?5
         AND EXISTS (SELECT 1 FROM rust_chat_turns t JOIN sessions s ON s.id=t.session_id
                     WHERE t.turn_id=r.turn_id AND t.session_id=r.session_id AND t.owner_id=?4 AND {PENDING_CHAT})"
    ), params![candidate.session_id, candidate.turn_id, candidate.attempts, candidate.owner.id,
               super::execution_sessions::MAX_RESTART_ATTEMPTS])? == 1)
}

/// Close the last tool batch with an explicit unknown outcome for each missing result.
/// A crash can happen after an effect but before its result is committed.
pub(crate) fn record_interrupted_tools(db: &Connection, session: &str) -> Result<(), Error> {
    let mut statement = db.prepare(
        "SELECT CASE WHEN length(CAST(payload AS BLOB)) <= ?3 THEN payload END
         FROM session_events WHERE session_id=?1 AND type=?2 ORDER BY log_id DESC LIMIT 129",
    )?;
    let mut rows = statement.query(params![session, EVENT_TYPE, MAX_EVENT_BYTES as i64])?;
    let mut recorded = std::collections::HashSet::new();
    let calls = loop {
        let Some(row) = rows.next()? else {
            return Ok(());
        };
        let Some(payload) = row.get::<_, Option<String>>(0)? else {
            return Ok(());
        };
        let Ok(value) = serde_json::from_str::<Value>(&payload) else {
            return Ok(());
        };
        if value["version"] != 1 {
            return Ok(());
        }
        match serde_json::from_value::<TurnEvent>(value["event"].clone()) {
            Ok(TurnEvent::Tool { tool_call_id, .. }) => {
                recorded.insert(tool_call_id);
            }
            Ok(TurnEvent::Assistant { tool_calls, .. }) => break tool_calls,
            _ => return Ok(()),
        }
    };
    drop(rows);
    let start: i64 = db.query_row(
        "SELECT COALESCE(MAX(log_id),0)+1 FROM session_events WHERE session_id=?",
        [session],
        |row| row.get(0),
    )?;
    let now = chrono::Utc::now().timestamp_millis();
    for (offset, call) in calls
        .into_iter()
        .filter(|call| !recorded.contains(&call.id))
        .enumerate()
    {
        let next = start + offset as i64;
        let result = ToolResult::message(
            false,
            "Gateway restarted before the tool result was recorded. The outcome is unknown. Verify any side effects before retrying.",
        );
        let payload = encode_event_envelope(&TurnEvent::Tool {
            tool_call_id: call.id,
            name: call.function.name,
            result,
        })?;
        db.execute("INSERT INTO session_events(session_id,log_id,type,payload,created_at) VALUES(?,?,?,?,?)",
            params![session, next, EVENT_TYPE, payload, now])?;
    }
    Ok(())
}

/// Resolve abandoned turns before accepting requests. Each bounded transaction commits
/// an interruption frame and state together; no provider or tool is invoked.
#[cfg(test)]
async fn reconcile_startup(auth: &AuthState) -> Result<(), crate::routes::auth::Error> {
    reconcile_startup_inner(auth, None).await
}
pub(crate) async fn reconcile_startup_owned(
    auth: &AuthState,
    owner: Arc<dyn Send + Sync>,
) -> Result<(), crate::routes::auth::Error> {
    reconcile_startup_inner(auth, Some(owner)).await
}
async fn reconcile_startup_inner(
    auth: &AuthState,
    owner: Option<Arc<dyn Send + Sync>>,
) -> Result<(), crate::routes::auth::Error> {
    const BATCH: usize = 128;
    const MAX_BATCHES: usize = 32;
    for _ in 0..MAX_BATCHES {
        let job_owner = owner.clone();
        let count = auth.with_database(move |db| {
            let _owner = job_owner;
            let tx = db.unchecked_transaction()?;
            ensure_lifecycle_schema(&tx)?;
            let turns = {
                let mut statement = tx.prepare("SELECT turn_id,session_id,owner_id FROM rust_chat_turns WHERE state='started' ORDER BY rowid LIMIT ?")?;
                let rows = statement.query_map([BATCH as i64], |row| Ok((row.get::<_,String>(0)?,row.get::<_,String>(1)?,row.get::<_,String>(2)?)))?;
                rows.collect::<rusqlite::Result<Vec<_>>>()?
            };
            for (turn, session, owner) in &turns {
                // A transferred, archived or deleted session must not receive the old owner's frame.
                let owned: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM sessions WHERE id=? AND user_id=? AND status='active')", params![session,owner], |row| row.get(0))?;
                let terminal = if owned {
                    record_interrupted_tools(&tx, session)?;
                    let next: i64 = tx.query_row("SELECT COALESCE(MAX(log_id),0)+1 FROM session_events WHERE session_id=?", [session], |row| row.get(0))?;
                    let data = json!({"type":"error","message":"Chat turn interrupted by gateway restart"}).to_string();
                    tx.execute("INSERT INTO session_events(session_id,log_id,type,payload,created_at) VALUES(?,?,?,?,?)", params![session,next,STREAM_EVENT_TYPE,data,chrono::Utc::now().timestamp_millis()])?;
                    Some(next)
                } else { None };
                tx.execute("UPDATE rust_chat_turns SET state='interrupted',terminal_log_id=? WHERE turn_id=? AND state='started'", params![terminal,turn])?;
            }
            tx.commit()?;
            Ok(turns.len())
        }).await?;
        if count < BATCH {
            return Ok(());
        }
    }
    // Fail closed if the bounded startup budget was exhausted. Already committed
    // batches remain idempotent and the next startup can continue reconciliation.
    let remaining: bool = auth
        .with_database(move |db| {
            let _owner = owner;
            Ok(db.query_row(
                "SELECT EXISTS(SELECT 1 FROM rust_chat_turns WHERE state='started')",
                [],
                |row| row.get(0),
            )?)
        })
        .await?;
    if remaining {
        Err("Chat recovery exceeds startup budget; restart to continue".into())
    } else {
        Ok(())
    }
}

fn require_owner(
    db: &rusqlite::Connection,
    owner: &str,
    session: &str,
) -> Result<(), crate::routes::auth::Error> {
    let found = db
        .prepare_cached("SELECT 1 FROM sessions WHERE id=? AND user_id=? AND status='active'")?
        .query_row(params![session, owner], |_| Ok(()))
        .optional()?;
    found.ok_or_else(|| "Active session is unavailable".into())
}

#[cfg(test)]
mod tests {
    #[test]
    fn direct_envelope_preserves_raw_utf16_and_v1_shape() {
        use super::encode_event_envelope;
        use crate::contracts::bounded_json::Utf16Text;
        #[derive(serde::Serialize)]
        struct Fixture {
            message: Utf16Text,
        }
        let encoded = encode_event_envelope(&Fixture {
            message: Utf16Text(vec![0xd800]),
        })
        .unwrap();
        assert_eq!(encoded, r#"{"version":1,"event":{"message":"\ud800"}}"#);
        let ordinary = super::TurnEvent::User {
            content: "hello 😀".into(),
        };
        let actual = encode_event_envelope(&ordinary).unwrap();
        let previous =
            serde_json::to_string(&serde_json::json!({"version": 1, "event": ordinary})).unwrap();
        assert_eq!(actual, previous);
    }
    use super::*;
    use crate::runtime::chat_events::{Frame, Message};
    use crate::{
        db,
        providers::openai_stream::{OpenAiFunction, OpenAiToolCall},
        security::consent_executor::ToolResult,
    };
    use std::path::{Path, PathBuf};
    fn artifact_database() -> PathBuf {
        let directory = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/gateway-rust/chat-store")
            .join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&directory).unwrap();
        directory.join("turns.sqlite")
    }
    fn open(path: &Path) -> AuthState {
        let db = db::open_database(path).unwrap();
        db::migrate_database(&db).unwrap();
        db.execute("INSERT OR IGNORE INTO sessions(id,user_id,created_at,last_active_at,status) VALUES('session','owner','2026-10-21T00:00:00Z','2026-10-21T00:00:00Z','active')", []).unwrap();
        AuthState::new(db, "fixture-secret".into()).unwrap()
    }
    fn store(auth: &AuthState) -> SqliteTurnStore {
        SqliteTurnStore::new(auth.clone(), "owner".into(), "session".into()).unwrap()
    }
    #[tokio::test]
    async fn tool_activity_write_and_stream_frame_roll_back_together() {
        let auth = open(&artifact_database());
        auth.with_database(|db| {
            db.execute_batch("INSERT INTO agent_threads(id,user_id,session_id,title,provider_id,status,created_at,updated_at) VALUES('t','owner','session','Thread','p','running','now','now');
                CREATE TRIGGER reject_thread_tool BEFORE INSERT ON agent_thread_activities BEGIN SELECT RAISE(ABORT, 'fixture write failure'); END;")?;
            Ok(())
        }).await.unwrap();
        let (send, mut received) = tokio::sync::mpsc::unbounded_channel();
        let publish: RepositoryEventSink = Arc::new(move |owner, kind, event| {
            send.send((owner.to_owned(), kind.to_owned(), event))
                .unwrap();
        });
        let adapter = store(&auth).with_thread_turn(
            "t".into(),
            ProcessCancellation::default(),
            Some(publish),
        );
        adapter
            .append(TurnEvent::User {
                content: "use a tool".into(),
            })
            .await
            .unwrap();
        let start =
            json!({"type":"tool_start","call_id":"a","tool":"file.read","args":{"path":"a"}});
        assert!(adapter.append_stream_event(start.clone()).await.is_err());
        let metadata = json!({"type":"activity","sessionId":"session","kind":"session_info_update",
            "summary":"session_info_update","payload":{"sessionUpdate":"session_info_update","title":"Fixture"}});
        assert!(adapter.append_stream_event(metadata.clone()).await.is_err());
        let counts = || {
            auth.with_database(|db| {
                Ok::<_, crate::routes::auth::Error>((
                    db.query_row(
                        "SELECT count(*) FROM session_events WHERE type='rust.chat.stream'",
                        [],
                        |row| row.get::<_, i64>(0),
                    )?,
                    db.query_row("SELECT count(*) FROM agent_thread_activities", [], |row| {
                        row.get::<_, i64>(0)
                    })?,
                ))
            })
        };
        assert_eq!(counts().await.unwrap(), (1, 0));
        assert!(received.try_recv().is_err());

        auth.with_database(|db| {
            db.execute_batch("DROP TRIGGER reject_thread_tool")?;
            Ok(())
        })
        .await
        .unwrap();
        let foreign = json!({"type":"tool.start","sessionId":"other","tool":"Read","callId":"a"});
        assert!(adapter.append_stream_event(foreign).await.is_err());
        assert_eq!(counts().await.unwrap(), (1, 0));
        assert!(received.try_recv().is_err());

        adapter.append_stream_event(start).await.unwrap();
        let (owner, kind, event) = received.try_recv().unwrap();
        assert_eq!(
            (owner.as_str(), kind.as_str()),
            ("owner", "thread.activity")
        );
        assert_eq!(event["activity"]["kind"], "tool.start");
        assert_eq!(counts().await.unwrap(), (2, 1));

        let result = json!({"type":"tool.result","sessionId":"session","callId":"a",
            "tool":"Read","ok":true,"message":"read","data":{"items":[]}});
        auth.with_database(|db| {
            db.execute_batch(
                "CREATE TRIGGER reject_thread_todo BEFORE INSERT ON agent_thread_activities
                WHEN NEW.kind = 'todo' BEGIN SELECT RAISE(ABORT, 'fixture todo failure'); END;",
            )?;
            Ok(())
        })
        .await
        .unwrap();
        assert!(adapter.append_stream_event(result.clone()).await.is_err());
        assert_eq!(counts().await.unwrap(), (2, 1));
        assert!(received.try_recv().is_err());

        auth.with_database(|db| {
            db.execute_batch(
                "DROP TRIGGER reject_thread_todo;
                UPDATE agent_threads SET status='interrupted' WHERE id='t'",
            )?;
            Ok(())
        })
        .await
        .unwrap();
        assert!(adapter.check_authority().await.is_err());
        assert!(adapter.append_stream_event(result).await.is_err());
        assert!(adapter.append_stream_event(metadata).await.is_err());
        assert_eq!(counts().await.unwrap(), (2, 1));
        assert!(received.try_recv().is_err());
        auth.shutdown().await.unwrap();
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn cancelled_caller_keeps_database_lock_until_started_job_finishes() {
        let path = artifact_database();
        let owner = Arc::new(
            std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(&path)
                .unwrap(),
        );
        owner.try_lock().unwrap();
        let auth = open(&path);
        let adapter = store(&auth).with_database_owner(Some(owner.clone()));
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let task = tokio::spawn(async move {
            adapter
                .with_database(move |_| {
                    started_tx.send(()).unwrap();
                    release_rx.recv().unwrap();
                    Ok(())
                })
                .await
        });
        tokio::task::spawn_blocking(move || {
            started_rx
                .recv_timeout(std::time::Duration::from_secs(5))
                .unwrap()
        })
        .await
        .unwrap();
        drop(owner);
        task.abort();
        let _ = task.await;
        let contender = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        assert!(contender.try_lock().is_err());
        release_tx.send(()).unwrap();
        // Drain the worker after the in-flight job before checking release.
        auth.with_database(|_| Ok(())).await.unwrap();
        // A concurrent test can fork while the lock is held. The child retains
        // the descriptor until exec closes it, even after the worker drops it.
        tokio::time::timeout(std::time::Duration::from_secs(2), async {
            loop {
                match contender.try_lock() {
                    Ok(()) => break,
                    Err(std::fs::TryLockError::WouldBlock) => {
                        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                    }
                    Err(error) => panic!("failed to acquire released database lock: {error}"),
                }
            }
        })
        .await
        .expect("the completed job must release the database lock");
        auth.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn failed_request_transaction_leaves_no_lifecycle_or_history() {
        let auth = open(Path::new(":memory:"));
        auth.with_database(|db| {
            db.execute_batch("CREATE TRIGGER reject_request BEFORE INSERT ON session_events WHEN NEW.type='rust.chat.stream' BEGIN SELECT RAISE(ABORT, 'injected'); END;")?;
            Ok(())
        }).await.unwrap();
        assert!(
            store(&auth)
                .with_turn()
                .append(TurnEvent::User {
                    content: "one".into()
                })
                .await
                .is_err()
        );
        let history: i64 = auth
            .with_database(|db| {
                Ok(db.query_row("SELECT count(*) FROM session_events", [], |r| r.get(0))?)
            })
            .await
            .unwrap();
        assert_eq!(history, 0);
        reconcile_startup(&auth).await.unwrap();
        let turns: i64 = auth
            .with_database(|db| {
                Ok(db.query_row("SELECT count(*) FROM rust_chat_turns", [], |r| r.get(0))?)
            })
            .await
            .unwrap();
        assert_eq!(turns, 0);
        auth.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn lifecycle_recovery_is_atomic_idempotent_and_does_not_repeat_work() {
        let path = artifact_database();
        let auth = open(&path);
        let first = store(&auth).with_turn();
        first
            .append(TurnEvent::User {
                content: "hello".into(),
            })
            .await
            .unwrap();
        first
            .append_stream_event(json!({"type":"token","content":"partial"}))
            .await
            .unwrap();
        // A second admission cannot overwrite an unresolved turn.
        assert!(
            store(&auth)
                .with_turn()
                .append(TurnEvent::User {
                    content: "duplicate".into()
                })
                .await
                .is_err()
        );
        auth.shutdown().await.unwrap();
        let restarted = open(&path);
        reconcile_startup(&restarted).await.unwrap();
        reconcile_startup(&restarted).await.unwrap();
        let (states, frames): (Vec<(String, Option<i64>)>, Vec<String>) = restarted.with_database(|db| {
            let mut state = db.prepare("SELECT state,terminal_log_id FROM rust_chat_turns")?;
            let states = state.query_map([], |r| Ok((r.get(0)?,r.get(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
            let mut stream = db.prepare("SELECT payload FROM session_events WHERE type='rust.chat.stream' ORDER BY log_id")?;
            let frames = stream.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
            Ok((states,frames))
        }).await.unwrap();
        assert_eq!(states, vec![("interrupted".into(), Some(4))]);
        assert_eq!(frames.len(), 3);
        assert_eq!(
            serde_json::from_str::<Value>(&frames[2]).unwrap()["type"],
            "error"
        );
        assert_eq!(store(&restarted).load().await.unwrap().len(), 1);
        restarted.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn closed_turn_rejects_late_and_duplicate_frames() {
        let auth = open(Path::new(":memory:"));
        let turn = store(&auth).with_turn();
        turn.append(TurnEvent::User {
            content: "hello".into(),
        })
        .await
        .unwrap();
        turn.append(TurnEvent::Assistant {
            content: "on time".into(),
            thinking: String::new(),
            tool_calls: vec![],
        })
        .await
        .unwrap();
        turn.append_stream_terminal(json!({"type":"done"}))
            .await
            .unwrap();
        assert!(
            turn.append_stream_event(json!({"type":"token","content":"late"}))
                .await
                .is_err()
        );
        assert!(
            turn.append_stream_terminal(json!({"type":"error"}))
                .await
                .is_err()
        );
        let late = TurnEvent::Assistant {
            content: "late".into(),
            thinking: String::new(),
            tool_calls: vec![],
        };
        assert!(turn.append(late.clone()).await.is_err());
        let (count, state): (i64, String) = auth
            .with_database(|db| {
                Ok((
                    db.query_row(
                        "SELECT count(*) FROM session_events WHERE type='rust.chat.stream'",
                        [],
                        |r| r.get(0),
                    )?,
                    db.query_row("SELECT state FROM rust_chat_turns", [], |r| r.get(0))?,
                ))
            })
            .await
            .unwrap();
        assert_eq!((count, state.as_str()), (2, "finished"));
        // Startup interruption also closes the recorded turn to stale writers.
        let interrupted = store(&auth).with_turn();
        interrupted
            .append(TurnEvent::User {
                content: "restart".into(),
            })
            .await
            .unwrap();
        reconcile_startup(&auth).await.unwrap();
        assert!(
            interrupted
                .append_stream_event(json!({"type":"token","content":"late"}))
                .await
                .is_err()
        );
        assert!(
            interrupted
                .append_stream_terminal(json!({"type":"done"}))
                .await
                .is_err()
        );
        assert!(interrupted.append(late.clone()).await.is_err());
        // A failure before request persistence still has a deliverable terminal.
        let early = store(&auth).with_turn();
        assert!(
            early
                .append_stream_event(json!({"type":"token"}))
                .await
                .is_err()
        );
        assert!(early.append(late).await.is_err());
        early
            .append_stream_terminal(json!({"type":"error"}))
            .await
            .unwrap();
        assert!(
            early
                .append_stream_terminal(json!({"type":"error"}))
                .await
                .is_err()
        );
        assert!(
            early
                .append(TurnEvent::User {
                    content: "delayed".into()
                })
                .await
                .is_err()
        );
        auth.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn terminal_and_state_commit_together_and_transfer_is_not_exposed() {
        let auth = open(Path::new(":memory:"));
        let first = store(&auth).with_turn();
        first
            .append(TurnEvent::User {
                content: "one".into(),
            })
            .await
            .unwrap();
        auth.with_database(|db| {
            db.execute_batch("CREATE TRIGGER reject_finish BEFORE UPDATE ON rust_chat_turns WHEN NEW.state='finished' BEGIN SELECT RAISE(ABORT, 'injected'); END;")?;
            Ok(())
        }).await.unwrap();
        assert!(
            first
                .append_stream_terminal(json!({"type":"done"}))
                .await
                .is_err()
        );
        let count: i64 = auth
            .with_database(|db| {
                Ok(db.query_row(
                    "SELECT count(*) FROM session_events WHERE type='rust.chat.stream'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .await
            .unwrap();
        assert_eq!(count, 1);
        auth.with_database(|db| { db.execute_batch("DROP TRIGGER reject_finish; UPDATE sessions SET user_id='other' WHERE id='session';")?; Ok(()) }).await.unwrap();
        reconcile_startup(&auth).await.unwrap();
        let (state, terminal): (String, Option<i64>) = auth
            .with_database(|db| {
                Ok(db.query_row(
                    "SELECT state,terminal_log_id FROM rust_chat_turns",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?)
            })
            .await
            .unwrap();
        assert_eq!(state, "interrupted");
        assert_eq!(terminal, None);
        auth.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn recovery_failure_rolls_back_terminal_and_state() {
        let auth = open(Path::new(":memory:"));
        store(&auth)
            .with_turn()
            .append(TurnEvent::User {
                content: "one".into(),
            })
            .await
            .unwrap();
        auth.with_database(|db| {
            db.execute_batch("CREATE TRIGGER reject_recovery BEFORE UPDATE ON rust_chat_turns WHEN NEW.state='interrupted' BEGIN SELECT RAISE(ABORT, 'injected'); END;")?;
            Ok(())
        }).await.unwrap();
        assert!(reconcile_startup(&auth).await.is_err());
        let (state, count): (String, i64) = auth
            .with_database(|db| {
                Ok((
                    db.query_row("SELECT state FROM rust_chat_turns", [], |r| r.get(0))?,
                    db.query_row(
                        "SELECT count(*) FROM session_events WHERE type='rust.chat.stream'",
                        [],
                        |r| r.get(0),
                    )?,
                ))
            })
            .await
            .unwrap();
        assert_eq!(state, "started");
        assert_eq!(count, 1);
        auth.with_database(|db| {
            db.execute_batch("DROP TRIGGER reject_recovery")?;
            Ok(())
        })
        .await
        .unwrap();
        reconcile_startup(&auth).await.unwrap();
        let (state, count): (String, i64) = auth
            .with_database(|db| {
                Ok((
                    db.query_row("SELECT state FROM rust_chat_turns", [], |r| r.get(0))?,
                    db.query_row(
                        "SELECT count(*) FROM session_events WHERE type='rust.chat.stream'",
                        [],
                        |r| r.get(0),
                    )?,
                ))
            })
            .await
            .unwrap();
        assert_eq!(state, "interrupted");
        assert_eq!(count, 2);
        auth.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn completed_turn_is_not_reconciled() {
        let auth = open(Path::new(":memory:"));
        let turn = store(&auth).with_turn();
        turn.append(TurnEvent::User {
            content: "one".into(),
        })
        .await
        .unwrap();
        turn.append_stream_terminal(json!({"type":"done"}))
            .await
            .unwrap();
        reconcile_startup(&auth).await.unwrap();
        let (state, count): (String, i64) = auth
            .with_database(|db| {
                Ok((
                    db.query_row("SELECT state FROM rust_chat_turns", [], |r| r.get(0))?,
                    db.query_row(
                        "SELECT count(*) FROM session_events WHERE type='rust.chat.stream'",
                        [],
                        |r| r.get(0),
                    )?,
                ))
            })
            .await
            .unwrap();
        assert_eq!(state, "finished");
        assert_eq!(count, 2);
        auth.shutdown().await.unwrap();
    }
    #[tokio::test]
    async fn failed_terminal_write_and_restart_do_not_imply_live_stream() {
        let path = artifact_database();
        let auth = open(&path);
        let adapter = store(&auth);
        adapter
            .append(TurnEvent::User {
                content: "hello".into(),
            })
            .await
            .unwrap();
        adapter
            .append_stream_event(json!({"type":"token","content":"partial"}))
            .await
            .unwrap();
        auth.with_database(|db| {
            db.execute_batch("CREATE TRIGGER reject_terminal BEFORE INSERT ON session_events WHEN NEW.type='rust.chat.stream' BEGIN SELECT RAISE(ABORT, 'injected failure'); END;")?;
            Ok(())
        }).await.unwrap();
        assert!(
            adapter
                .append_stream_terminal(json!({"type":"done"}))
                .await
                .is_err()
        );
        auth.shutdown().await.unwrap();

        let restarted = open(&path);
        let snapshot = super::super::chat_projection::project_messages(
            restarted.clone(),
            "owner".into(),
            "session".into(),
            None,
            None,
        )
        .await
        .unwrap();
        assert_eq!(snapshot["streaming"], false);
        assert_eq!(snapshot["messages"][1]["content"], "partial");
        assert_eq!(snapshot["seq"], 3);
        assert!(
            super::super::chat_projection::project_messages(
                restarted.clone(),
                "other".into(),
                "session".into(),
                None,
                None,
            )
            .await
            .is_err()
        );
        assert_eq!(store(&restarted).load().await.unwrap().len(), 1);
        restarted.shutdown().await.unwrap();
    }
    #[tokio::test]
    async fn stream_events_are_owner_checked_durable_and_separate_from_history() {
        let path = artifact_database();
        let auth = open(&path);
        let bus = EventBus::new();
        let (mut receiver, _) = bus.subscribe("session", "owner").unwrap();
        let adapter = store(&auth).with_events(bus.clone());
        let other = SqliteTurnStore::new(auth.clone(), "other".into(), "session".into())
            .unwrap()
            .with_events(bus);
        assert!(
            other
                .append_stream_event(json!({"type":"token","content":"no"}))
                .await
                .is_err()
        );
        assert!(
            adapter
                .append_stream_event(json!({"content":"missing type"}))
                .await
                .is_err()
        );
        assert!(
            adapter
                .append_stream_event(
                    json!({"type":"token","content":"x".repeat(MAX_STREAM_EVENT_BYTES)})
                )
                .await
                .is_err()
        );
        adapter
            .append_stream_event(json!({"type":"token","content":"yes"}))
            .await
            .unwrap();
        let Message::Durable(frame) = receiver.try_recv().unwrap() else {
            panic!("expected durable frame")
        };
        assert_eq!(frame.log_id, 1);
        assert_eq!(
            serde_json::from_str::<Value>(&frame.data).unwrap()["content"],
            "yes"
        );
        assert!(adapter.load().await.unwrap().is_empty());
        auth.shutdown().await.unwrap();
        let restarted = open(&path);
        let payload: String = restarted
            .with_database(|db| {
                Ok(db.query_row(
                    "SELECT payload FROM session_events WHERE session_id='session' AND type=?",
                    [STREAM_EVENT_TYPE],
                    |row| row.get(0),
                )?)
            })
            .await
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&payload).unwrap()["content"],
            "yes"
        );
        restarted.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn user_history_and_request_frame_commit_together() {
        let auth = open(Path::new(":memory:"));
        let bus = EventBus::new();
        let (mut receiver, _) = bus.subscribe("session", "owner").unwrap();
        let adapter = store(&auth).with_events(bus);
        adapter
            .append(TurnEvent::User {
                content: "history".into(),
            })
            .await
            .unwrap();
        let Message::Durable(start) = receiver.try_recv().unwrap() else {
            panic!("expected request")
        };
        assert_eq!(start.log_id, 2);
        assert_eq!(
            serde_json::from_str::<Value>(&start.data).unwrap()["content"],
            "history"
        );
        adapter
            .append_stream_event(json!({"type":"token","content":"visible"}))
            .await
            .unwrap();
        let Message::Durable(frame) = receiver.try_recv().unwrap() else {
            panic!("expected durable frame")
        };
        assert_eq!(frame.log_id, 3);
        assert_eq!(
            serde_json::from_str::<Value>(&frame.data).unwrap()["content"],
            "visible"
        );
        auth.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn full_stream_rejects_without_deleting_or_publishing() {
        let auth = open(Path::new(":memory:"));
        let bus = EventBus::new();
        let (mut receiver, _) = bus.subscribe("session", "owner").unwrap();
        let adapter = store(&auth).with_events(bus);
        auth.with_database(|db| {
            let tx = db.unchecked_transaction()?;
            {
                let mut insert = tx.prepare("INSERT INTO session_events(session_id,log_id,type,payload,created_at) VALUES('session',?,?,?,0)")?;
                for id in 1..=MAX_STREAM_EVENTS {
                    insert.execute(params![id, STREAM_EVENT_TYPE, r#"{"type":"token"}"#])?;
                }
            }
            tx.commit()?;
            Ok(())
        }).await.unwrap();
        assert!(
            adapter
                .append_stream_terminal(json!({"type":"done"}))
                .await
                .is_err()
        );
        assert!(matches!(
            receiver.try_recv(),
            Err(tokio::sync::broadcast::error::TryRecvError::Empty)
        ));
        let (count, first, last): (i64, i64, i64) = auth.with_database(|db| {
            Ok(db.query_row("SELECT count(*),min(log_id),max(log_id) FROM session_events WHERE session_id='session' AND type=?", [STREAM_EVENT_TYPE], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?)
        }).await.unwrap();
        assert_eq!(
            (count, first, last),
            (MAX_STREAM_EVENTS, 1, MAX_STREAM_EVENTS)
        );
        auth.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn stream_reserves_terminal_slot_and_preflight_checks_ownership() {
        let auth = open(Path::new(":memory:"));
        let bus = EventBus::new();
        let (mut receiver, _) = bus.subscribe("session", "owner").unwrap();
        let adapter = store(&auth).with_events(bus);
        assert!(adapter.check_stream_capacity().await.is_ok());
        let other = SqliteTurnStore::new(auth.clone(), "other".into(), "session".into()).unwrap();
        assert!(other.check_stream_capacity().await.is_err());
        assert!(
            adapter
                .append_stream_event(json!({"type":"done"}))
                .await
                .is_err()
        );
        assert!(
            adapter
                .append_stream_terminal(json!({"type":"token"}))
                .await
                .is_err()
        );
        auth.with_database(|db| {
            let tx = db.unchecked_transaction()?;
            {
                let mut insert = tx.prepare("INSERT INTO session_events(session_id,log_id,type,payload,created_at) VALUES('session',?,?,?,0)")?;
                for id in 1..MAX_STREAM_EVENTS {
                    insert.execute(params![id, STREAM_EVENT_TYPE, r#"{"type":"token"}"#])?;
                }
            }
            tx.commit()?;
            Ok(())
        }).await.unwrap();
        assert!(adapter.check_stream_capacity().await.is_err());
        assert!(
            adapter
                .append_stream_event(json!({"type":"token"}))
                .await
                .is_err()
        );
        assert!(matches!(
            receiver.try_recv(),
            Err(tokio::sync::broadcast::error::TryRecvError::Empty)
        ));
        adapter
            .append_stream_terminal(json!({"type":"error"}))
            .await
            .unwrap();
        let Message::Durable(Frame { log_id, .. }) = receiver.try_recv().unwrap() else {
            panic!("expected durable frame")
        };
        assert_eq!(log_id, MAX_STREAM_EVENTS);
        assert!(
            adapter
                .append_stream_terminal(json!({"type":"done"}))
                .await
                .is_err()
        );
        auth.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn stream_byte_limit_preserves_terminal_reserve() {
        let auth = open(Path::new(":memory:"));
        let adapter = store(&auth);
        auth.with_database(|db| {
            let empty = serde_json::to_string(&json!({"type":"token","content":""}))?;
            let payload = serde_json::to_string(&json!({"type":"token","content":"x".repeat(MAX_STREAM_EVENT_BYTES - empty.len())}))?;
            assert_eq!(payload.len(), MAX_STREAM_EVENT_BYTES);
            let tx = db.unchecked_transaction()?;
            {
                let mut insert = tx.prepare("INSERT INTO session_events(session_id,log_id,type,payload,created_at) VALUES('session',?,?,?,0)")?;
                for id in 1..=(MAX_STREAM_BYTES / MAX_STREAM_EVENT_BYTES as i64 - 1) {
                    insert.execute(params![id, STREAM_EVENT_TYPE, payload])?;
                }
            }
            tx.commit()?;
            Ok(())
        }).await.unwrap();
        assert!(adapter.check_stream_capacity().await.is_err());
        assert!(
            adapter
                .append_stream_event(json!({"type":"token"}))
                .await
                .is_err()
        );
        adapter
            .append_stream_terminal(json!({"type":"error"}))
            .await
            .unwrap();
        let bytes: i64 = auth.with_database(|db| {
            Ok(db.query_row("SELECT sum(length(CAST(payload AS BLOB))) FROM session_events WHERE session_id='session' AND type=?", [STREAM_EVENT_TYPE], |row| row.get(0))?)
        }).await.unwrap();
        assert!(bytes <= MAX_STREAM_BYTES);
        auth.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn profile_briefing_replays_at_a_turn_boundary_and_does_not_authorize_foreign_history() {
        let auth = open(&artifact_database());
        let turn = store(&auth);
        let user = |s: &str| TurnEvent::User {
            content: s.to_owned(),
        };
        let answer = |s: &str| TurnEvent::Assistant {
            content: s.to_owned(),
            thinking: String::new(),
            tool_calls: Vec::new(),
        };
        turn.append(user("question")).await.unwrap();
        auth.with_database(|db|{
            db.execute("INSERT INTO messages(id,session_id,role,content,created_at) VALUES('thread-briefing:1','session','assistant','briefing','2026-10-22T00:00:00Z')",[])?;
            crate::runtime::chat_projection::register_briefing(db,"session","thread-briefing:1")?;
            Ok(())
        }).await.unwrap();
        turn.append(answer("reply")).await.unwrap();
        turn.append(user("next")).await.unwrap();
        assert_eq!(
            turn.load().await.unwrap(),
            vec![
                user("question"),
                answer("reply"),
                answer("briefing"),
                user("next")
            ]
        );
        auth.with_database(|db|{
            db.execute("INSERT INTO messages(id,session_id,role,content,created_at) VALUES('thread-briefing:forged','session','assistant','unregistered','2026-10-22T00:00:00Z')",[])?;
            Ok(())
        }).await.unwrap();
        assert!(turn.load().await.is_err());
    }

    #[tokio::test]
    async fn complete_tool_history_survives_restart_and_shared_log_sequence() {
        let path = artifact_database();
        let auth = open(&path);
        auth.with_database(|db| { db.execute("INSERT INTO session_events(session_id,log_id,type,payload,created_at) VALUES('session',40,'token','{}',0)",[])?; Ok(()) }).await.unwrap();
        let events = vec![
            TurnEvent::User {
                content: "inspect".into(),
            },
            TurnEvent::Assistant {
                content: String::new(),
                thinking: "private".into(),
                tool_calls: vec![OpenAiToolCall {
                    id: "call-1".into(),
                    kind: "function".into(),
                    function: OpenAiFunction {
                        name: "terminal".into(),
                        arguments: "{}".into(),
                    },
                }],
            },
            TurnEvent::Tool {
                tool_call_id: "call-1".into(),
                name: "terminal".into(),
                result: ToolResult::message(true, "verified"),
            },
            TurnEvent::Assistant {
                content: "done".into(),
                thinking: String::new(),
                tool_calls: vec![],
            },
        ];
        for event in &events {
            store(&auth).append(event.clone()).await.unwrap();
        }
        let ids = auth
            .with_database(|db| {
                let mut stmt = db.prepare("SELECT log_id FROM session_events ORDER BY log_id")?;
                Ok(stmt
                    .query_map([], |row| row.get::<_, i64>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()?)
            })
            .await
            .unwrap();
        assert_eq!(ids, vec![40, 41, 42, 43, 44, 45]);
        auth.shutdown().await.unwrap();
        let restarted = open(&path);
        assert_eq!(store(&restarted).load().await.unwrap(), events);
        restarted.shutdown().await.unwrap();
    }
    #[tokio::test]
    async fn checkpointed_native_history_continues_past_legacy_journal_limit() {
        let auth = open(Path::new(":memory:"));
        auth.with_database(|db| {
            db.execute(
                "INSERT INTO users (id,username,password_hash,created_at,updated_at)
                 VALUES ('owner','owner','unused','1','1')",
                [],
            )?;
            Ok(())
        })
        .await
        .unwrap();
        let history = store(&auth);
        for index in 0..512 {
            let event = if index % 2 == 0 {
                TurnEvent::User {
                    content: format!("Prompt {index}"),
                }
            } else {
                TurnEvent::Assistant {
                    content: format!("Reply {index}"),
                    thinking: String::new(),
                    tool_calls: vec![],
                }
            };
            history.append(event).await.unwrap();
        }
        let boundary = auth
            .with_database(|db| {
                Ok(db.query_row(
                    "SELECT id FROM messages WHERE session_id='session' AND role='user'
                     ORDER BY created_at,id LIMIT 1 OFFSET 1",
                    [],
                    |row| row.get::<_, String>(0),
                )?)
            })
            .await
            .unwrap();
        let turn = store(&auth).with_turn();
        turn.append(TurnEvent::User {
            content: "Past the old limit".into(),
        })
        .await
        .unwrap();
        let summary = "[conversation-summary]\nEarly chat\n[/conversation-summary]".to_string();
        turn.save_checkpoint(
            GeneratedCheckpoint {
                first_retained: 1,
                first_retained_id: Some(boundary),
                summary: summary.clone(),
                summarized_prompts: 1,
            },
            ProcessCancellation::default(),
        )
        .await
        .unwrap();
        let loaded = turn.load_history(true).await.unwrap();
        assert_eq!(loaded.checkpoint.unwrap().summary, summary);
        assert_eq!(loaded.messages.len(), 513);
        assert!(matches!(
            loaded.messages.last(),
            Some(TurnEvent::User { content }) if content == "Past the old limit"
        ));
        auth.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn a_checkpoint_cannot_replace_the_saved_context_after_cancellation_or_owner_transfer() {
        let auth = open(Path::new(":memory:"));
        auth.with_database(|db| {
            db.execute(
                "INSERT INTO users (id,username,password_hash,created_at,updated_at)
                 VALUES ('owner','owner','unused','1','1'),('other','other','unused','1','1')",
                [],
            )?;
            Ok(())
        })
        .await
        .unwrap();
        let adapter = store(&auth).with_turn();
        adapter
            .append(TurnEvent::User {
                content: "Current prompt".into(),
            })
            .await
            .unwrap();
        let candidate = |text| GeneratedCheckpoint {
            first_retained: 0,
            first_retained_id: None,
            summary: format!("[conversation-summary]\n{text}\n[/conversation-summary]"),
            summarized_prompts: 1,
        };
        let original = candidate("Original checkpoint");
        let expected = original.summary.clone();
        adapter
            .save_checkpoint(original, ProcessCancellation::default())
            .await
            .unwrap();
        let cancelled = ProcessCancellation::default();
        cancelled.cancel();
        adapter
            .save_checkpoint(candidate("Cancelled update"), cancelled)
            .await
            .unwrap();
        let mut foreign_boundary = candidate("Wrong boundary");
        foreign_boundary.first_retained_id = Some(projected_user_id("other-session", 1));
        adapter
            .save_checkpoint(foreign_boundary, ProcessCancellation::default())
            .await
            .unwrap();
        let actual = adapter
            .load_history(true)
            .await
            .unwrap()
            .checkpoint
            .unwrap();
        assert_eq!(actual.summary, expected);
        assert_eq!(actual.first_retained, 0);
        assert_eq!(actual.summarized_prompts, 1);

        auth.with_database(|db| {
            db.execute("UPDATE sessions SET user_id='other' WHERE id='session'", [])?;
            Ok(())
        })
        .await
        .unwrap();
        assert!(
            adapter
                .save_checkpoint(candidate("Stale owner"), ProcessCancellation::default())
                .await
                .is_err()
        );
        assert!(adapter.check_authority().await.is_err());
        auth.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn ownership_and_active_status_checked_on_every_read_and_write() {
        let auth = open(Path::new(":memory:"));
        let adapter = store(&auth);
        let other = SqliteTurnStore::new(auth.clone(), "other".into(), "session".into()).unwrap();
        assert!(other.load().await.is_err());
        assert!(
            other
                .append(TurnEvent::User {
                    content: "spoof".into()
                })
                .await
                .is_err()
        );
        adapter
            .append(TurnEvent::User {
                content: "allowed".into(),
            })
            .await
            .unwrap();
        auth.with_database(|db| {
            db.execute("UPDATE sessions SET user_id='other' WHERE id='session'", [])?;
            Ok(())
        })
        .await
        .unwrap();
        assert!(adapter.load().await.is_err());
        assert!(
            adapter
                .append(TurnEvent::User {
                    content: "revoked".into()
                })
                .await
                .is_err()
        );
        auth.with_database(|db| {
            db.execute(
                "UPDATE sessions SET status='archived' WHERE id='session'",
                [],
            )?;
            Ok(())
        })
        .await
        .unwrap();
        assert!(other.load().await.is_err());
        auth.shutdown().await.unwrap();
    }
    #[tokio::test]
    async fn oversize_and_corrupt_history_fail_without_exposing_sql() {
        let auth = open(Path::new(":memory:"));
        let adapter = store(&auth);
        assert!(
            adapter
                .append(TurnEvent::User {
                    content: "x".repeat(MAX_EVENT_BYTES)
                })
                .await
                .is_err()
        );
        assert!(adapter.load().await.unwrap().is_empty());
        auth.with_database(|db| { db.execute("INSERT INTO session_events(session_id,log_id,type,payload,created_at) VALUES('session',1,'rust.chat.message','{broken',0)",[])?; Ok(()) }).await.unwrap();
        assert_eq!(
            adapter.load().await.unwrap_err(),
            "Turn history could not be loaded"
        );
        auth.shutdown().await.unwrap();
    }
    #[tokio::test]
    async fn full_history_rejects_append_without_silent_truncation() {
        let auth = open(Path::new(":memory:"));
        let adapter = store(&auth);
        auth.with_database(|db| {
            for id in 1..=MAX_HISTORY_EVENTS as i64 {
                db.execute("INSERT INTO session_events(session_id,log_id,type,payload,created_at) VALUES('session',?,'rust.chat.message',?,0)",params![id,r#"{"version":1,"event":{"type":"user","content":"fixture"}}"#])?;
            }
            Ok(())
        }).await.unwrap();
        assert_eq!(adapter.load().await.unwrap().len(), MAX_HISTORY_EVENTS);
        assert!(adapter.check_capacity(1, 128, 128).await.is_err());
        assert!(
            adapter
                .append(TurnEvent::User {
                    content: "overflow".into()
                })
                .await
                .is_err()
        );
        assert_eq!(adapter.load().await.unwrap().len(), MAX_HISTORY_EVENTS);
        auth.shutdown().await.unwrap();
    }
}

#[cfg(test)]
mod lossless_envelope_tests {
    use super::{DecodedEventEnvelope, MAX_EVENT_BYTES, decode_event_envelope};
    use crate::runtime::chat_turn::TurnEvent;

    #[test]
    fn v1_compatibility_and_v2_raw_event_roundtrip() {
        let v1 = r#"{"version":1,"event":{"type":"user","content":"hello"}}"#;
        assert!(
            matches!(decode_event_envelope(v1), Ok(DecodedEventEnvelope::V1(TurnEvent::User { content })) if content == "hello")
        );
        let raw = r#"{"type":"tool","tool_call_id":"id","name":"read","result":{"ok":"\ud800","message":"\udc00","data":null}}"#;
        let v2 = format!(r#"{{"version":2,"event":{raw}}}"#);
        match decode_event_envelope(&v2).unwrap() {
            DecodedEventEnvelope::V2(event) => {
                assert_eq!(event.tool_call_id, "id");
                assert_eq!(event.name, "read");
                assert_eq!(event.ok.as_json(), r#""\ud800""#);
                assert_eq!(event.message.0, vec![0xdc00]);
                assert_eq!(event.data.unwrap().as_json(), "null");
            }
            _ => panic!("wrong envelope version"),
        }
        let absent = r#"{"version":2,"event":{"type":"tool","tool_call_id":"id","name":"read","result":{"ok":false,"message":"ok"}}}"#;
        assert!(
            matches!(decode_event_envelope(absent), Ok(DecodedEventEnvelope::V2(event)) if event.data.is_none())
        );
    }

    #[test]
    fn deep_v1_uses_the_active_reader_nesting_rules() {
        let payload = format!(
            r#"{{"version":1,"event":{{"type":"tool","tool_call_id":"a","name":"read","result":{{"ok":true,"message":"ok","data":{}0{}}}}}}}"#,
            "[".repeat(70),
            "]".repeat(70)
        );
        let value: serde_json::Value = serde_json::from_str(&payload).unwrap();
        assert_eq!(value["version"], 1);
        let expected: TurnEvent = serde_json::from_value(value["event"].clone()).unwrap();
        match decode_event_envelope(&payload).unwrap() {
            DecodedEventEnvelope::V1(actual) => assert_eq!(actual, expected),
            _ => panic!("wrong envelope version"),
        }
    }

    #[test]
    fn envelope_rejects_unsupported_invalid_and_oversized_data() {
        for payload in [
            r#"{"version":3,"event":{}}"#,
            r#"{"version":2,"event":null}"#,
            r#"{"version":2,"event":{"x":"\uD80G"}}"#,
            r#"{"version":2,"version":2,"event":{}}"#,
        ] {
            assert!(decode_event_envelope(payload).is_err(), "{payload}");
        }
        for event in [
            r#"{"type":"user","tool_call_id":"i","name":"n","result":{"ok":true,"message":"m"}}"#,
            r#"{"type":"tool","tool_call_id":"i","name":"n","result":{"ok":true}}"#,
            r#"{"type":"tool","tool_call_id":"i","name":"n","result":{"ok":true,"message":null}}"#,
            r#"{"type":"tool","tool_call_id":"i","name":"n","result":{"ok":true,"message":"m","unexpected":1}}"#,
            r#"{"type":"tool","tool_call_id":"i","name":"n","result":{"ok":true,"ok":false,"message":"m"}}"#,
        ] {
            assert!(decode_event_envelope(&format!(r#"{{"version":2,"event":{event}}}"#)).is_err());
        }
        let large = format!(
            r#"{{"version":2,"event":{{"x":"{}"}}}}"#,
            "x".repeat(MAX_EVENT_BYTES)
        );
        assert!(decode_event_envelope(&large).is_err());
        let deep = format!(
            r#"{{"version":2,"event":{{"x":{}0{}}}}}"#,
            "[".repeat(63),
            "]".repeat(63)
        );
        assert!(decode_event_envelope(&deep).is_err());
    }
}
