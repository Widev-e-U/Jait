//! Explicit development turn log on the existing bounded SQLite worker.
//! Ownership is checked in every transaction, including after transfer/deletion.
//! This log is separate from the production UI message/tool projection.
mod replay;
pub(crate) mod terminal_followups;

use super::chat_events::{EventBus, client_stream_frame};
use super::chat_projection::{
    IncrementalMessage, RuntimeTables, StreamFrameKind, StreamStats, advance_stream_stats_max_log,
    has_foreign_history_with_tables, load_stream_stats, projected_assistant_id, projected_user_id,
    read_fresh_stream_stats, recompute_stream_stats, require_native_history, runtime_tables,
    save_stream_stats, try_project_incremental,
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
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde_json::{Value, json};
use std::sync::Arc;

/// Match the persona recorded at admission, even if the session has since changed.
pub(crate) fn persona_chat_busy(
    db: &Connection,
    owner: &str,
    agent: &str,
) -> rusqlite::Result<bool> {
    // The lifecycle tables are installed lazily on the first native chat.
    if !db.table_exists(None, "rust_chat_turns")? {
        return Ok(false);
    }
    db.prepare_cached(
        "SELECT EXISTS(
            SELECT 1 FROM rust_chat_turns t
            JOIN session_events e ON e.session_id=t.session_id AND e.log_id=t.request_log_id
            WHERE t.state='started' AND t.owner_id=?1 AND e.type=?2
              AND json_extract(e.payload,'$.persona.id')=?3
        )",
    )?
    .query_row(params![owner, STREAM_EVENT_TYPE, agent], |row| row.get(0))
}

const EVENT_TYPE: &str = "rust.chat.message";
const MAX_EVENT_BYTES: usize = 1024 * 1024;
// Bound a single tool batch independently of the size of the saved conversation.
const MAX_BATCH_EVENTS: usize = 16_384;
const MAX_BATCH_BYTES: usize = 64 * 1024 * 1024;
pub(super) const STREAM_EVENT_TYPE: &str = "rust.chat.stream";
pub(crate) const MAX_STREAM_EVENT_BYTES: usize = 512 * 1024;

// Forked tool summaries and system notices remain display-only. Model history is
// seeded with copied user and assistant messages before replaying native events.
const FORK_MODEL_ROWS: &str = "FROM rust_chat_fork_messages f
    JOIN messages m ON m.id=f.message_id AND m.session_id=f.session_id
    WHERE f.session_id=? AND m.role IN ('user','assistant')";

// The handoff can include a briefing at the exact same log position as a
// later, native briefing. Match imported rows by identity, not by position.
fn native_briefing_rows(tables: RuntimeTables) -> String {
    let mut sql = String::from(
        "FROM rust_chat_briefings b JOIN messages m
         ON m.session_id=b.session_id AND m.id=b.message_id WHERE b.session_id=?1",
    );
    if tables.imports {
        sql.push_str(
            " AND NOT EXISTS (SELECT 1 FROM rust_chat_imports i JOIN sessions s
             ON s.id=i.session_id AND s.user_id=i.owner_id
             WHERE i.session_id=b.session_id AND i.message_id=b.message_id)",
        );
    }
    sql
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

// A display turn can contain several v1 assistant records. Split only text,
// leaving tool calls together at the end so recovery never sees half a call.
pub(super) fn encode_turn_records(event: &TurnEvent) -> Result<Vec<String>, String> {
    let encode = |event: &TurnEvent| {
        encode_event_envelope(event).map_err(|_| "Turn event could not be encoded".to_owned())
    };
    let oversized = "Turn event exceeds persistence limit";
    let TurnEvent::Assistant {
        content,
        thinking,
        tool_calls,
    } = event
    else {
        let payload = encode(event)?;
        if payload.len() > MAX_EVENT_BYTES {
            return Err(oversized.into());
        }
        return Ok(vec![payload]);
    };
    if content.len().saturating_add(thinking.len()) <= MAX_EVENT_BYTES {
        let payload = encode(event)?;
        if payload.len() <= MAX_EVENT_BYTES {
            return Ok(vec![payload]);
        }
    }

    let mut records = Vec::new();
    for (reasoning, mut rest) in [(true, thinking.as_str()), (false, content.as_str())] {
        while !rest.is_empty() {
            // Reserve the empty envelope and allow six bytes per escaped byte.
            let (part, remaining) =
                rest.split_at(rest.floor_char_boundary((MAX_EVENT_BYTES - 256) / 6));
            let payload = encode(&TurnEvent::Assistant {
                content: if reasoning {
                    String::new()
                } else {
                    part.to_owned()
                },
                thinking: if reasoning {
                    part.to_owned()
                } else {
                    String::new()
                },
                tool_calls: vec![],
            })?;
            records.push(payload);
            rest = remaining;
        }
    }
    if !tool_calls.is_empty() {
        records.push(encode(&TurnEvent::Assistant {
            content: String::new(),
            thinking: String::new(),
            tool_calls: tool_calls.clone(),
        })?);
    }
    if records
        .iter()
        .any(|payload| payload.len() > MAX_EVENT_BYTES)
    {
        return Err(oversized.into());
    }
    Ok(records)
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

const INSERT_SESSION_EVENT: &str =
    "INSERT INTO session_events(session_id,log_id,type,payload,created_at) VALUES(?,?,?,?,?)";

// Prepare the durable and client representations before occupying the database worker.
struct PreparedStreamFrame {
    event: Value,
    data: String,
    client_data: Option<String>,
    kind: StreamFrameKind,
    thread_event_type: Option<&'static str>,
}

impl PreparedStreamFrame {
    fn new(
        event: Value,
        terminal: bool,
        encoded: Option<String>,
        client: Option<String>,
    ) -> Result<Self, String> {
        let kind = event.get("type").and_then(Value::as_str);
        if kind.is_none() || matches!(kind, Some("done" | "error")) != terminal {
            return Err("Invalid stream event".into());
        }
        let data = match encoded {
            Some(data) => data,
            None => {
                serde_json::to_string(&event).map_err(|_| "Stream event could not be encoded")?
            }
        };
        if data.len() > MAX_STREAM_EVENT_BYTES {
            return Err("Stream event exceeds persistence limit".into());
        }
        let thread_event_type = match kind {
            Some("tool_start" | "tool.start") => Some("tool.start"),
            Some("tool_result" | "tool.result") => Some("tool.result"),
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
        Ok(Self {
            client_data: client
                .or_else(|| client_stream_frame(&event).map(|frame| frame.to_string())),
            kind: StreamFrameKind::classify(&event),
            thread_event_type,
            event,
            data,
        })
    }

    fn insert(
        &self,
        statement: &mut rusqlite::Statement<'_>,
        session: &str,
        stats: &mut StreamStats,
        now_ms: i64,
    ) -> rusqlite::Result<i64> {
        let next = stats.max_log_id + 1;
        statement.execute(params![session, next, STREAM_EVENT_TYPE, self.data, now_ms])?;
        stats.record(next, self.data.len() as i64, self.kind);
        Ok(next)
    }
}

// Read and write the review list at most once per transaction, even for a batch.
fn record_file_changes(
    tx: &Transaction<'_>,
    session: &str,
    frames: &[PreparedStreamFrame],
) -> rusqlite::Result<()> {
    let mut changes = frames
        .iter()
        .map(|frame| &frame.event)
        .filter(|event| event["type"] == "file_changed")
        .filter_map(|event| Some((event["path"].as_str()?, &event["name"])))
        .peekable();
    if changes.peek().is_none() {
        return Ok(());
    }
    let state = crate::services::json_state::SessionStateService::new(tx);
    let key = "changed_files".to_owned();
    let mut saved = state.get(session, Some(std::slice::from_ref(&key)))?;
    let mut files = match saved.remove(&key) {
        Some(Value::Array(files)) => files,
        _ => Vec::new(),
    };
    let original_len = files.len();
    for (path, name) in changes {
        if !files.iter().any(|file| file["path"].as_str() == Some(path)) {
            files.push(json!({"path":path,"name":name,"state":"undecided"}));
        }
    }
    if files.len() != original_len {
        saved.insert(key, Value::Array(files));
        state.set(session, &saved)?;
    }
    Ok(())
}

// Timestamp the boundaries inside the worker. A slow connection queue, SQLite
// writer lock, transaction and subscriber callback have different remedies.
struct StreamWriteTiming {
    queued: std::time::Instant,
    worker: std::time::Instant,
    acquired: Option<std::time::Instant>,
    committed: Option<std::time::Instant>,
    frames: usize,
}

impl StreamWriteTiming {
    fn new(queued: std::time::Instant, frames: usize) -> Self {
        Self {
            queued,
            worker: std::time::Instant::now(),
            acquired: None,
            committed: None,
            frames,
        }
    }
}

impl Drop for StreamWriteTiming {
    fn drop(&mut self) {
        let end = std::time::Instant::now();
        if end.duration_since(self.queued) < std::time::Duration::from_millis(250) {
            return;
        }
        let acquired = self.acquired.unwrap_or(end);
        let committed = self.committed.unwrap_or(end);
        eprintln!(
            "[chat_store] slow stream write frames={} worker_wait_ms={} begin_ms={} transaction_ms={} publish_ms={} committed={}",
            self.frames,
            (self.worker - self.queued).as_millis(),
            (acquired - self.worker).as_millis(),
            (committed - acquired).as_millis(),
            (end - committed).as_millis(),
            self.committed.is_some(),
        );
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
    recovery: Option<(String, i64, ProcessCancellation)>,
    terminal_followup: Option<i64>,
    database_owner: Option<Arc<dyn Send + Sync>>,
    immediate_stream_writes: bool,
    queued_message_id: Option<String>,
    attachment_count: usize,
    session_events: Option<crate::routes::chat::SessionEventSink>,
    client_message_id: Option<String>,
    display_segments: Option<String>,
    persona: crate::routes::chat::persona::Choice,
    attached_skills: bool,
    submission: Option<crate::routes::chat::actions::Submission>,
    thread_activity: Option<ThreadActivity>,
    chat_activity: Option<RepositoryEventSink>,
    project_activity: Option<crate::services::projects::ProjectActivitySink>,
}
// Durable receipt and removal of the corresponding queued item must commit together.
fn consume_steer(
    tx: &rusqlite::Transaction<'_>,
    session: &str,
    event: &Value,
) -> rusqlite::Result<Option<Value>> {
    use crate::routes::chat_queue;
    if event["type"] != "steering" {
        return Ok(None);
    }
    let Some(id) = event["queuedMessageId"]
        .as_str()
        .filter(|id| !id.is_empty())
    else {
        return Ok(None);
    };
    let (mut queue, mut consumed) = chat_queue::read(tx, session)?;
    let alias = format!("steer-{id}");
    queue.retain(|entry| {
        chat_queue::id_of(entry) != Some(alias.as_str())
            && chat_queue::id_of(entry) != Some(id)
            && entry["steerQueuedMessageId"]
                .as_str()
                .map(crate::text::js_trim)
                != Some(id)
    });
    chat_queue::remember(&mut consumed, &alias);
    chat_queue::remember(&mut consumed, id);
    chat_queue::write(tx, session, &queue, &consumed)?;
    Ok(Some(if queue.is_empty() {
        Value::Null
    } else {
        json!(queue)
    }))
}

fn sync_queue(
    sink: Option<crate::routes::chat::SessionEventSink>,
    owner: &str,
    session: &str,
    queue: Option<Value>,
) {
    if let (Some(sink), Some(value)) = (sink, queue) {
        sink(
            owner,
            session,
            "ui.state-sync",
            json!({"key":"queued_messages","value":value}),
        );
    }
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
            terminal_followup: None,
            database_owner: None,
            immediate_stream_writes: false,
            queued_message_id: None,
            attachment_count: 0,
            session_events: None,
            client_message_id: None,
            display_segments: None,
            persona: Default::default(),
            attached_skills: false,
            submission: None,
            thread_activity: None,
            chat_activity: None,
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

    pub(crate) fn with_chat_activity(mut self, sink: Option<RepositoryEventSink>) -> Self {
        self.chat_activity = sink;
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

    /// Let SQLite wait for writer admission before taking a read snapshot.
    pub(crate) fn with_immediate_stream_writes(mut self) -> Self {
        self.immediate_stream_writes = true;
        self
    }

    fn begin_stream_write(db: &Connection, immediate: bool) -> rusqlite::Result<Transaction<'_>> {
        if immediate {
            // A deferred read-to-write upgrade can fail immediately with
            // SQLITE_BUSY even when SQLite's busy timeout still has time left.
            Transaction::new_unchecked(db, TransactionBehavior::Immediate)
        } else {
            db.unchecked_transaction()
        }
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

    async fn with_read_database<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&rusqlite::Connection) -> Result<T, crate::routes::auth::Error>
        + Send
        + 'static,
    ) -> Result<T, crate::routes::auth::Error> {
        let owner = self.database_owner.clone();
        self.auth
            .with_read_database(move |db| {
                let _owner = owner;
                operation(db)
            })
            .await
    }

    pub(crate) fn with_request_context(
        mut self,
        queued: Option<String>,
        attachments: usize,
        sink: Option<crate::routes::chat::SessionEventSink>,
    ) -> Self {
        self.queued_message_id = queued;
        self.attachment_count = attachments;
        self.session_events = sink;
        self
    }

    pub(crate) fn with_turn(mut self) -> Self {
        self.turn_id = Some(uuid::Uuid::new_v4().to_string());
        self
    }

    pub(crate) fn with_terminal_followup(mut self, log_id: i64) -> Self {
        self.terminal_followup = Some(log_id);
        self
    }

    pub(crate) fn with_recovery(
        mut self,
        selection: String,
        attempts: i64,
        cancellation: ProcessCancellation,
    ) -> Self {
        self.recovery = Some((selection, attempts, cancellation));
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
        self.load_history(None)
            .await
            .map(|history| history.messages)
    }

    pub(super) async fn load_history(
        &self,
        model_budget: Option<usize>,
    ) -> Result<TurnHistory<TurnEvent>, String> {
        let owner = self.owner.clone();
        let session = self.session.clone();
        self.with_read_database(move |db| {
            let tx = db.unchecked_transaction()?;
            load_history_on_db(&tx, &owner, &session, model_budget)
        })
        .await
        .map_err(|_| "Turn history could not be loaded".into())
    }
}

pub(crate) enum TurnReadiness {
    Ok,
    NeedsInit,
}

pub(crate) fn check_turn_ready_on_db(
    tx: &Connection,
    owner: &str,
    session: &str,
) -> Result<TurnReadiness, Error> {
    require_owner(tx, owner, session)?;
    let unresolved: bool = match tx.prepare_cached(
        "SELECT EXISTS(SELECT 1 FROM rust_chat_turns WHERE session_id=? AND state='started')",
    ) {
        Ok(mut stmt) => stmt.query_row([session], |row| row.get(0))?,
        Err(_) => return Ok(TurnReadiness::NeedsInit),
    };
    if unresolved {
        return Err("A previous turn requires recovery".into());
    }
    Ok(TurnReadiness::Ok)
}

pub(crate) fn load_history_on_db(
    tx: &Connection,
    owner: &str,
    session: &str,
    model_budget: Option<usize>,
) -> Result<TurnHistory<TurnEvent>, Error> {
    require_owner(tx, owner, session)?;
    let tables = runtime_tables(tx)?;
    if has_foreign_history_with_tables(tx, session, tables)? {
        return Err("Existing non-native model history requires an explicit importer".into());
    }
    let through = if tables.handoff {
        super::chat_history_import::boundary(tx, session)?
    } else {
        0
    };
    let has_fork = through == 0 && tables.fork_messages;
    let mut history = TurnHistory::new(Vec::new());
    if tables.imports {
        super::chat_history_import::load(tx, owner, session, &mut history)?;
    }
    // The imported replay already synthesizes a result for every
    // imported tool call, including calls still pending at the
    // handoff boundary. The startup settle can then record that
    // same result again as a native event after the boundary.
    // Keep the first result and drop later copies: duplicate tool
    // results fail history validation on every subsequent send.
    let mut seen_tool_results: std::collections::HashSet<String> = history
        .messages
        .iter()
        .filter_map(|event| match event {
            TurnEvent::Tool { tool_call_id, .. } => Some(tool_call_id.clone()),
            _ => None,
        })
        .collect();
    let saved = if model_budget.is_some() {
        super::chat_history_import::checkpoint(tx, owner, session, false)?
    } else {
        None
    };
    let mut window = replay::ReplayWindow::new(history, model_budget, saved)?;
    if has_fork {
        let mut statement = tx.prepare_cached(&format!(
            "SELECT m.role,m.content,CASE WHEN m.role='assistant' THEN m.thinking END,m.id
             {FORK_MODEL_ROWS} ORDER BY m.created_at,m.id"
        ))?;
        let mut rows = statement.query([session])?;
        while let Some(row) = rows.next()? {
            let content = row.get(1)?;
            if row.get::<_, String>(0)? == "user" {
                window.push(TurnEvent::User { content }, Some(row.get(3)?), None)?;
            } else {
                window.push(
                    TurnEvent::Assistant {
                        content,
                        thinking: row.get::<_, Option<String>>(2)?.unwrap_or_default(),
                        tool_calls: vec![],
                    },
                    None,
                    None,
                )?;
            }
        }
    }
    let mut briefing_query = if tables.briefings {
        Some(tx.prepare_cached(&format!(
            "SELECT b.after_log,m.content {} AND m.role='assistant' ORDER BY b.after_log,b.rowid",
            native_briefing_rows(tables)
        ))?)
    } else {
        None
    };
    let mut briefings = briefing_query
        .as_mut()
        .map(|stmt| {
            stmt.query_map([session], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    TurnEvent::Assistant {
                        content: row.get(1)?,
                        thinking: String::new(),
                        tool_calls: Vec::new(),
                    },
                ))
            })
        })
        .transpose()?
        .into_iter()
        .flatten();
    let mut briefing = briefings.next().transpose()?;
    // Skip scanning all stream rows with json_extract when fresh stats prove
    // this session has zero provider tool/plan frames.
    let skip_provider_frames =
        read_fresh_stream_stats(tx, session)?.is_some_and(|stats| !stats.has_provider_frames);
    let events = super::chat_edit_history::source(tx, session)?;
    let mut statement = if skip_provider_frames {
        tx.prepare_cached(&format!(
            "SELECT log_id,type,payload,length(CAST(payload AS BLOB))
             FROM {events} WHERE session_id=?1 AND type=?2 AND log_id>?3 ORDER BY log_id",
        ))?
    } else {
        tx.prepare_cached(&format!(
            "WITH provider_frames AS (
               SELECT log_id,type,payload FROM {events}
               WHERE session_id=?1 AND type=?3
                 AND json_extract(payload,'$.sessionId')=?1
                 AND (json_extract(payload,'$.type') IN ('tool.start','tool.result','tool.output')
                      OR (json_extract(payload,'$.type')='activity' AND json_extract(payload,'$.kind')='plan'))
               ORDER BY log_id DESC LIMIT 96
             )
             SELECT log_id,type,payload,length(CAST(payload AS BLOB))
               FROM {events} WHERE session_id=?1 AND type=?2 AND log_id>?4
             UNION ALL
             SELECT log_id,type,payload,length(CAST(payload AS BLOB))
               FROM provider_frames WHERE log_id>?4
             ORDER BY log_id",
        ))?
    };
    let mut rows = if skip_provider_frames {
        statement.query(params![session, EVENT_TYPE, through])?
    } else {
        statement.query(params![session, EVENT_TYPE, STREAM_EVENT_TYPE, through])?
    };
    let mut provider = super::chat_recovery::ProviderHistory::default();
    let mut finish_turn = |provider: &mut super::chat_recovery::ProviderHistory,
                           window: &mut replay::ReplayWindow,
                           before: Option<i64>|
     -> Result<(), Error> {
        let mut batch = Vec::new();
        provider.finish_turn(&mut batch);
        for event in batch {
            window.push(event, None, None)?;
        }
        while briefing
            .as_ref()
            .is_some_and(|(log, _)| before.is_none_or(|id| *log < id))
        {
            let (_, event) = briefing.take().expect("checked above");
            window.push(event, None, None)?;
            briefing = briefings.next().transpose()?;
        }
        Ok(())
    };
    let mut has_request = false;
    let mut trace_message = None;
    #[derive(serde::Deserialize)]
    struct StoredEventEnvelope<'a> {
        version: Value,
        #[serde(borrow)]
        event: &'a serde_json::value::RawValue,
    }
    while let Some(row) = rows.next()? {
        let length: i64 = row.get(3)?;
        if !(0..=MAX_EVENT_BYTES as i64).contains(&length) {
            return Err("Stored turn event exceeds migration runtime limits".into());
        }
        let raw = row.get_ref(2)?.as_str()?;
        if !skip_provider_frames && row.get_ref(1)?.as_str()? == STREAM_EVENT_TYPE {
            if has_request {
                let value: Value = serde_json::from_str(raw)?;
                provider.observe(row.get(0)?, &value);
            }
            continue;
        }
        let envelope: StoredEventEnvelope<'_> = serde_json::from_str(raw)?;
        if envelope.version != 1 {
            return Err("Unsupported stored turn history version".into());
        }
        let event: TurnEvent = serde_json::from_str(envelope.event.get())?;
        let mut prompt = None;
        if matches!(
            event,
            TurnEvent::User { .. } | TurnEvent::SyntheticUser { .. }
        ) {
            let log = row.get::<_, i64>(0)?;
            finish_turn(&mut provider, &mut window, Some(log))?;
            has_request = true;
            trace_message =
                model_budget.map(|_| Arc::<str>::from(projected_assistant_id(session, log)));
            if matches!(event, TurnEvent::SyntheticUser { .. }) {
                continue;
            }
            prompt = Some(projected_user_id(session, log));
        }
        let duplicate = matches!(&event, TurnEvent::Tool { tool_call_id, .. }
            if !seen_tool_results.insert(tool_call_id.clone()));
        if !duplicate {
            let source = if matches!(event, TurnEvent::Tool { .. }) {
                trace_message.clone()
            } else {
                None
            };
            window.push(event, prompt, source)?;
        }
    }
    finish_turn(&mut provider, &mut window, None)?;
    window.finish()
}

// The request frame follows the durable user event in the same transaction.
fn active_turn_source_log(
    db: &Connection,
    turn_id: &str,
    session: &str,
    owner: &str,
) -> rusqlite::Result<Option<i64>> {
    db.prepare_cached(
        "SELECT request_log_id-1 FROM rust_chat_turns
         WHERE turn_id=?1 AND session_id=?2 AND owner_id=?3 AND state='started'",
    )?
    .query_row(params![turn_id, session, owner], |row| row.get(0))
    .optional()
}

impl SqliteTurnStore {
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
            let Some(source_log) = active_turn_source_log(&tx, &turn_id, &session, &owner)? else {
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

    /// Reject a new turn until any interrupted turn has been settled.
    pub(crate) async fn check_turn_ready(&self) -> Result<(), String> {
        let owner = self.owner.clone();
        let session = self.session.clone();
        let fast = self
            .with_read_database(move |db| {
                let tx = db.unchecked_transaction()?;
                check_turn_ready_on_db(&tx, &owner, &session)
            })
            .await;
        match fast {
            Ok(TurnReadiness::Ok) => return Ok(()),
            Ok(TurnReadiness::NeedsInit) => {}
            Err(error) => {
                eprintln!("[chat_store] turn readiness check failed: {error}");
                return Err("Chat is not ready for a new turn".into());
            }
        }
        let owner = self.owner.clone();
        let session = self.session.clone();
        self.with_database(move |db| {
            let tx = db.unchecked_transaction()?;
            require_owner(&tx, &owner, &session)?;
            ensure_lifecycle_schema(&tx)?;
            if let TurnReadiness::NeedsInit = check_turn_ready_on_db(&tx, &owner, &session)? {
                return Err("Chat lifecycle unavailable".into());
            }
            tx.commit()?;
            Ok(())
        })
        .await
        .map_err(|error| {
            eprintln!("[chat_store] turn readiness check failed: {error}");
            "Chat is not ready for a new turn".into()
        })
    }

    /// Append an ordinary client frame while retaining one terminal frame slot.
    pub(crate) async fn append_stream_event(&self, event: Value) -> Result<(), String> {
        self.append_stream_frame(event, false, None, None, None, None)
            .await
            .map(|_| ())
    }

    /// Append an ordinary client frame whose JSON text has already been encoded by the caller.
    pub(crate) async fn append_stream_event_serialized(
        &self,
        event: Value,
        serialized: String,
        client_serialized: Option<String>,
    ) -> Result<(), String> {
        self.append_stream_frame(
            event,
            false,
            None,
            Some(serialized),
            client_serialized,
            None,
        )
        .await
        .map(|_| ())
    }

    /// Append a batch of ordinary client frames atomically in one SQLite transaction.
    pub(crate) async fn append_stream_events_batch(
        &self,
        frames: Vec<(Value, String, Option<String>)>,
    ) -> Result<(), String> {
        if frames.is_empty() {
            return Ok(());
        }
        if frames.len() == 1 {
            let (event, serialized, client_serialized) = frames.into_iter().next().unwrap();
            return self
                .append_stream_event_serialized(event, serialized, client_serialized)
                .await;
        }
        let mut prepared = Vec::with_capacity(frames.len());
        for (event, data, client) in frames {
            prepared.push(PreparedStreamFrame::new(event, false, Some(data), client)?);
        }
        let log_session = self.session.clone();
        let batch_len = prepared.len();
        let owner = self.owner.clone();
        let session = self.session.clone();
        let session_events = self.session_events.clone();
        let events = self.events.clone();
        let turn_id = self.turn_id.clone();
        let thread_activity = self.thread_activity.clone();
        let immediate = self.immediate_stream_writes;
        let queued = std::time::Instant::now();
        self.with_database(move |db| {
            let mut timing = StreamWriteTiming::new(queued, batch_len);
            let tx = Self::begin_stream_write(db, immediate)?;
            timing.acquired = Some(std::time::Instant::now());
            let (_, fast_stats) = check_stream_write(&tx, &owner, &session, turn_id.as_deref(), false)?;
            let mut stats = stream_write_stats(&tx, &session, fast_stats)?;
            let now_ms = chrono::Utc::now().timestamp_millis();
            let mut queue = None;
            for frame in &prepared {
                if let Some(value) = consume_steer(&tx, &session, &frame.event)? { queue = Some(value); }
            }
            record_file_changes(&tx, &session, &prepared)?;
            let mut publish_frames = Vec::with_capacity(prepared.len());
            let mut activities = Vec::new();
            {
                let mut insert = tx.prepare_cached(INSERT_SESSION_EVENT)?;
                for frame in prepared {
                    let next = frame.insert(&mut insert, &session, &mut stats, now_ms)?;
                    if let (Some(thread), Some(event_type)) = (&thread_activity, frame.thread_event_type) {
                        let (activity, todo) = thread.append(&tx, &owner, &session, frame.event, event_type)?;
                        if let Some(publish) = thread.events.clone() {
                            activities.push((publish, activity, todo));
                        }
                    }
                    publish_frames.push((next, frame.client_data.unwrap_or(frame.data)));
                }
            }
            save_stream_stats(&tx, &session, stats)?;
            tx.commit()?;
            timing.committed = Some(std::time::Instant::now());
            sync_queue(session_events, &owner, &session, queue);
            let _ = events.publish_serialized_batch(&session, publish_frames);
            for (publish, activity, todo) in activities {
                publish(&owner, "thread.activity", activity);
                if let Some(todo) = todo {
                    publish(&owner, "thread.activity", todo);
                }
            }
            Ok(())
        })
        .await
        .map_err(|error| {
            eprintln!(
                "[chat_store] stream batch could not be persisted (session={log_session}, frames={batch_len}): {error}"
            );
            "Stream event could not be persisted".into()
        })
    }

    /// Persist the final done/error frame and close the turn atomically.
    pub(crate) async fn append_stream_terminal(&self, event: Value) -> Result<Value, String> {
        self.append_stream_frame(event, true, None, None, None, None)
            .await
    }

    pub(crate) async fn finish_turn(
        &self,
        event: Value,
        lease: Box<dyn Send>,
        usage: Option<Value>,
    ) -> Result<Value, String> {
        self.append_stream_frame(event, true, Some(lease), None, None, usage)
            .await
    }

    async fn append_stream_frame(
        &self,
        event: Value,
        terminal: bool,
        lease: Option<Box<dyn Send>>,
        pre_serialized: Option<String>,
        pre_client_serialized: Option<String>,
        usage: Option<Value>,
    ) -> Result<Value, String> {
        let mut frame =
            PreparedStreamFrame::new(event, terminal, pre_serialized, pre_client_serialized)?;
        let log_session = self.session.clone();
        let log_kind = frame.event["type"].as_str().unwrap_or("unknown").to_owned();
        let log_bytes = frame.data.len();
        let owner = self.owner.clone();
        let session = self.session.clone();
        let session_events = self.session_events.clone();
        let events = self.events.clone();
        let turn_id = self.turn_id.clone();
        let thread_activity = self.thread_activity.clone().zip(frame.thread_event_type);
        let chat_activity = if terminal && self.thread_activity.is_none() {
            self.chat_activity.clone()
        } else {
            None
        };
        let project_activity = if terminal {
            self.project_activity.clone()
        } else {
            None
        };
        let immediate = self.immediate_stream_writes;
        let queued = std::time::Instant::now();
        self.with_database(move |db| {
            let mut timing = StreamWriteTiming::new(queued, 1);
            let tx = Self::begin_stream_write(db, immediate)?;
            timing.acquired = Some(std::time::Instant::now());
            let (turn_started, fast_stats) =
                check_stream_write(&tx, &owner, &session, turn_id.as_deref(), terminal)?;
            if terminal && turn_started {
                let stamp = crate::services::sessions::SessionService::new(&tx)
                    .touch_and_get_activity(&session)?;
                frame.event["last_active_at"] = json!(stamp);
                frame.data = serde_json::to_string(&frame.event)?;
                if frame.data.len() > MAX_STREAM_EVENT_BYTES {
                    return Err("Stream event exceeds persistence limit".into());
                }
            }
            let mut stats = stream_write_stats(&tx, &session, fast_stats)?;
            record_file_changes(&tx, &session, std::slice::from_ref(&frame))?;
            let next = frame.insert(
                &mut *tx.prepare_cached(INSERT_SESSION_EVENT)?,
                &session, &mut stats, chrono::Utc::now().timestamp_millis(),
            )?;
            let PreparedStreamFrame { event, data, client_data, .. } = frame;
            save_stream_stats(&tx, &session, stats)?;
            if terminal && let Some(turn_id) = turn_id {
                // The user event immediately precedes the request frame. Its log
                // ID anchors the projected reply even when tools or steering intervene.
                if turn_started && let Some(flow) = usage {
                    let log: i64 = tx.query_row(
                        "SELECT request_log_id-1 FROM rust_chat_turns WHERE turn_id=? AND session_id=? AND owner_id=?",
                        params![turn_id, session, owner], |r| r.get(0))?;
                    let id = super::chat_projection::projected_assistant_id(&session, log);
                    tx.execute(
                        "UPDATE messages SET context_flow=?1 WHERE session_id=?2 AND id=?3 AND role='assistant' AND context_flow IS NULL",
                        params![flow.to_string(), session, id])?;
                }
                let error = (event["type"] == "error").then(|| {
                    event["message"].as_str().filter(|message| !message.trim().is_empty())
                        .unwrap_or("Chat turn failed")
                });
                if let Err(error) = crate::services::sessions::SessionService::new(&tx)
                    .update_chat_error(&session, error, Some(&owner))
                {
                    eprintln!("Could not record chat error state: {error}");
                }
                tx.prepare_cached("DELETE FROM rust_chat_recovery WHERE session_id=? AND turn_id=?")?
                    .execute(params![session, turn_id])?;
                // A terminal before request persistence still closes this turn. The
                // terminal's log ID is used as its lifecycle anchor; no request exists.
                tx.prepare_cached("INSERT INTO rust_chat_turns(turn_id,session_id,owner_id,state,request_log_id,terminal_log_id) VALUES(?,?,?,'finished',?,?) ON CONFLICT(turn_id) DO UPDATE SET state='finished', terminal_log_id=excluded.terminal_log_id WHERE session_id=excluded.session_id AND owner_id=excluded.owner_id AND state='started'")?
                    .execute(params![turn_id, session, owner, next, next])?;
            }
            // A provider frame and its manager-thread activity become visible together.
            let activity = match thread_activity {
                Some((thread, event_type)) => {
                    let (activity, todo) = thread.append(&tx, &owner, &session, event.clone(), event_type)?;
                    thread.events.map(|publish| (publish, activity, todo))
                }
                None => None,
            };
            let queue = consume_steer(&tx, &session, &event)?;
            tx.commit()?;
            timing.committed = Some(std::time::Instant::now());
            // Release admission before any subscriber can observe done.
            drop(lease);
            sync_queue(session_events, &owner, &session, queue);
            if let Some(sink) = chat_activity.as_ref()
                && let Ok(Some(row)) = crate::services::sessions::SessionService::new(db)
                    .get(&session, Some(&owner))
            {
                sink(&owner, "chat.updated", json!({"session":row}));
            }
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
            Ok(event)
        })
        .await
        .map_err(|error| {
            eprintln!(
                "[chat_store] stream event could not be persisted (session={log_session}, kind={log_kind}, bytes={log_bytes}, terminal={terminal}): {error}"
            );
            "Stream event could not be persisted".into()
        })
    }

    async fn append_event(&self, event: TurnEvent) -> Result<(), String> {
        let start = match &event {
            TurnEvent::User { content } => {
                let mut frame = json!({"type":"request","content":content,"authorUserId":self.owner,"attachmentCount":self.attachment_count});
                if let Some(id) = &self.turn_id { frame["turnId"] = json!(id); }
                if let Some(id) = &self.queued_message_id { frame["queuedMessageId"] = json!(id); }
                if let Some(id) = &self.client_message_id { frame["clientMessageId"] = json!(id); }
                if let Some(raw) = &self.display_segments
                    && let Ok(mut rows) = serde_json::from_str::<Vec<Value>>(raw) {
                    for row in &mut rows {
                        if let Some(obj) = row.as_object_mut() { obj.remove("data"); }
                    }
                    frame["displaySegments"] = json!(rows);
                }
                Some(frame)
            },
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
        let receipt = match &event {
            TurnEvent::Steering { receipt, .. } => Some(receipt.clone()),
            _ => None,
        };
        let steering = match &event {
            TurnEvent::Steering { receipt, .. } if !receipt.is_null() => Some(receipt.to_string()),
            _ => None,
        };
        if start
            .as_ref()
            .or(steering.as_ref())
            .is_some_and(|data| data.len() > MAX_STREAM_EVENT_BYTES)
        {
            return Err("Stream event exceeds persistence limit".into());
        }
        let queued_start = start.is_some() && self.queued_message_id.is_some();
        let submission = start.as_ref().and(self.submission.clone());
        let persona = start.as_ref().map(|_| self.persona.clone());
        let attached_skills = self.attached_skills;
        let has_persona_snapshot = persona.as_ref().and_then(|p| p.snapshot()).is_some();
        let payloads = if let Some(public) = persona.as_ref().and_then(|p| p.snapshot()) {
            let payload = json!({"version":1,"event":&event,"persona":public}).to_string();
            if payload.len() > MAX_EVENT_BYTES {
                return Err("Turn event exceeds persistence limit".into());
            }
            vec![payload]
        } else {
            encode_turn_records(&event)?
        };
        let user_request = matches!(&event, TurnEvent::User { .. });
        let terminal_followup = self.terminal_followup;
        let hint = match event {
            TurnEvent::User { content } if payloads.len() == 1 && !has_persona_snapshot => {
                Some(IncrementalMessage::User(content))
            }
            TurnEvent::Assistant {
                content,
                thinking,
                tool_calls,
            } if payloads.len() == 1 && tool_calls.is_empty() => {
                Some(IncrementalMessage::Assistant { content, thinking })
            }
            _ => None,
        };
        let frame_kind = if start.is_some() {
            StreamFrameKind::Regular
        } else {
            StreamFrameKind::Special
        };
        let owner = self.owner.clone();
        let session = self.session.clone();
        let session_events = self.session_events.clone();
        let events = self.events.clone();
        let turn_id = self.turn_id.clone();
        let project_activity = if start.is_some() {
            self.project_activity.clone()
        } else {
            None
        };
        let mark_prompt_viewed = start.is_some() && self.thread_activity.is_none();
        let chat_activity = self.chat_activity.clone().filter(|_| mark_prompt_viewed);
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
            if start.is_some()
                && recovery
                    .as_ref()
                    .is_some_and(|(_, _, cancellation)| cancellation.is_cancelled())
            {
                return Err("Chat stopped before start".into());
            }
            let tx = db.unchecked_transaction()?;
            require_owner(&tx, &owner, &session)?;
            let tables = runtime_tables(&tx)?;
            if has_foreign_history_with_tables(&tx, &session, tables)? {
                return Err("Existing non-native model history requires an explicit importer".into());
            }
            if submission.as_ref().is_some_and(|guard| !guard.current(&tx, &owner, &session)) {
                return Err("Chat changed before submission".into());
            }
            if let Some(profile) = persona
                && !profile.bind(&tx, &owner, &session, attached_skills)?
            {
                return Err("Chat profile changed before admission".into());
            }
            if start.is_none() && let Some(ref turn_id) = turn_id {
                let active: bool = match tx.prepare_cached(
                    "SELECT EXISTS(SELECT 1 FROM rust_chat_turns WHERE turn_id=? AND session_id=? AND owner_id=? AND state='started')",
                ) {
                    Ok(mut stmt) => stmt.query_row(params![turn_id, session, owner], |row| row.get(0))?,
                    Err(_) => {
                        ensure_lifecycle_schema(&tx)?;
                        tx.prepare_cached(
                            "SELECT EXISTS(SELECT 1 FROM rust_chat_turns WHERE turn_id=? AND session_id=? AND owner_id=? AND state='started')",
                        )?
                        .query_row(params![turn_id, session, owner], |row| row.get(0))?
                    }
                };
                if !active {
                    return Err("Chat turn is no longer active".into());
                }
            }
            let mut stream_stats: Option<StreamStats> = read_fresh_stream_stats(&tx, &session)?;
            // Allocate against every event type to preserve the shared append-only sequence.
            let prev_max: i64 = match stream_stats {
                Some(stats) => stats.max_log_id,
                None => tx
                    .prepare_cached(
                        "SELECT COALESCE(MAX(log_id),0) FROM session_events WHERE session_id=?",
                    )?
                    .query_row([&session], |row| row.get(0))?,
            };
            let next = prev_max + 1;
            let now = chrono::Utc::now();
            let now_ms = now.timestamp_millis();
            // A steering receipt and its model history entry share one transaction.
            // Store the receipt first, so reconnect's stream tail starts after the projected segment.
            let first_id = next + i64::from(steering.is_some());
            let event_id = first_id + payloads.len() as i64 - 1;
            // Publish all fragments, the final cursor and the projection atomically.
            {
                let mut insert = tx.prepare_cached(INSERT_SESSION_EVENT)?;
                for (offset, payload) in payloads.into_iter().enumerate() {
                    insert.execute(params![session, first_id + offset as i64, EVENT_TYPE, payload, now_ms])?;
                }
            }
            if start.is_some() && let Some(turn_id) = &turn_id {
                // Commit delivery and the new recovery checkpoint together. If
                // admission rolls back, a later sweep can still claim the receipt.
                if let Some(log_id) = terminal_followup {
                    if !terminal_followups::consume(&tx, &owner, &session, log_id)? {
                        return Err("Terminal follow-up was withdrawn".into());
                    }
                } else if user_request {
                    terminal_followups::discard(&tx, &owner, &session)?;
                }
                let insert_turn = |tx: &Connection| -> rusqlite::Result<()> {
                    tx.prepare_cached(
                        "INSERT INTO rust_chat_turns(turn_id,session_id,owner_id,state,request_log_id) VALUES(?,?,?,'started',?)",
                    )?
                    .execute(params![turn_id, session, owner, next + 1])?;
                    if let Some((selection, attempts, _)) = &recovery {
                        tx.prepare_cached(
                            "INSERT INTO rust_chat_recovery(session_id,turn_id,selection,attempts) VALUES(?,?,?,?)
                             ON CONFLICT(session_id) DO UPDATE SET turn_id=excluded.turn_id, selection=excluded.selection, attempts=excluded.attempts",
                        )?
                        .execute(params![session, turn_id, selection, attempts])?;
                    } else {
                        // A newer source-bound turn also supersedes any pending retry.
                        tx.execute("DELETE FROM rust_chat_recovery WHERE session_id=?", [&session])?;
                    }
                    Ok(())
                };
                if insert_turn(&tx).is_err() {
                    ensure_lifecycle_schema(&tx)?;
                    insert_turn(&tx)?;
                }
            }
            // Intermediate model events belong to history and do not advance sidebar activity.
            if start.is_some() || turn_id.is_none() {
                let activity = now.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
                tx.prepare_cached("UPDATE sessions SET last_active_at=? WHERE id=? AND user_id=?")?
                    .execute(params![activity, session, owner])?;
                if mark_prompt_viewed {
                    crate::services::sessions::SessionService::new(&tx)
                        .mark_viewed(&session, Some(&owner), Some(&activity))?;
                }
            }
            let frame = start
                .map(|data| (next + 1, data))
                .or(steering.map(|data| (next, data)));
            let final_max_log_id = match &frame {
                Some((id, _)) => (*id).max(event_id),
                None => event_id,
            };
            if let Some((id, data)) = &frame {
                let mut stats = match stream_stats {
                    Some(stats) => stats,
                    None => recompute_stream_stats(&tx, &session)?,
                };
                tx.prepare_cached(INSERT_SESSION_EVENT)?
                    .execute(params![session, id, STREAM_EVENT_TYPE, data, now_ms])?;
                stats.max_log_id = final_max_log_id;
                stats.record(*id, data.len() as i64, frame_kind);
                save_stream_stats(&tx, &session, stats)?;
                stream_stats = Some(stats);
            } else if let Some(ref mut stats) = stream_stats {
                stats.max_log_id = final_max_log_id;
                advance_stream_stats_max_log(&tx, &session, prev_max, final_max_log_id);
            }
            if let Some(client_id) = &client_id {
                if !tables.client_ids {
                    tx.execute_batch(super::chat_projection::CLIENT_IDS_SCHEMA)?;
                }
                let taken: bool = tx
                    .prepare_cached("SELECT EXISTS(SELECT 1 FROM messages WHERE id=?1) OR EXISTS(SELECT 1 FROM rust_chat_client_ids WHERE client_id=?1)")?
                    .query_row([client_id], |row| row.get(0))?;
                if taken {
                    return Err("Client message ID already exists".into());
                }
                tx.prepare_cached("INSERT INTO rust_chat_client_ids(client_id,session_id,log_id) VALUES(?,?,?)")?
                    .execute(params![client_id, session, next])?;
            }
            if let Some(segments) = &segments {
                if !tables.user_segments {
                    tx.execute_batch(super::chat_projection::USER_SEGMENTS_SCHEMA)?;
                }
                tx.prepare_cached("INSERT INTO rust_chat_user_segments(session_id,log_id,segments) VALUES(?,?,?)")?
                    .execute(params![session, next, segments])?;
            }
            let incremental_ok = match hint {
                Some(message) => try_project_incremental(
                    &tx, &session, event_id, now_ms, message, client_id, segments, stream_stats,
                )?,
                None => false,
            };
            if !incremental_ok {
                super::chat_projection::project_log(&tx, &session)?;
            }
            let queue = receipt.as_ref().map(|value| consume_steer(&tx, &session, value)).transpose()?.flatten();
            tx.commit()?;
            sync_queue(session_events, &owner, &session, queue);
            if let Some(guard)=submission {guard.confirm_commit();}
            if let Some(sink) = chat_activity
                && let Ok(Some(row)) = crate::services::sessions::SessionService::new(db)
                    .get(&session, Some(&owner))
            {
                sink(&owner, "chat.updated", json!({"session":row}));
            }
            if let Some(sink) = project_activity.as_ref() {
                record_project_activity(db, &owner, &session, sink);
            }
            if let Some((id, data)) = frame { let _ = events.publish_serialized(&session, id, data); }
            Ok(())
        }).await.map_err(|error| {
            if queued_start {
                eprintln!("[chat_store] queued request append failed ({})", queued_append_category(&error));
            }
            "Turn event could not be persisted".into()
        })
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
        .prepare_cached(
            "SELECT project_id FROM sessions WHERE id=?1 AND user_id=?2 AND project_id IS NOT NULL",
        )
        .and_then(|mut stmt| {
            stmt.query_row(params![session, owner], |row| row.get::<_, String>(0))
                .optional()
        });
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
            if events > MAX_BATCH_EVENTS
                || bytes > MAX_BATCH_BYTES
                || max_event_bytes > MAX_EVENT_BYTES
            {
                return Err("Turn batch exceeds persistence limits".into());
            }
            let owner = self.owner.clone();
            let session = self.session.clone();
            self.with_read_database(move |db| require_owner(db, &owner, &session))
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
            self.with_read_database(move |db| {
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
    fn active_trace_message(&self) -> BoxFuture<'_, Option<Arc<str>>> {
        Box::pin(async move {
            let turn_id = self.turn_id.clone()?;
            let (owner, session) = (self.owner.clone(), self.session.clone());
            self.with_read_database(move |db| {
                let tx = db.unchecked_transaction()?;
                require_owner(&tx, &owner, &session)?;
                Ok(active_turn_source_log(&tx, &turn_id, &session, &owner)?
                    .map(|log| Arc::from(projected_assistant_id(&session, log))))
            })
            .await
            .ok()
            .flatten()
        })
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
pub(super) fn ensure_lifecycle_schema(
    db: &rusqlite::Connection,
) -> Result<(), crate::routes::auth::Error> {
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

/// Consult the durable terminal event so restart and failed turns preserve a fresh start.
pub(crate) fn fresh_context_pending(
    db: &Connection,
    owner: &str,
    session: &str,
) -> rusqlite::Result<bool> {
    let fresh: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM fresh_chat_contexts WHERE session_id=?1)",
        [session],
        |row| row.get(0),
    )?;
    if !fresh || !db.table_exists(None, "rust_chat_turns")? {
        return Ok(fresh);
    }
    db.query_row(
        "SELECT NOT EXISTS(
           SELECT 1 FROM rust_chat_turns t
           JOIN session_events e ON e.session_id=t.session_id AND e.log_id=t.terminal_log_id
           WHERE t.session_id=?1 AND t.owner_id=?2 AND t.state='finished'
             AND t.request_log_id<t.terminal_log_id AND e.type=?3
             AND CASE WHEN json_valid(e.payload) THEN
                 json_extract(e.payload,'$.type')='done'
                 AND json_type(e.payload,'$.cancelled') IS NOT 'true'
                 ELSE 0 END
         )",
        params![session, owner, STREAM_EVENT_TYPE],
        |row| row.get(0),
    )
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
          WHERE t.session_id=?1 AND t.owner_id=?2
            AND t.request_log_id > COALESCE((SELECT MAX(log_id) FROM session_events WHERE session_id=?1 AND type='request'),0)
          ORDER BY t.request_log_id DESC LIMIT 1",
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

pub(crate) fn discard_restart(db: &Connection, owner: &str, session: &str) -> Result<(), Error> {
    let tx = db.unchecked_transaction()?;
    ensure_lifecycle_schema(&tx)?;
    terminal_followups::discard(&tx, owner, session)?;
    tx.prepare_cached(
        "DELETE FROM rust_chat_recovery AS r WHERE r.session_id=?1
         AND EXISTS (SELECT 1 FROM rust_chat_turns t JOIN sessions s ON s.id=t.session_id
                     WHERE t.turn_id=r.turn_id AND t.session_id=r.session_id
                     AND t.owner_id=?2 AND s.user_id=?2 AND s.status='active')",
    )?
    .execute(params![session, owner])?;
    tx.commit()?;
    Ok(())
}

pub(crate) fn list_restart_candidates(
    db: &Connection,
    after: Option<&str>,
) -> rusqlite::Result<Vec<RestartCandidate>> {
    // Keep SQLite on the small recovery queue's indexed cursor even when the
    // sessions table has many active rows.
    let mut statement = db.prepare_cached(&format!(
        "SELECT r.session_id, r.turn_id, u.id, u.username, r.selection, r.attempts
         FROM rust_chat_recovery r
         CROSS JOIN rust_chat_turns t ON t.turn_id=r.turn_id AND t.session_id=r.session_id
         CROSS JOIN sessions s ON s.id=r.session_id
         CROSS JOIN users u ON u.id=s.user_id
         WHERE {PENDING_CHAT} AND r.attempts < ?2 AND r.session_id > ?1
         ORDER BY r.session_id LIMIT 32"
    ))?;
    statement
        .query_map(
            params![
                after.unwrap_or_default(),
                super::execution_sessions::MAX_RESTART_ATTEMPTS
            ],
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
) -> Result<Option<Vec<String>>, Error> {
    let tx = db.unchecked_transaction()?;
    let pending = format!(
        "r.session_id=?1 AND r.turn_id=?2 AND r.attempts=?3 AND r.attempts < ?5
         AND t.turn_id=r.turn_id AND t.session_id=r.session_id AND t.owner_id=?4 AND {PENDING_CHAT}"
    );
    let args = params![
        candidate.session_id,
        candidate.turn_id,
        candidate.attempts,
        candidate.owner.id,
        super::execution_sessions::MAX_RESTART_ATTEMPTS,
    ];
    let bounds: Option<(i64, Option<i64>)> = tx
        .query_row(
            &format!(
                "SELECT t.request_log_id,t.terminal_log_id FROM rust_chat_recovery r
         JOIN rust_chat_turns t ON t.turn_id=r.turn_id JOIN sessions s ON s.id=r.session_id
         WHERE {pending}"
            ),
            args,
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let Some((request, interrupted)) = bounds else {
        return Ok(None);
    };
    use super::chat_recovery::terminal_work::{BLOCKED, reconcile};
    let evidence = match interrupted {
        Some(end) => reconcile(&tx, candidate, request, end)?,
        // The handoff bridge imports a Node checkpoint without a native stream boundary.
        None if candidate.turn_id.starts_with("node:") => Some(Vec::new()),
        None => None,
    };
    let Some(evidence) = evidence else {
        let already_reported: bool = tx.query_row(
            "SELECT COALESCE(json_extract(CASE WHEN json_valid(metadata) THEN metadata END,
                    '$.chat.lastError')=?2,0) FROM sessions WHERE id=?1 AND user_id=?3",
            params![candidate.session_id, BLOCKED, candidate.owner.id],
            |row| row.get(0),
        )?;
        if !already_reported {
            crate::services::sessions::SessionService::new(&tx).update_chat_error(
                &candidate.session_id,
                Some(BLOCKED),
                Some(&candidate.owner.id),
            )?;
        }
        tx.commit()?;
        return Ok(None);
    };
    tx.execute(
        "UPDATE rust_chat_recovery SET attempts=attempts+1 WHERE session_id=?1 AND turn_id=?2",
        params![candidate.session_id, candidate.turn_id],
    )?;
    tx.commit()?;
    Ok(Some(evidence))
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

// Consume progress only while reconciling a started turn. A later failed
// admission must never reuse the previous turn's successful tool result.
fn renew_restart_attempts(db: &Connection, session: &str, turn: &str) -> rusqlite::Result<()> {
    const STABLE_MS: i64 = 5 * 60 * 1000;
    db.execute(
        "UPDATE rust_chat_recovery SET attempts=0
         WHERE session_id=?1 AND turn_id=?2 AND attempts>0 AND EXISTS (
             SELECT 1 FROM rust_chat_turns t
             JOIN session_events start ON start.session_id=t.session_id AND start.log_id=t.request_log_id
             JOIN session_events e ON e.session_id=t.session_id AND e.log_id>start.log_id
             WHERE t.turn_id=?2 AND t.session_id=?1 AND start.type=?3
               AND e.created_at BETWEEN start.created_at + ?4 AND ?5
               AND CASE WHEN e.type=?3 AND json_valid(e.payload) THEN
                   json_extract(e.payload,'$.type') IN ('tool_result','tool.result')
                   AND json_type(e.payload,'$.ok')='true'
               ELSE 0 END
         )",
        params![session, turn, STREAM_EVENT_TYPE, STABLE_MS, chrono::Utc::now().timestamp_millis()],
    )?;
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
    for batch in 0..MAX_BATCHES {
        let job_owner = owner.clone();
        let count = auth.with_database(move |db| {
            let _owner = job_owner;
            let tx = db.unchecked_transaction()?;
            ensure_lifecycle_schema(&tx)?;
            if batch == 0 {
                terminal_followups::prepare(&tx)?;
            }
            let turns = {
                let mut statement = tx.prepare("SELECT turn_id,session_id,owner_id FROM rust_chat_turns WHERE state='started' ORDER BY session_id LIMIT ?")?;
                let rows = statement.query_map([BATCH as i64], |row| Ok((row.get::<_,String>(0)?,row.get::<_,String>(1)?,row.get::<_,String>(2)?)))?;
                rows.collect::<rusqlite::Result<Vec<_>>>()?
            };
            for (turn, session, owner) in &turns {
                // A transferred, archived or deleted session must not receive the old owner's frame.
                let owned: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM sessions WHERE id=? AND user_id=? AND status='active')", params![session,owner], |row| row.get(0))?;
                let terminal = if owned {
                    renew_restart_attempts(&tx, session, turn)?;
                    record_interrupted_tools(&tx, session)?;
                    let next: i64 = tx.query_row("SELECT COALESCE(MAX(log_id),0)+1 FROM session_events WHERE session_id=?", [session], |row| row.get(0))?;
                    let data = json!({"type":"error","message":"Chat turn interrupted by gateway restart"}).to_string();
                    tx.execute("INSERT INTO session_events(session_id,log_id,type,payload,created_at) VALUES(?,?,?,?,?)", params![session,next,STREAM_EVENT_TYPE,data,chrono::Utc::now().timestamp_millis()])?;
                    // Match append_stream_terminal: the error frame and the
                    // sidebar marker commit together, so a restart-interrupted
                    // chat is flagged until a later turn finishes.
                    crate::services::sessions::SessionService::new(&tx)
                        .update_chat_error(session, Some("Chat turn interrupted by gateway restart"), Some(owner))?;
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

fn stream_write_stats(
    db: &Connection,
    session: &str,
    cached: Option<StreamStats>,
) -> Result<StreamStats, Error> {
    match cached {
        Some(stats) => Ok(stats),
        None => load_stream_stats(db, session),
    }
}

/// Check the active owner and turn in the writing transaction. Return whether
/// the turn started and any current statistics from the same snapshot.
fn check_stream_write(
    tx: &Transaction<'_>,
    owner: &str,
    session: &str,
    turn_id: Option<&str>,
    terminal: bool,
) -> Result<(bool, Option<StreamStats>), Error> {
    let Some(turn_id) = turn_id else {
        require_owner(tx, owner, session)?;
        return Ok((false, None));
    };
    let (recorded, stats) = if let Ok(mut stmt) = tx.prepare_cached(
        "SELECT
            (SELECT EXISTS(SELECT 1 FROM sessions WHERE id=?1 AND user_id=?2 AND status='active')),
            (SELECT COALESCE(MAX(log_id),0) FROM session_events WHERE session_id=?1),
            t.session_id, t.owner_id, t.state,
            s.max_log_id, s.stream_count, s.stream_bytes, s.max_frame_bytes,
            s.has_rollback, s.has_provider_frames, s.last_special_stream_log_id, s.all_valid_type
         FROM (SELECT 1)
         LEFT JOIN rust_chat_turns t ON t.turn_id=?3
         LEFT JOIN rust_chat_stream_stats s ON s.session_id=?1",
    ) {
        let mut rows = stmt.query(params![session, owner, turn_id])?;
        let row = rows.next()?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        if !row.get::<_, bool>(0)? {
            return Err("Active session is unavailable".into());
        }
        let recorded = match (row.get(2)?, row.get(3)?, row.get(4)?) {
            (Some(s), Some(o), Some(state)) => Some((s, o, state)),
            _ => None,
        };
        let current_max: i64 = row.get(1)?;
        let stats = if row.get::<_, Option<i64>>(5)? == Some(current_max) {
            Some(StreamStats::from_row(row, 5)?)
        } else {
            None
        };
        (recorded, stats)
    } else {
        // Older databases may lack either the lifecycle or the stats table.
        require_owner(tx, owner, session)?;
        const TURN: &str = "SELECT session_id,owner_id,state FROM rust_chat_turns WHERE turn_id=?";
        let mut stmt = match tx.prepare_cached(TURN) {
            Ok(stmt) => stmt,
            Err(_) => {
                ensure_lifecycle_schema(tx)?;
                tx.prepare_cached(TURN)?
            }
        };
        let recorded = stmt
            .query_row([turn_id], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })
            .optional()?;
        (recorded, None)
    };
    match recorded {
        Some((s, o, state)) if s == session && o == owner && state == "started" => {
            Ok((true, stats))
        }
        Some(_) => Err("Chat turn is no longer active".into()),
        // Early failures can occur before a turn record exists.
        None if terminal => Ok((false, stats)),
        None => Err("Chat turn has not started".into()),
    }
}

// Do not forward database messages, SQL or chat identifiers to the log.
fn queued_append_category(error: &Error) -> &'static str {
    use crate::db::worker::DatabaseError;
    let error = match error.downcast_ref::<DatabaseError>() {
        Some(DatabaseError::Operation(inner)) => inner,
        Some(DatabaseError::Busy) => return "busy",
        Some(_) => return "worker",
        None => error,
    };
    if let Some(sql) = error.downcast_ref::<rusqlite::Error>() {
        return match sql.sqlite_error_code() {
            Some(rusqlite::ErrorCode::ConstraintViolation) => "constraint",
            Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked) => "busy",
            _ => "database",
        };
    }
    match error.to_string().as_str() {
        "Active session is unavailable" => "ownership",
        "Chat changed before submission" => "submission",
        "Chat profile changed before admission" => "profile",
        "Chat stopped before start" => "cancelled",
        "Existing non-native model history requires an explicit importer" => "history",
        "Client message ID already exists" => "duplicate",
        _ => "unknown",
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
    fn queued_append_categories_hide_error_details() {
        use super::{Error, queued_append_category};
        let raw: Error = "fixture private content".into();
        assert_eq!(queued_append_category(&raw), "unknown");
        let guard: Error = "Chat changed before submission".into();
        assert_eq!(queued_append_category(&guard), "submission");
        let db = rusqlite::Connection::open_in_memory().unwrap();
        let sql: Error = db
            .execute_batch("CREATE TABLE t(id PRIMARY KEY); INSERT INTO t VALUES(1),(1)")
            .unwrap_err()
            .into();
        assert_eq!(queued_append_category(&sql), "constraint");

        use crate::db::worker::DatabaseError;
        for (error, expected) in [(raw, "unknown"), (guard, "submission"), (sql, "constraint")] {
            let wrapped: Error = Box::new(DatabaseError::Operation(error));
            assert_eq!(queued_append_category(&wrapped), expected);
        }
        let busy: Error = Box::new(DatabaseError::Busy);
        let closed: Error = Box::new(DatabaseError::Closed);
        assert_eq!(queued_append_category(&busy), "busy");
        assert_eq!(queued_append_category(&closed), "worker");
    }

    #[test]
    fn stream_checks_agree_with_and_without_cached_statistics() {
        let mut db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE sessions(id TEXT PRIMARY KEY, user_id TEXT, status TEXT);
             INSERT INTO sessions VALUES ('s','owner','active');
             CREATE TABLE session_events(session_id TEXT, log_id INTEGER);",
        )
        .unwrap();
        for cached in [false, true] {
            let tx = db.transaction().unwrap();
            if cached {
                super::ensure_lifecycle_schema(&tx).unwrap();
                tx.execute_batch(crate::runtime::chat_projection::STREAM_STATS_SCHEMA)
                    .unwrap();
            }
            let check = |owner, terminal| {
                super::check_stream_write(&tx, owner, "s", Some("turn"), terminal)
            };
            assert!(check("owner", false).is_err());
            assert_eq!(check("owner", true).unwrap(), (false, None));
            tx.execute(
                "INSERT INTO rust_chat_turns VALUES ('turn','s','owner','started',1,NULL)",
                [],
            )
            .unwrap();
            for terminal in [false, true] {
                assert!(check("other", terminal).is_err());
                assert!(check("owner", terminal).unwrap().0);
            }
            if cached {
                tx.execute(
                    "INSERT INTO rust_chat_stream_stats VALUES ('s',0,2,12,8,0,1,0,1)",
                    [],
                )
                .unwrap();
                assert_eq!(check("owner", false).unwrap().1.unwrap().stream_count, 2);
                tx.execute("INSERT INTO session_events VALUES ('s',1)", [])
                    .unwrap();
                assert!(check("owner", false).unwrap().1.is_none());
            }
            tx.execute("UPDATE rust_chat_turns SET state='closed'", [])
                .unwrap();
            assert!(check("owner", true).is_err());
            assert!(check("owner", false).is_err());
            tx.rollback().unwrap();
        }
    }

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
    use crate::runtime::chat_events::Message;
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
    fn encoded_batch(
        events: impl IntoIterator<Item = Value>,
    ) -> Vec<(Value, String, Option<String>)> {
        events
            .into_iter()
            .map(|event| {
                let data = event.to_string();
                (event, data, None)
            })
            .collect()
    }

    #[tokio::test]
    async fn mixed_stream_writes_preserve_reviews_client_order_and_rebuilt_stats() {
        let auth = open(Path::new(":memory:"));
        let adapter = store(&auth);
        let (mut client, _) = adapter.events.subscribe("session", "owner").unwrap();
        let change = |path| json!({"type":"file_changed","path":path,"name":path});
        adapter.append_stream_event(change("a")).await.unwrap();
        auth.with_database(|db| {
            db.execute_batch("UPDATE session_state SET value=json_set(value,'$[0].state','accepted')
                WHERE session_id='session' AND key='changed_files';
                CREATE TEMP TABLE writes(n INTEGER);
                CREATE TEMP TRIGGER count_reviews AFTER UPDATE ON session_state WHEN NEW.key='changed_files'
                BEGIN INSERT INTO writes VALUES(1); END;")?;
            Ok(())
        }).await.unwrap();
        adapter
            .append_stream_events_batch(encoded_batch([
                change("a"),
                change("b"),
                change("b"),
                change("c"),
                json!({"type":"tool.start","sessionId":"session","callId":"id","tool":"Read"}),
                json!({"type":"content_rollback","providerAttemptId":"private"}),
                json!({"type":"token","content":"✓"}),
            ]))
            .await
            .unwrap();
        adapter
            .append_stream_terminal(json!({"type":"done"}))
            .await
            .unwrap();
        for (index, kind) in [
            "file_changed",
            "file_changed",
            "file_changed",
            "file_changed",
            "file_changed",
            "tool_start",
            "content_rollback",
            "token",
            "done",
        ]
        .into_iter()
        .enumerate()
        {
            let Message::Durable(frame) = client.try_recv().unwrap() else {
                panic!("expected durable frame")
            };
            assert_eq!(frame.log_id, index as i64 + 1);
            let event: Value = serde_json::from_str(&frame.data).unwrap();
            assert_eq!(event["type"], kind);
            assert!(event.get("providerAttemptId").is_none());
            if kind == "tool_start" {
                assert_eq!(event["call_id"], "id");
            }
        }
        assert!(client.try_recv().is_err());
        auth.with_database(|db| {
            let state =
                crate::services::json_state::SessionStateService::new(db).get("session", None)?;
            assert_eq!(
                state["changed_files"],
                json!([
                    {"path":"a","name":"a","state":"accepted"},
                    {"path":"b","name":"b","state":"undecided"},
                    {"path":"c","name":"c","state":"undecided"}
                ])
            );
            assert_eq!(
                db.query_row("SELECT COUNT(*) FROM writes", [], |row| row
                    .get::<_, i64>(0))?,
                1
            );
            let stats = read_fresh_stream_stats(db, "session")?.unwrap();
            assert_eq!(stats, recompute_stream_stats(db, "session")?);
            assert_eq!(
                (
                    stats.max_log_id,
                    stats.stream_count,
                    stats.last_special_stream_log_id
                ),
                (9, 9, 7)
            );
            assert!(stats.has_provider_frames && stats.has_rollback && stats.all_valid_type);
            Ok(())
        })
        .await
        .unwrap();
        auth.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn immediate_stream_writes_wait_for_a_competing_sqlite_transaction() {
        async fn append_during_lock(
            competing_writer: &Connection,
            append: impl std::future::Future<Output = Result<(), String>>,
        ) {
            use std::time::Duration;

            competing_writer.execute_batch("BEGIN IMMEDIATE").unwrap();
            let mut append = std::pin::pin!(append);
            tokio::select! {
                result = &mut append => panic!("stream append ended before lock release: {result:?}"),
                _ = tokio::time::sleep(Duration::from_millis(100)) => {}
            }
            competing_writer.execute_batch("COMMIT").unwrap();
            tokio::time::timeout(Duration::from_secs(2), &mut append)
                .await
                .unwrap()
                .unwrap();
        }

        let path = artifact_database();
        let auth = open(&path);
        let turn = store(&auth).with_turn().with_immediate_stream_writes();
        turn.append(TurnEvent::User {
            content: "hello".into(),
        })
        .await
        .unwrap();

        let competing_writer = Connection::open(path).unwrap();
        let event = json!({"type":"token","content":"first"});
        let data = event.to_string();
        append_during_lock(
            &competing_writer,
            turn.append_stream_event_serialized(event, data, None),
        )
        .await;
        let batch =
            encoded_batch(["second", "third"].map(|text| json!({"type":"token","content":text})));
        append_during_lock(&competing_writer, turn.append_stream_events_batch(batch)).await;

        let stored = auth
            .with_database(|db| {
                let mut statement = db.prepare(
                    "SELECT json_extract(payload, '$.content') FROM session_events
                     WHERE session_id = 'session' AND type = ? AND json_extract(payload, '$.type') = 'token'
                     ORDER BY log_id",
                )?;
                let rows = statement.query_map([STREAM_EVENT_TYPE], |row| row.get::<_, String>(0))?;
                Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
            })
            .await
            .unwrap();
        assert_eq!(stored, ["first", "second", "third"]);
        drop(competing_writer);
        auth.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn sidebar_activity_advances_at_turn_completion() {
        let auth = open(Path::new(":memory:"));
        let turn = store(&auth).with_turn();
        turn.append(TurnEvent::User {
            content: "hello".into(),
        })
        .await
        .unwrap();
        // A clock adjustment must not put completion before the prompt.
        let viewed = "2099-10-21T00:00:00.000Z";
        auth.with_database(move |db| {
            db.execute(
                "UPDATE sessions SET last_active_at=?1,viewed_at=?1 WHERE id='session'",
                [viewed],
            )?;
            Ok(())
        })
        .await
        .unwrap();
        turn.append(TurnEvent::Assistant {
            content: "hello back".into(),
            thinking: String::new(),
            tool_calls: vec![],
        })
        .await
        .unwrap();
        let during_turn = auth
            .with_database(|db| {
                Ok(db.query_row(
                    "SELECT last_active_at FROM sessions WHERE id='session'",
                    [],
                    |row| row.get::<_, String>(0),
                )?)
            })
            .await
            .unwrap();
        assert_eq!(
            during_turn, viewed,
            "saving an intermediate event must not make a read chat unread"
        );

        turn.append_stream_terminal(json!({"type":"done"}))
            .await
            .unwrap();
        auth.with_database(move |db| {
            let (activity, frame): (String, String) = db.query_row(
                "SELECT s.last_active_at, e.payload FROM sessions s JOIN session_events e ON e.session_id=s.id WHERE s.id='session' AND e.type=?1 ORDER BY e.log_id DESC LIMIT 1",
                [STREAM_EVENT_TYPE],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            assert!(activity.as_str() > viewed, "completion activity {activity} must follow prompt activity {viewed}");
            let frame: Value = serde_json::from_str(&frame)?;
            assert_eq!(frame["last_active_at"], activity);
            let sessions = crate::services::sessions::SessionService::new(db);
            sessions.mark_viewed("session", Some("owner"), frame["last_active_at"].as_str())?;
            assert_eq!(sessions.get("session", Some("owner"))?.unwrap().viewed_at.as_deref(), Some(activity.as_str()));
            Ok(())
        }).await.unwrap();
        auth.shutdown().await.unwrap();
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
        let (mut live, _) = adapter.events.subscribe("session", "owner").unwrap();
        let file = json!({"type":"file_changed","path":"a","name":"first"});
        let batch = encoded_batch([file.clone(), start.clone()]);
        assert!(adapter.append_stream_events_batch(batch).await.is_err());
        auth.with_database(|db| {
            let state = crate::services::json_state::SessionStateService::new(db).get("session", None)?;
            assert!(!state.contains_key("changed_files"));
            db.execute_batch("CREATE TRIGGER reject_review BEFORE INSERT ON session_state
                WHEN NEW.key='changed_files' BEGIN SELECT RAISE(ABORT, 'fixture review failure'); END;")?;
            Ok(())
        }).await.unwrap();
        assert!(adapter.append_stream_event(file).await.is_err());
        assert!(live.try_recv().is_err());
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
            db.execute_batch("DROP TRIGGER reject_thread_tool; DROP TRIGGER reject_review")?;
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
    async fn terminal_followup_consumption_rolls_back_with_a_failed_request() {
        use crate::runtime::chat_projection::{ReceiptWrite, record_terminal_receipt};
        use crate::services::background_command_monitor::ExecutionSnapshot;
        let auth = open(Path::new(":memory:"));
        let receipt = record_terminal_receipt(
            &auth,
            EventBus::new(),
            "owner".into(),
            "session".into(),
            &ExecutionSnapshot {
                terminal_id: "term".into(),
                execution_id: "exec".into(),
                status: "completed".into(),
                output: "".into(),
                exit_code: Some(0.0),
                duration_ms: 20.0,
            },
            "Terminal finished".into(),
            true,
        )
        .await
        .unwrap();
        let ReceiptWrite::Recorded {
            followup: Some(log_id),
            ..
        } = receipt
        else {
            panic!("expected a pending delivery");
        };
        reconcile_startup(&auth).await.unwrap();
        auth.with_database(|db| {
            db.execute_batch("CREATE TRIGGER reject_request BEFORE INSERT ON session_events WHEN NEW.type='rust.chat.stream' BEGIN SELECT RAISE(ABORT, 'injected'); END;")?;
            Ok(())
        }).await.unwrap();
        let request = || TurnEvent::SyntheticUser {
            content: "Terminal finished".into(),
            notice: None,
        };
        let delivery = || {
            store(&auth)
                .with_turn()
                .with_terminal_followup(log_id)
                .with_recovery("{}".into(), 0, ProcessCancellation::default())
        };
        assert!(delivery().append(request()).await.is_err());
        auth.with_database(|db| {
            db.execute_batch("DROP TRIGGER reject_request")?;
            assert_eq!(terminal_followups::list(db, None)?.len(), 1);
            Ok(())
        })
        .await
        .unwrap();
        let admitted = delivery();
        admitted.append(request()).await.unwrap();
        admitted
            .append_stream_terminal(json!({"type":"done"}))
            .await
            .unwrap();
        assert!(
            delivery().append(request()).await.is_err(),
            "stale delivery"
        );
        reconcile_startup(&auth).await.unwrap();
        auth.with_database(|db| {
            assert!(terminal_followups::list(db, None)?.is_empty());
            Ok(())
        })
        .await
        .unwrap();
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
    async fn redeploy_renews_only_stable_success_once_per_recovered_turn() {
        let auth = open(&artifact_database());
        for (kind, ok, elapsed, expected) in [
            ("tool_result", true, 299_999, 3),
            ("tool.result", false, 300_000, 3),
            ("token", true, 300_000, 3),
            ("tool.result", true, 300_000, 0),
            ("tool_result", true, 300_001, 0),
        ] {
            let turn = store(&auth).with_turn().with_recovery(
                "{}".into(),
                3,
                ProcessCancellation::default(),
            );
            turn.append(TurnEvent::User {
                content: "resume".into(),
            })
            .await
            .unwrap();
            let id = format!("call-{elapsed}-{ok}-{kind}");
            let frame = match kind {
                "tool_result" => {
                    turn.append(TurnEvent::Assistant {
                        content: String::new(),
                        thinking: String::new(),
                        tool_calls: vec![OpenAiToolCall {
                            id: id.clone(),
                            kind: "function".into(),
                            function: OpenAiFunction {
                                name: "terminal".into(),
                                arguments: "{}".into(),
                            },
                        }],
                    })
                    .await
                    .unwrap();
                    turn.append_stream_event(
                        json!({"type":"tool_start","call_id":id,"tool":"terminal","args":{}}),
                    )
                    .await
                    .unwrap();
                    turn.append(TurnEvent::Tool {
                        tool_call_id: id.clone(),
                        name: "terminal".into(),
                        result: ToolResult::message(ok, "finished"),
                    })
                    .await
                    .unwrap();
                    json!({"type":kind,"call_id":id,"tool":"terminal","ok":ok,"message":"finished"})
                }
                "tool.result" => {
                    turn.append_stream_event(json!({"type":"tool.start","sessionId":"session","callId":id,"tool":"terminal","args":{}})).await.unwrap();
                    json!({"type":kind,"sessionId":"session","callId":id,"tool":"terminal","ok":ok,"message":"finished"})
                }
                _ => json!({"type":kind,"content":"partial","ok":ok}),
            };
            turn.append_stream_event(frame).await.unwrap();
            auth.with_database(move |db| {
                db.execute("UPDATE session_events SET created_at=1000 WHERE log_id=(SELECT request_log_id FROM rust_chat_turns WHERE state='started')", [])?;
                db.execute("UPDATE session_events SET created_at=? WHERE log_id=(SELECT MAX(log_id) FROM session_events)", [1000+elapsed])?;
                Ok(())
            }).await.unwrap();
            reconcile_startup(&auth).await.unwrap();
            auth.with_database(move |db| {
                let attempts: i64 =
                    db.query_row("SELECT attempts FROM rust_chat_recovery", [], |r| r.get(0))?;
                assert_eq!(attempts, expected, "{kind} {ok} {elapsed}");
                db.execute("UPDATE rust_chat_recovery SET attempts=3", [])?;
                Ok(())
            })
            .await
            .unwrap();
            reconcile_startup(&auth).await.unwrap();
            auth.with_database(|db| {
                let attempts: i64 =
                    db.query_row("SELECT attempts FROM rust_chat_recovery", [], |r| r.get(0))?;
                assert_eq!(attempts, 3);
                Ok(())
            })
            .await
            .unwrap();
        }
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
        // The interrupted terminal also records the sidebar error marker in
        // the same commit, matching a live error terminal.
        let metadata: String = restarted
            .with_database(|db| {
                Ok(db.query_row(
                    "SELECT metadata FROM sessions WHERE id='session'",
                    [],
                    |row| row.get(0),
                )?)
            })
            .await
            .unwrap();
        let metadata: Value = serde_json::from_str(&metadata).unwrap();
        assert_eq!(
            metadata["chat"]["lastError"],
            "Chat turn interrupted by gateway restart"
        );
        assert!(metadata["chat"]["lastErrorAt"].is_string());
        assert_eq!(store(&restarted).load().await.unwrap().len(), 1);
        restarted.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn a_successful_turn_clears_the_previous_chat_error() {
        let auth = open(Path::new(":memory:"));
        let failed = store(&auth).with_turn();
        failed
            .append(TurnEvent::User {
                content: "first".into(),
            })
            .await
            .unwrap();
        failed
            .append_stream_terminal(json!({"type":"error","message":"Provider unavailable"}))
            .await
            .unwrap();

        async fn metadata(auth: &AuthState) -> Value {
            let metadata: String = auth
                .with_database(|db| {
                    Ok(db.query_row(
                        "SELECT metadata FROM sessions WHERE id='session'",
                        [],
                        |row| row.get(0),
                    )?)
                })
                .await
                .unwrap();
            serde_json::from_str(&metadata).unwrap()
        }
        let failed_chat = metadata(&auth).await;
        assert_eq!(failed_chat["chat"]["lastError"], "Provider unavailable");
        assert!(failed_chat["chat"]["lastErrorAt"].is_string());

        let retry = store(&auth).with_turn();
        retry
            .append(TurnEvent::User {
                content: "retry".into(),
            })
            .await
            .unwrap();
        retry
            .append_stream_terminal(json!({"type":"done"}))
            .await
            .unwrap();
        let recovered = metadata(&auth).await;
        assert!(recovered["chat"].get("lastError").is_none());
        assert!(recovered["chat"].get("lastErrorAt").is_none());
        assert!(
            failed
                .append_stream_terminal(json!({"type":"error","message":"stale"}))
                .await
                .is_err()
        );
        assert_eq!(metadata(&auth).await, recovered);
        auth.shutdown().await.unwrap();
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
    async fn usage_is_saved_to_the_finished_reply_and_visible_in_history() {
        let auth = open(Path::new(":memory:"));
        let turn = store(&auth).with_turn();
        turn.append(TurnEvent::User {
            content: "question".into(),
        })
        .await
        .unwrap();
        turn.append(TurnEvent::Assistant {
            content: "answer".into(),
            thinking: String::new(),
            tool_calls: vec![],
        })
        .await
        .unwrap();
        let usage = json!({"provider":"muse","model":"test","usageSummary":{"totalTokens":19}});
        turn.finish_turn(json!({"type":"done"}), Box::new(()), Some(usage))
            .await
            .unwrap();
        auth.with_database(|db| {
            let count: i64 = db.query_row(
                "SELECT json_extract(context_flow,'$.usageSummary.totalTokens') FROM messages
                 WHERE session_id='session' AND role='assistant'",
                [],
                |row| row.get(0),
            )?;
            assert_eq!(count, 19);
            Ok(())
        })
        .await
        .unwrap();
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
    async fn existing_full_stream_can_continue_and_reopen_without_losing_frames() {
        const OLD_LIMIT: i64 = 65_536;
        let path = artifact_database();
        let auth = open(&path);
        let adapter = store(&auth);
        adapter
            .append(TurnEvent::User {
                content: "first".into(),
            })
            .await
            .unwrap();
        auth.with_database(|db| {
            // Include the existing request frame. Bypass the cache to exercise stale statistics.
            let tx = db.unchecked_transaction()?;
            {
                let mut insert = tx.prepare(
                    "INSERT INTO session_events(session_id,log_id,type,payload,created_at)
                     VALUES('session',?,?,?,0)",
                )?;
                for id in 3..=OLD_LIMIT + 1 {
                    insert.execute(params![
                        id,
                        STREAM_EVENT_TYPE,
                        r#"{"type":"context_usage"}"#
                    ])?;
                }
            }
            tx.commit()?;
            Ok(())
        })
        .await
        .unwrap();
        let bus = EventBus::new();
        let (mut receiver, _) = bus.subscribe("session", "owner").unwrap();
        let turn = store(&auth).with_events(bus).with_turn();
        turn.check_turn_ready().await.unwrap();
        turn.append(TurnEvent::User {
            content: "continue".into(),
        })
        .await
        .unwrap();
        let Message::Durable(start) = receiver.try_recv().unwrap() else {
            panic!("expected durable request")
        };
        assert_eq!(start.log_id, OLD_LIMIT + 3);
        assert!(adapter.check_turn_ready().await.is_err());
        let frames = encoded_batch(["a", "b"].map(|text| json!({"type":"token","content":text})));
        turn.append_stream_events_batch(frames).await.unwrap();
        turn.append(TurnEvent::Assistant {
            content: "ab".into(),
            thinking: String::new(),
            tool_calls: vec![],
        })
        .await
        .unwrap();
        turn.append_stream_terminal(json!({"type":"done"}))
            .await
            .unwrap();
        adapter.check_turn_ready().await.unwrap();
        auth.shutdown().await.unwrap();

        let restarted = open(&path);
        restarted
            .with_database(|db| {
                let tx = db.unchecked_transaction()?;
                let cached = read_fresh_stream_stats(&tx, "session")?.unwrap();
                assert_eq!(cached.stream_count, OLD_LIMIT + 4);
                assert_eq!(cached, recompute_stream_stats(&tx, "session")?);
                super::super::chat_projection::project_log(&tx, "session")?;
                tx.commit()?;
                Ok(())
            })
            .await
            .unwrap();
        let page = super::super::chat_projection::project_messages(
            restarted.clone(),
            "owner".into(),
            "session".into(),
            None,
            None,
        )
        .await
        .unwrap();
        assert_eq!(page["messages"][0]["content"], "first");
        assert_eq!(page["messages"][1]["content"], "continue");
        assert_eq!(page["messages"][2]["content"], "ab");
        assert_eq!(page["streaming"], false);
        store(&restarted).check_turn_ready().await.unwrap();
        restarted.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn turn_readiness_checks_ownership_and_frame_kind() {
        let auth = open(Path::new(":memory:"));
        let adapter = store(&auth);
        adapter.check_turn_ready().await.unwrap();
        let other = SqliteTurnStore::new(auth.clone(), "other".into(), "session".into()).unwrap();
        assert!(other.check_turn_ready().await.is_err());
        assert!(other.check_capacity(1, 128, 128).await.is_err());
        assert!(
            adapter
                .check_capacity(1, MAX_EVENT_BYTES + 1, MAX_EVENT_BYTES + 1)
                .await
                .is_err()
        );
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
        auth.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn stream_bytes_can_cross_the_former_limit() {
        const OLD_BYTES: i64 = 128 * 1024 * 1024;
        let auth = open(Path::new(":memory:"));
        let adapter = store(&auth);
        auth.with_database(|db| {
            let empty = json!({"type":"context_usage","padding":""}).to_string();
            let payload = json!({"type":"context_usage","padding":"x".repeat(MAX_STREAM_EVENT_BYTES - empty.len())}).to_string();
            assert_eq!(payload.len(), MAX_STREAM_EVENT_BYTES);
            let tx = db.unchecked_transaction()?;
            {
                let mut insert = tx.prepare(
                    "INSERT INTO session_events(session_id,log_id,type,payload,created_at)
                     VALUES('session',?,?,?,0)",
                )?;
                for id in 1..=OLD_BYTES / MAX_STREAM_EVENT_BYTES as i64 {
                    insert.execute(params![id, STREAM_EVENT_TYPE, payload])?;
                }
            }
            tx.commit()?;
            Ok(())
        }).await.unwrap();
        adapter.check_turn_ready().await.unwrap();
        adapter
            .append_stream_event(json!({"type":"token","content":"new"}))
            .await
            .unwrap();
        adapter
            .append_stream_terminal(json!({"type":"done"}))
            .await
            .unwrap();
        auth.with_database(|db| {
            let stats = read_fresh_stream_stats(db, "session")?.unwrap();
            assert!(stats.stream_bytes > OLD_BYTES);
            assert_eq!(recompute_stream_stats(db, "session")?, stats);
            Ok(())
        })
        .await
        .unwrap();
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
    async fn long_reply_replays_partial_and_complete_text_once_across_restart() {
        let path = artifact_database();
        let auth = open(&path);
        let turn = store(&auth).with_turn();
        turn.append(TurnEvent::User {
            content: "start".into(),
        })
        .await
        .unwrap();
        let content = format!("L{} done", "🦀".repeat(55_000));
        // Six bytes per control character in JSON. The raw text fits in one
        // record, but encoding the complete answer exceeds the record budget.
        let chunk = "\u{1}".repeat(60_000);
        let thinking = chunk.repeat(3);
        for (kind, text) in [
            ("thinking", &chunk),
            ("thinking", &chunk),
            ("thinking", &chunk),
            ("token", &content),
        ] {
            turn.append_stream_event(json!({"type":kind,"content":text,"sessionId":"session","providerAttemptId":"kept"}))
                .await.unwrap();
        }
        let check = |auth: &AuthState| {
            super::super::chat_projection::project_messages(
                auth.clone(),
                "owner".into(),
                "session".into(),
                Some(5),
                None,
            )
        };
        let live = check(&auth).await.unwrap();
        assert!(live["messages"][1]["content"] == content);
        assert!(live["messages"][1]["thinking"] == thinking);
        turn.append(TurnEvent::Assistant {
            content: content.clone(),
            thinking: thinking.clone(),
            tool_calls: vec![],
        })
        .await
        .unwrap();
        turn.append_stream_terminal(json!({"type":"done"}))
            .await
            .unwrap();
        auth.shutdown().await.unwrap();

        let auth = open(&path);
        let saved = check(&auth).await.unwrap();
        assert_eq!(saved["messages"].as_array().unwrap().len(), 2);
        assert!(saved["messages"][1]["content"] == content);
        assert!(saved["messages"][1]["thinking"] == thinking);
        let (count, largest, cursor) = auth.with_database(|db| {
            Ok(db.query_row(
                "SELECT count(*),max(length(CAST(payload AS BLOB))),max(log_id) FROM session_events WHERE session_id='session' AND type=?",
                [EVENT_TYPE], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?))
            )?)
        }).await.unwrap();
        assert!(count > 2 && largest <= MAX_EVENT_BYTES as i64);
        assert_eq!(saved["seq"], cursor + 1);
        store(&auth)
            .append(TurnEvent::User {
                content: "follow up".into(),
            })
            .await
            .unwrap();
        let replay = store(&auth).load_history(Some(16 * 1024)).await.unwrap();
        assert!(
            matches!(replay.messages.last(), Some(TurnEvent::User {content}) if content == "follow up")
        );
        auth.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn long_reply_commits_all_records_and_tool_calls_atomically() {
        let auth = open(Path::new(":memory:"));
        let adapter = store(&auth);
        adapter
            .append(TurnEvent::User {
                content: "read".into(),
            })
            .await
            .unwrap();
        auth.with_database(|db| {
            db.execute_batch(
                "CREATE TRIGGER fail_second BEFORE INSERT ON session_events
                WHEN NEW.log_id=4 BEGIN SELECT RAISE(ABORT, 'fixture'); END;",
            )?;
            Ok(())
        })
        .await
        .unwrap();
        let event = TurnEvent::Assistant {
            content: "a".repeat(MAX_EVENT_BYTES + 1),
            thinking: "reason".into(),
            tool_calls: vec![OpenAiToolCall {
                id: "c".into(),
                kind: "function".into(),
                function: OpenAiFunction {
                    name: "read".into(),
                    arguments: "{}".into(),
                },
            }],
        };
        assert!(adapter.append(event.clone()).await.is_err());
        assert_eq!(adapter.load().await.unwrap().len(), 1);
        auth.with_database(|db| {
            db.execute_batch("DROP TRIGGER fail_second")?;
            Ok(())
        })
        .await
        .unwrap();
        adapter.append(event).await.unwrap();
        adapter
            .append(TurnEvent::Tool {
                name: "read".into(),
                tool_call_id: "c".into(),
                result: ToolResult::message(true, "ok"),
            })
            .await
            .unwrap();
        let loaded = adapter.load().await.unwrap();
        let mut bytes = 0;
        for (i, event) in loaded.iter().enumerate() {
            if let TurnEvent::Assistant {
                content,
                tool_calls,
                ..
            } = event
            {
                bytes += content.len();
                if i == loaded.len() - 2 {
                    assert_eq!(tool_calls.len(), 1);
                    assert_eq!(tool_calls[0].id, "c");
                } else {
                    assert!(tool_calls.is_empty());
                }
            }
        }
        assert_eq!(bytes, MAX_EVENT_BYTES + 1);
        let messages: Vec<_> = loaded.iter().map(TurnEvent::to_message).collect();
        super::super::chat_turn::validate_turn_history(&messages, 2 * MAX_EVENT_BYTES).unwrap();
        auth.shutdown().await.unwrap();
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
        let resumed = store(&restarted);
        resumed
            .append(TurnEvent::User {
                content: "q".repeat(450),
            })
            .await
            .unwrap();
        let short = resumed.load_history(Some(1024)).await.unwrap();
        assert!(short.prefix.tool_ids.contains("call-1"));
        assert!(matches!(short.messages.as_slice(), [
            TurnEvent::HistoryCheckpoint { .. }, TurnEvent::User { content }
        ] if content.len() == 450));
        assert_eq!(short.prompts, vec![(1, projected_user_id("session", 46))]);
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
                first_retained_id: Some(boundary.clone()),
                summary: summary.clone(),
                summarized_prompts: 1,
            },
            ProcessCancellation::default(),
        )
        .await
        .unwrap();
        let loaded = turn.load_history(Some(1024 * 1024)).await.unwrap();
        assert_eq!(loaded.checkpoint.unwrap().summary, summary);
        let short = turn.load_history(Some(4096)).await.unwrap();
        let saved = short.checkpoint.unwrap();
        assert_eq!(saved.summary, summary);
        assert_eq!(saved.first_retained, 0);
        assert_eq!(saved.first_retained_id, boundary);
        assert!(matches!(
            short.messages.first(),
            Some(TurnEvent::HistoryCheckpoint {
                first_retained_id: None,
                ..
            })
        ));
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
            .load_history(Some(1024 * 1024))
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
    async fn history_can_cross_both_former_limits_and_page_back_to_the_start() {
        const OLD_COUNT: usize = 16_384;
        let auth = open(Path::new(":memory:"));
        let adapter = store(&auth);
        auth.with_database(|db| {
            let payload = encode_event_envelope(&TurnEvent::User {
                content: "x".repeat(4096),
            })?;
            assert!(payload.len() * OLD_COUNT > 64 * 1024 * 1024);
            let tx = db.unchecked_transaction()?;
            {
                let mut insert = tx.prepare(
                    "INSERT INTO session_events(session_id,log_id,type,payload,created_at)
                     VALUES('session',?,'rust.chat.message',?,0)",
                )?;
                for id in 1..=OLD_COUNT as i64 {
                    insert.execute(params![id, payload])?;
                }
            }
            tx.commit()?;
            Ok(())
        })
        .await
        .unwrap();
        adapter.check_capacity(1, 128, 128).await.unwrap();
        adapter
            .append(TurnEvent::User {
                content: "continue".into(),
            })
            .await
            .unwrap();
        let page = |before| {
            super::super::chat_projection::project_messages(
                auth.clone(),
                "owner".into(),
                "session".into(),
                Some(1),
                before,
            )
        };
        let newest = page(None).await.unwrap();
        let oldest = page(Some("1".into())).await.unwrap();
        assert_eq!(newest["messages"][0]["content"], "continue");
        assert_eq!(oldest["messages"][0]["content"], "x".repeat(4096));
        let replay = adapter.load_history(Some(1024 * 1024)).await.unwrap();
        assert!(matches!(
            replay.messages.first(),
            Some(TurnEvent::HistoryCheckpoint { .. })
        ));
        assert!(
            matches!(replay.messages.last(), Some(TurnEvent::User { content }) if content == "continue")
        );
        assert!(replay.messages.len() < OLD_COUNT);
        assert_eq!(adapter.load().await.unwrap().len(), OLD_COUNT + 1);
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
