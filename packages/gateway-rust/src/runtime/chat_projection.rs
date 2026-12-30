//! Materialized UI messages for the explicitly enabled native turn log.
//! Rebuilds bounded records atomically with append; never overwrites foreign history.
use super::{
    chat_events::EventBus,
    chat_store::{MAX_STREAM_EVENT_BYTES, STREAM_EVENT_TYPE},
    chat_turn::TurnEvent,
};
use crate::{
    contracts::bounded_json::Utf16Text,
    routes::auth::{AuthState, Error},
    security::consent_manager::ConsentManager,
    services::{
        background_command_monitor::ExecutionSnapshot, history_tool_summary::summarize_tool_call,
        sessions::LiveSnapshot,
    },
    voice_assistant::VOICE_TRANSCRIPT_MESSAGE_PREFIX,
};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashSet},
    sync::Arc,
};

const EVENT_TYPE: &str = "rust.chat.message";
const INLINE_RECEIPT: &str = "\"inline-terminal-receipt\"";
const TERMINAL_RECEIPT_EVENT: &str = "rust.chat.terminal_receipt";
const MAX_TERMINAL_RECEIPT_BYTES: usize = 4096;
const MAX_TERMINAL_OUTPUTS: i64 = 100;
const TERMINAL_OUTPUT_SCHEMA: &str = "CREATE TABLE IF NOT EXISTS rust_chat_terminal_outputs (
    session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    owner_id TEXT NOT NULL,
    log_id INTEGER NOT NULL,
    terminal_id TEXT NOT NULL,
    execution_id TEXT NOT NULL,
    status TEXT NOT NULL,
    output BLOB NOT NULL,
    exit_code REAL,
    duration_ms REAL NOT NULL,
    PRIMARY KEY (session_id, log_id),
    UNIQUE (session_id, terminal_id, execution_id)
)";
const MAX_BYTES: usize = 8 * 1024 * 1024;
const SUMMARY_PAGE_BYTES: usize = 1024 * 1024 - 1024;
const HISTORY_ACCESS: &str = "SELECT s.last_active_at, s.user_id=?2 FROM sessions s
     WHERE s.id=?1 AND s.status='active' AND (s.user_id=?2 OR
        (?3 AND s.shared_with_project=1 AND EXISTS (
            SELECT 1 FROM projects p WHERE p.id=s.project_id AND p.status='active' AND
                (p.user_id=?2 OR EXISTS (
                    SELECT 1 FROM project_members m WHERE m.project_id=p.id AND m.user_id=?2
                ))
        ))
     )";
fn prefix(session: &str) -> String {
    format!("rust-chat:{session}:")
}

pub(super) fn projected_assistant_id(session: &str, log: i64) -> String {
    format!("{}{log}:assistant", prefix(session))
}

pub(super) fn projected_user_id(session: &str, log: i64) -> String {
    format!("{}{log}:user", prefix(session))
}

pub(crate) const CLIENT_IDS_SCHEMA: &str = "CREATE TABLE IF NOT EXISTS rust_chat_client_ids (client_id TEXT PRIMARY KEY, session_id TEXT NOT NULL, log_id INTEGER NOT NULL)";
/// The display segments a user turn was sent with, keyed by the turn's user log entry. They are the
/// user message's `segments`, which the Node gateway stores the same way.
pub(crate) const USER_SEGMENTS_SCHEMA: &str = "CREATE TABLE IF NOT EXISTS rust_chat_user_segments (session_id TEXT NOT NULL, log_id INTEGER NOT NULL, segments TEXT NOT NULL, PRIMARY KEY (session_id, log_id))";

// Only the fork service records these IDs, in the same transaction as the copy.
pub(crate) const FORK_MESSAGES_SCHEMA: &str = "CREATE TABLE IF NOT EXISTS rust_chat_fork_messages (
    session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    message_id TEXT NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    PRIMARY KEY (session_id, message_id)
);
CREATE INDEX IF NOT EXISTS rust_chat_fork_message_id ON rust_chat_fork_messages(message_id)";

pub(crate) const STREAM_STATS_SCHEMA: &str = "CREATE TABLE IF NOT EXISTS rust_chat_stream_stats (
    session_id TEXT PRIMARY KEY,
    max_log_id INTEGER NOT NULL,
    stream_count INTEGER NOT NULL,
    stream_bytes INTEGER NOT NULL,
    max_frame_bytes INTEGER NOT NULL,
    has_rollback INTEGER NOT NULL,
    has_provider_frames INTEGER NOT NULL,
    last_special_stream_log_id INTEGER NOT NULL,
    all_valid_type INTEGER NOT NULL
)";

pub(crate) const PROJECTION_STATE_SCHEMA: &str = "CREATE TABLE IF NOT EXISTS rust_chat_projection_state (
    session_id TEXT PRIMARY KEY,
    projected_log_id INTEGER NOT NULL,
    projected_event_count INTEGER NOT NULL,
    projected_message_count INTEGER NOT NULL,
    last_turn_log_id INTEGER NOT NULL,
    last_model_log_id INTEGER NOT NULL,
    last_created_at_ms INTEGER NOT NULL,
    has_complex_tables INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_session_events_session_type_log ON session_events(session_id, type, log_id)";

pub(crate) fn ensure_cache_schema(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch(STREAM_STATS_SCHEMA)?;
    db.execute_batch(PROJECTION_STATE_SCHEMA)?;
    Ok(())
}

#[derive(Clone, Copy, Default)]
pub(super) struct RuntimeTables {
    pub fork_messages: bool,
    pub user_segments: bool,
    pub client_ids: bool,
    pub briefings: bool,
    pub imports: bool,
    pub handoff: bool,
    pub stream_stats: bool,
    pub projection_state: bool,
}

pub(super) fn runtime_tables(db: &Connection) -> rusqlite::Result<RuntimeTables> {
    db.prepare_cached(
        "SELECT
            COALESCE(SUM(CASE WHEN name='rust_chat_fork_messages' THEN 1 ELSE 0 END),0),
            COALESCE(SUM(CASE WHEN name='rust_chat_user_segments' THEN 1 ELSE 0 END),0),
            COALESCE(SUM(CASE WHEN name='rust_chat_client_ids' THEN 1 ELSE 0 END),0),
            COALESCE(SUM(CASE WHEN name='rust_chat_briefings' THEN 1 ELSE 0 END),0),
            COALESCE(SUM(CASE WHEN name='rust_chat_imports' THEN 1 ELSE 0 END),0),
            COALESCE(SUM(CASE WHEN name='rust_chat_handoff' THEN 1 ELSE 0 END),0),
            COALESCE(SUM(CASE WHEN name='rust_chat_stream_stats' THEN 1 ELSE 0 END),0),
            COALESCE(SUM(CASE WHEN name='rust_chat_projection_state' THEN 1 ELSE 0 END),0)
         FROM sqlite_schema
         WHERE type='table' AND name IN (
            'rust_chat_fork_messages','rust_chat_user_segments','rust_chat_client_ids',
            'rust_chat_briefings','rust_chat_imports','rust_chat_handoff',
            'rust_chat_stream_stats','rust_chat_projection_state'
         )",
    )?
    .query_row([], |row| {
        Ok(RuntimeTables {
            fork_messages: row.get::<_, i64>(0)? > 0,
            user_segments: row.get::<_, i64>(1)? > 0,
            client_ids: row.get::<_, i64>(2)? > 0,
            briefings: row.get::<_, i64>(3)? > 0,
            imports: row.get::<_, i64>(4)? > 0,
            handoff: row.get::<_, i64>(5)? > 0,
            stream_stats: row.get::<_, i64>(6)? > 0,
            projection_state: row.get::<_, i64>(7)? > 0,
        })
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct StreamStats {
    pub max_log_id: i64,
    pub stream_count: i64,
    pub stream_bytes: i64,
    pub max_frame_bytes: i64,
    pub has_rollback: bool,
    pub has_provider_frames: bool,
    pub last_special_stream_log_id: i64,
    pub all_valid_type: bool,
}

pub(super) fn classify_stream_event(event: &Value) -> (bool, bool, bool, bool) {
    let kind = event.get("type").and_then(Value::as_str);
    let valid_type = kind.is_some();
    let is_rollback = kind == Some("content_rollback");
    let is_provider = matches!(kind, Some("tool.start" | "tool.result" | "tool.output"))
        || (kind == Some("activity") && event.get("kind").and_then(Value::as_str) == Some("plan"));
    let is_special = !matches!(
        kind,
        Some("token" | "thinking" | "request" | "context_usage" | "done")
    );
    (valid_type, is_rollback, is_provider, is_special)
}

fn max_session_log(db: &Connection, session: &str) -> rusqlite::Result<i64> {
    db.prepare_cached("SELECT COALESCE(MAX(log_id),0) FROM session_events WHERE session_id=?1")?
        .query_row([session], |row| row.get(0))
}

pub(super) fn read_fresh_stream_stats(
    db: &Connection,
    session: &str,
) -> rusqlite::Result<Option<(StreamStats, i64)>> {
    let current_max = max_session_log(db, session)?;
    let stmt = match db.prepare_cached(
        "SELECT max_log_id,stream_count,stream_bytes,max_frame_bytes,has_rollback,has_provider_frames,last_special_stream_log_id,all_valid_type
         FROM rust_chat_stream_stats WHERE session_id=?1",
    ) {
        Ok(stmt) => stmt,
        Err(_) => return Ok(None),
    };
    let mut stmt = stmt;
    let row = stmt
        .query_row([session], |row| {
            Ok(StreamStats {
                max_log_id: row.get(0)?,
                stream_count: row.get(1)?,
                stream_bytes: row.get(2)?,
                max_frame_bytes: row.get(3)?,
                has_rollback: row.get::<_, i64>(4)? != 0,
                has_provider_frames: row.get::<_, i64>(5)? != 0,
                last_special_stream_log_id: row.get(6)?,
                all_valid_type: row.get::<_, i64>(7)? != 0,
            })
        })
        .optional()?;
    Ok(row
        .filter(|stats| stats.max_log_id == current_max)
        .map(|stats| (stats, current_max)))
}

pub(super) fn recompute_stream_stats(db: &Connection, session: &str) -> Result<StreamStats, Error> {
    let current_max = max_session_log(db, session)?;
    let mut stmt = db.prepare_cached(
        "SELECT log_id,payload,length(CAST(payload AS BLOB)) FROM session_events
         WHERE session_id=?1 AND type=?2 ORDER BY log_id",
    )?;
    let mut rows = stmt.query(params![session, STREAM_EVENT_TYPE])?;
    let mut stats = StreamStats {
        max_log_id: current_max,
        stream_count: 0,
        stream_bytes: 0,
        max_frame_bytes: 0,
        has_rollback: false,
        has_provider_frames: false,
        last_special_stream_log_id: 0,
        all_valid_type: true,
    };
    while let Some(row) = rows.next()? {
        let log_id: i64 = row.get(0)?;
        let size: i64 = row.get(2)?;
        stats.stream_count += 1;
        stats.stream_bytes = stats.stream_bytes.saturating_add(size);
        if !(0..=MAX_STREAM_EVENT_BYTES as i64).contains(&size) {
            return Err("Stream frame exceeds limits".into());
        }
        stats.max_frame_bytes = stats.max_frame_bytes.max(size);
        if let Ok(raw) = row.get_ref(1).and_then(|v| Ok(v.as_str()?))
            && let Ok(val) = serde_json::from_str::<Value>(raw)
        {
            let (valid_type, is_rollback, is_provider, is_special) = classify_stream_event(&val);
            if !valid_type {
                stats.all_valid_type = false;
            }
            stats.has_rollback |= is_rollback;
            stats.has_provider_frames |= is_provider;
            if is_special {
                stats.last_special_stream_log_id = log_id;
            }
        } else {
            stats.all_valid_type = false;
            stats.last_special_stream_log_id = log_id;
        }
    }
    Ok(stats)
}

pub(super) fn save_stream_stats(
    db: &Connection,
    session: &str,
    stats: StreamStats,
) -> rusqlite::Result<()> {
    let exec = |db: &Connection| -> rusqlite::Result<()> {
        db.prepare_cached(
            "INSERT INTO rust_chat_stream_stats
                (session_id,max_log_id,stream_count,stream_bytes,max_frame_bytes,has_rollback,has_provider_frames,last_special_stream_log_id,all_valid_type)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)
             ON CONFLICT(session_id) DO UPDATE SET
                max_log_id=excluded.max_log_id,
                stream_count=excluded.stream_count,
                stream_bytes=excluded.stream_bytes,
                max_frame_bytes=excluded.max_frame_bytes,
                has_rollback=excluded.has_rollback,
                has_provider_frames=excluded.has_provider_frames,
                last_special_stream_log_id=excluded.last_special_stream_log_id,
                all_valid_type=excluded.all_valid_type",
        )?
        .execute(params![
            session,
            stats.max_log_id,
            stats.stream_count,
            stats.stream_bytes,
            stats.max_frame_bytes,
            i64::from(stats.has_rollback),
            i64::from(stats.has_provider_frames),
            stats.last_special_stream_log_id,
            i64::from(stats.all_valid_type),
        ])?;
        Ok(())
    };
    if exec(db).is_err() {
        db.execute_batch(STREAM_STATS_SCHEMA)?;
        exec(db)?;
    }
    Ok(())
}

pub(super) fn advance_stream_stats_max_log(
    db: &Connection,
    session: &str,
    prev_max: i64,
    new_max: i64,
) {
    if let Ok(mut stmt) = db.prepare_cached(
        "UPDATE rust_chat_stream_stats SET max_log_id=?2 WHERE session_id=?1 AND max_log_id=?3",
    ) {
        let _ = stmt.execute(params![session, new_max, prev_max]);
    }
}

pub(crate) fn has_fork_messages(db: &Connection) -> Result<bool, Error> {
    Ok(db
        .prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='rust_chat_fork_messages')",
        )?
        .query_row([], |row| row.get(0))?)
}

#[allow(dead_code)]
fn has_user_segments(db: &Connection) -> Result<bool, Error> {
    Ok(db
        .prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='rust_chat_user_segments')",
        )?
        .query_row([], |row| row.get(0))?)
}

#[allow(dead_code)]
fn has_client_ids(db: &Connection) -> Result<bool, Error> {
    Ok(db
        .prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='rust_chat_client_ids')",
        )?
        .query_row([], |row| row.get(0))?)
}

/// Only profile messages written by the notification service are admitted.
/// The event cursor keeps a briefing behind the turn that was already active.
pub(crate) fn register_briefing(
    db: &Connection,
    session: &str,
    message: &str,
) -> rusqlite::Result<()> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS rust_chat_briefings(
        message_id TEXT PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
        session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
        after_log INTEGER NOT NULL);
        CREATE INDEX IF NOT EXISTS rust_chat_briefing_position ON rust_chat_briefings(session_id,after_log)")?;
    db.execute(
        "INSERT INTO rust_chat_briefings(message_id,session_id,after_log)
        VALUES(?1,?2,(SELECT COALESCE(max(log_id),0) FROM session_events WHERE session_id=?2))",
        params![message, session],
    )?;
    Ok(())
}

pub(super) fn has_briefings(db: &Connection) -> rusqlite::Result<bool> {
    db.prepare_cached(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='rust_chat_briefings')",
    )?
    .query_row([], |r| r.get(0))
}

pub(super) fn has_foreign_history_with_tables(
    db: &Connection,
    session: &str,
    tables: RuntimeTables,
) -> Result<bool, Error> {
    let prefix = prefix(session);
    // Fast common path when no optional history tables exist.
    if !tables.client_ids && !tables.fork_messages && !tables.briefings && !tables.imports {
        return Ok(db
            .prepare_cached(
                "SELECT EXISTS(SELECT 1 FROM messages WHERE session_id=?1 AND substr(id,1,length(?2))<>?2)",
            )?
            .query_row(params![session, prefix], |row| row.get(0))?);
    }
    // Client-supplied user message IDs are native once recorded for this session.
    let mut sql = String::from(
        "SELECT EXISTS(SELECT 1 FROM messages WHERE session_id=?1 AND substr(id,1,length(?2))<>?2",
    );
    if tables.client_ids {
        sql.push_str(
            " AND id NOT IN (SELECT client_id FROM rust_chat_client_ids WHERE session_id=?1)",
        );
    }
    if tables.fork_messages {
        sql.push_str(
            " AND id NOT IN (SELECT message_id FROM rust_chat_fork_messages WHERE session_id=?1)",
        );
    }
    if tables.briefings {
        sql.push_str(
            " AND id NOT IN (SELECT message_id FROM rust_chat_briefings WHERE session_id=?1)",
        );
    }
    if tables.imports {
        sql.push_str(
            " AND id NOT IN (SELECT i.message_id FROM rust_chat_imports i JOIN sessions s
                ON s.id=i.session_id AND s.user_id=i.owner_id WHERE i.session_id=?1)",
        );
    }
    sql.push(')');
    Ok(db
        .prepare_cached(&sql)?
        .query_row(params![session, prefix], |row| row.get(0))?)
}

pub(super) fn has_foreign_history(db: &Connection, session: &str) -> Result<bool, Error> {
    let tables = runtime_tables(db)?;
    has_foreign_history_with_tables(db, session, tables)
}

pub(crate) fn require_native_history(db: &Connection, session: &str) -> Result<(), Error> {
    if has_foreign_history(db, session)? {
        return Err("Existing non-native model history requires an explicit importer".into());
    }
    Ok(())
}
struct Projected {
    id: String,
    role: &'static str,
    content: String,
    thinking: String,
    calls: Vec<Value>,
    segments: Vec<Value>,
    created_at: String,
    client_id: Option<String>,
    segment_log: Option<i64>,
    inline_receipt: bool,
}
impl Projected {
    fn new(id: String, role: &'static str, created_at: String) -> Self {
        Self {
            id,
            role,
            created_at,
            content: String::new(),
            thinking: String::new(),
            calls: vec![],
            segments: vec![],
            client_id: None,
            segment_log: None,
            inline_receipt: false,
        }
    }
}
// Stream starts carry the resolved tool name and arguments; the model record
// only has the provider-facing name. Results must already be durable.
fn apply_tool_frame(calls: &mut [Value], value: &Value) -> Result<bool, Error> {
    match value["type"].as_str() {
        Some("tool_start") => {
            let id = value["call_id"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or("Invalid tool start")?;
            let tool = value["tool"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or("Invalid tool start")?;
            if !value["args"].is_object() {
                return Err("Invalid tool start".into());
            }
            let call = calls
                .iter_mut()
                .find(|call| call["callId"] == id)
                .ok_or("Tool start has no matching call")?;
            if call["status"] != "pending" {
                return Err("Tool start is not pending".into());
            }
            if call["args"] != value["args"] {
                return Err("Tool start arguments do not match model record".into());
            }
            call["tool"] = json!(tool);
            call["status"] = json!("running");
            call["args"] = value["args"].clone();
            Ok(true)
        }
        Some("tool_result") => {
            let id = value["call_id"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or("Invalid tool result")?;
            let call = calls
                .iter()
                .find(|call| call["callId"] == id)
                .ok_or("Tool result has no matching call")?;
            if !value["ok"].is_boolean()
                || !value["tool"].is_string()
                || !value["message"].is_string()
                || call["status"]
                    != json!(if value["ok"] == true {
                        "success"
                    } else {
                        "error"
                    })
                || call["tool"] != value["tool"]
                || call["ok"] != value["ok"]
                || call["message"] != value["message"]
                || call.get("data") != value.get("data")
            {
                return Err("Tool result does not match durable record".into());
            }
            Ok(false)
        }
        _ => Err("Invalid tool frame".into()),
    }
}
fn append_provider_retry(segments: &mut Vec<Value>, frame: &Value) -> Result<(), Error> {
    let content = frame["message"]
        .as_str()
        .ok_or("Invalid provider retry frame")?;
    let mut segment = json!({
        "type": "provider_retry", "content": content,
        "attempt": frame["attempt"], "maxAttempts": frame["maxAttempts"],
        "delayMs": frame["delayMs"], "retryAt": frame["retryAt"], "reason": frame["reason"],
    });
    if let Some(detail) = frame["detail"].as_str() {
        segment["detail"] = json!(detail);
    }
    if let Some(last) = segments
        .last_mut()
        .filter(|last| last["type"] == "provider_retry")
    {
        *last = segment;
    } else {
        segments.push(segment);
    }
    Ok(())
}

fn steering_segment(frame: &Value) -> Result<Value, Error> {
    let content = frame["message"].as_str().ok_or("Invalid steering frame")?;
    let mut segment = json!({"type":"steering","content":content});
    if let Some(display) = frame["displayContent"].as_str() {
        segment["displayContent"] = json!(display);
    }
    if let Some(id) = frame["queuedMessageId"].as_str() {
        segment["queuedMessageId"] = json!(id);
    }
    if let Some(segments) = frame["displaySegments"].as_array() {
        segment["displaySegments"] = json!(segments);
    }
    let images: Vec<_> = frame["attachments"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| {
            item["mimeType"]
                .as_str()
                .is_some_and(|mime| mime.starts_with("image/"))
        })
        .collect();
    if !images.is_empty() {
        segment["attachments"] = json!(images);
    }
    Ok(segment)
}

fn add_tool_group(segments: &mut Vec<Value>, id: &str) {
    if let Some(ids) = segments
        .last_mut()
        .filter(|last| last["type"] == "toolGroup")
        .and_then(|last| last["callIds"].as_array_mut())
    {
        ids.push(json!(id));
    } else {
        segments.push(json!({"type":"toolGroup","callIds":[id]}));
    }
}

// These frames carry display data without a local model call or execution record.
// The caller keeps provider and synthetic skill calls separate from local calls.
fn apply_display_tool_frame(
    calls: &mut Vec<Value>,
    segments: &mut Vec<Value>,
    frame: &Value,
    now: i64,
) -> bool {
    let Some(id) = frame["callId"].as_str().filter(|id| !id.is_empty()) else {
        return false;
    };
    let existing = calls.iter_mut().find(|call| call["callId"] == id);
    match (frame["type"].as_str(), existing) {
        (Some("tool.start" | "skill.start"), existing) => {
            let args = frame
                .get("args")
                .filter(|args| !args.is_null())
                .cloned()
                .unwrap_or_else(|| json!({}));
            let call = match existing {
                Some(call) => call,
                None => {
                    calls.push(json!({"callId":id,"ok":true,"message":"","status":"pending","startedAt":now}));
                    add_tool_group(segments, id);
                    calls.last_mut().unwrap()
                }
            };
            call["tool"] = frame["tool"].clone();
            call["args"] = args;
            if let Some(parent) = frame["parentCallId"].as_str() {
                call["parentCallId"] = json!(parent);
            }
        }
        (Some("tool.output"), Some(call)) => {
            if let Value::String(message) = &mut call["message"] {
                message.push_str(frame["content"].as_str().unwrap_or_default());
            }
        }
        (Some("tool.result" | "skill.result"), Some(call)) => {
            call["ok"] = frame["ok"].clone();
            call["status"] = json!(if frame["ok"] == true {
                "success"
            } else {
                "error"
            });
            call["completedAt"] = json!(now);
            if let Some(message) = frame["message"]
                .as_str()
                .filter(|message| !message.is_empty())
            {
                call["message"] = json!(message);
            }
            if let Some(data) = frame.get("data") {
                call["data"] = data.clone();
            }
        }
        _ => return false,
    }
    true
}

fn append_display_text(
    content: &mut String,
    thinking: &mut String,
    segments: &mut Vec<Value>,
    kind: &str,
    frame: &Value,
) -> Result<(), Error> {
    let text = frame["content"].as_str().ok_or("Invalid display frame")?;
    // Each frame is validated on read. A turn may span many frames and
    // assistant records, including the reasoning between provider tools.
    let (target, segment_type) = if kind == "token" {
        (content, "text")
    } else {
        (thinking, "thinking")
    };
    target.push_str(text);
    segments.push(json!({"type":segment_type,"content":text}));
    Ok(())
}

// Reconstruct provisional provider fragments without treating them as authority
// for a durable tool call. Slot mapping keeps parallel calls distinct.
fn apply_call_delta(
    calls: &mut Vec<Value>,
    segments: &mut Vec<Value>,
    slots: &mut std::collections::HashMap<u64, String>,
    value: &Value,
    started_at: i64,
) -> Result<(), Error> {
    let id = value["call_id"]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 512)
        .ok_or("Invalid tool delta")?;
    let index = value["index"]
        .as_u64()
        .filter(|i| *i <= 9_007_199_254_740_991)
        .ok_or("Invalid tool delta")?;
    let fragment = |key: &str| -> Result<&str, Error> {
        match value.get(key) {
            None => Ok(""),
            Some(v) => v.as_str().ok_or_else(|| "Invalid tool delta".into()),
        }
    };
    let name = fragment("name_delta")?;
    let args = fragment("args_delta")?;
    let provisional = match value.get("provisional") {
        Some(v) => v.as_bool().ok_or("Invalid tool delta provisional flag")?,
        None => id.starts_with("pending-"),
    };
    if slots
        .iter()
        .any(|(slot, existing)| *slot != index && existing == id)
    {
        return Err("Tool delta ID belongs to another slot".into());
    }
    if let Some(old) = slots.get(&index) {
        let was_provisional = calls
            .iter()
            .find(|call| call["callId"].as_str() == Some(old.as_str()))
            .and_then(|call| call["provisional"].as_bool())
            .unwrap_or_else(|| old.starts_with("pending-"));
        if old != id && !(was_provisional && !provisional) {
            return Err("Tool delta changed slot ID".into());
        }
        if old == id && !was_provisional && provisional {
            return Err("Tool delta reverted to provisional ID".into());
        }
    } else if calls.iter().any(|call| call["callId"] == id) {
        return Err("Duplicate tool delta ID".into());
    }
    if !provisional && let Some(old) = slots.get(&index).filter(|old| old.as_str() != id).cloned() {
        if calls.iter().any(|call| call["callId"] == id) {
            return Err("Duplicate tool delta ID".into());
        }
        let call = calls
            .iter_mut()
            .find(|call| call["callId"] == old)
            .ok_or("Missing provisional tool call")?;
        call["callId"] = json!(id);
        for segment in segments.iter_mut().filter(|s| s["type"] == "toolGroup") {
            if let Some(ids) = segment["callIds"].as_array_mut() {
                for item in ids {
                    if *item == old {
                        *item = json!(id);
                    }
                }
            }
        }
    }
    let pos = calls.iter().position(|call| call["callId"] == id);
    let call = if let Some(pos) = pos {
        &mut calls[pos]
    } else {
        if calls.len() >= 128 {
            return Err("Too many provisional tool calls".into());
        }
        if let Some(group) = segments
            .last_mut()
            .filter(|segment| segment["type"] == "toolGroup")
        {
            group["callIds"]
                .as_array_mut()
                .ok_or("Invalid tool group")?
                .push(json!(id));
        } else {
            segments.push(json!({"type":"toolGroup","callIds":[id]}));
        }
        calls.push(json!({"callId":id,"tool":"","args":{},"status":"pending","streamingArgs":"","streamIndex":index,"startedAt":started_at}));
        calls.last_mut().unwrap()
    };
    if call["status"] != "pending" {
        return Err("Tool delta is not pending".into());
    }
    let mut current_name = call["tool"]
        .as_str()
        .ok_or("Invalid tool delta")?
        .to_owned();
    let mut current_args = call["streamingArgs"]
        .as_str()
        .ok_or("Invalid tool delta")?
        .to_owned();
    if current_name.len() + name.len() > 512 || current_args.len() + args.len() > 128 * 1024 {
        return Err("Tool delta exceeds limits".into());
    }
    current_name.push_str(name);
    current_args.push_str(args);
    call["tool"] = json!(current_name);
    call["streamingArgs"] = json!(current_args);
    call["provisional"] = json!(provisional);
    slots.insert(index, id.to_owned());
    Ok(())
}
fn next_stamp(now: i64, last: &mut Option<i64>) -> Result<String, Error> {
    let value = if let Some(previous) = *last {
        now.max(
            previous
                .checked_add(1)
                .ok_or("Message timestamp overflow")?,
        )
    } else {
        now
    };
    let stamp = chrono::DateTime::from_timestamp_millis(value)
        .ok_or("Invalid message timestamp")?
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    *last = Some(value);
    Ok(stamp)
}

pub(crate) enum ReceiptWrite {
    Ignored,
    Recorded {
        inline: Option<(String, String)>,
        has_saved_loop: bool,
    },
}

/// Commit the receipt and its bounded output together. The output lives outside
/// the journal so receipt projection, replay, and model history cannot include it.
pub(crate) async fn record_terminal_receipt(
    auth: &AuthState,
    events: Arc<EventBus>,
    owner: String,
    session: String,
    snapshot: &ExecutionSnapshot,
    content: String,
) -> Result<ReceiptWrite, String> {
    let ExecutionSnapshot {
        terminal_id: terminal,
        execution_id: execution,
        status,
        output,
        exit_code,
        duration_ms,
    } = snapshot.clone();
    if terminal.is_empty() || execution.is_empty() || content.is_empty() {
        return Err("Invalid terminal receipt".into());
    }
    let mut payload =
        json!({"terminalId":terminal,"executionId":execution,"content":content,"inline":false});
    if payload.to_string().len() > MAX_TERMINAL_RECEIPT_BYTES {
        return Err("Terminal receipt exceeds projection limits".into());
    }
    let output: Vec<u8> = output.0.into_iter().flat_map(u16::to_le_bytes).collect();
    auth.with_database(move |db| {
        let tx = db.unchecked_transaction()?;
        let now = chrono::Utc::now().timestamp_millis();
        let metadata: Option<Option<String>> = tx.query_row(
            "SELECT metadata FROM sessions WHERE id=?1 AND user_id=?2 AND status='active'
             AND NOT EXISTS(SELECT 1 FROM session_events WHERE session_id=?1 AND type=?3
                AND json_extract(payload,'$.terminalId')=?4
                AND json_extract(payload,'$.executionId')=?5)",
            params![session, owner, TERMINAL_RECEIPT_EVENT, terminal, execution],
            |row| row.get(0),
        ).optional()?;
        let Some(metadata) = metadata else { return Ok(ReceiptWrite::Ignored); };
        let has_saved_loop = crate::services::chat_loops::read_chat_loop(metadata.as_deref()).is_some();
        // The receipt and optional notice share the same sequence as the stream.
        // Never advance a stale position over intervening, uncounted frames.
        let mut stats = match read_fresh_stream_stats(&tx, &session)? {
            Some((stats, _)) => stats,
            None => recompute_stream_stats(&tx, &session)?,
        };
        let log_id = stats.max_log_id + 1;
        let lifecycle: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='rust_chat_turns')",
            [], |row| row.get(0),
        )?;
        let turn_id: Option<String> = if lifecycle {
            tx.query_row(
                "SELECT turn_id FROM rust_chat_turns WHERE session_id=? AND owner_id=? AND state='started'",
                params![session, owner], |row| row.get(0),
            ).optional()?
        } else { None };
        let frame = turn_id.map(|turn_id| {
            let data = json!({"type":"terminal_notice","content":content}).to_string();
            (turn_id, data)
        });
        if frame.is_some() {
            payload["inline"] = Value::Bool(true);
        }
        tx.execute(
            "INSERT INTO session_events(session_id,log_id,type,payload,created_at) VALUES(?,?,?,?,?)",
            params![session, log_id, TERMINAL_RECEIPT_EVENT, payload.to_string(), now],
        )?;
        tx.execute_batch(TERMINAL_OUTPUT_SCHEMA)?;
        tx.execute(
            "INSERT INTO rust_chat_terminal_outputs
                (session_id,owner_id,log_id,terminal_id,execution_id,status,output,exit_code,duration_ms)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            params![session, owner, log_id, terminal, execution, status, output, exit_code, duration_ms],
        )?;
        tx.execute(
            "DELETE FROM rust_chat_terminal_outputs WHERE session_id=?1 AND log_id IN (
                SELECT log_id FROM rust_chat_terminal_outputs WHERE session_id=?1
                ORDER BY log_id DESC LIMIT -1 OFFSET ?2
            )",
            params![session, MAX_TERMINAL_OUTPUTS],
        )?;
        stats.max_log_id = log_id;
        let frame_id = log_id + 1;
        if let Some((_, data)) = frame.as_ref() {
            tx.execute(
                "INSERT INTO session_events(session_id,log_id,type,payload,created_at) VALUES(?,?,?,?,?)",
                params![session, frame_id, STREAM_EVENT_TYPE, data, now],
            )?;
            let size = data.len() as i64;
            stats.max_log_id = frame_id;
            stats.stream_count += 1;
            stats.stream_bytes += size;
            stats.max_frame_bytes = stats.max_frame_bytes.max(size);
            stats.last_special_stream_log_id = frame_id;
        }
        save_stream_stats(&tx, &session, stats)?;
        project_log(&tx, &session)?;
        tx.commit()?;
        if let Some((_, data)) = &frame {
            let _ = events.publish_serialized(&session, frame_id, data.clone());
        }
        Ok(ReceiptWrite::Recorded { inline: frame, has_saved_loop })
    })
    .await
    .map_err(|error| error.to_string())
}

pub(crate) fn read_terminal_output(
    db: &Connection,
    owner: &str,
    session: &str,
    terminal: &str,
    execution: &str,
) -> rusqlite::Result<Option<ExecutionSnapshot>> {
    // Existing databases get this table when their first new receipt is recorded.
    if !db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='rust_chat_terminal_outputs' AND type='table')",
        [],
        |row| row.get::<_, bool>(0),
    )? {
        return Ok(None);
    }
    db.query_row(
        "SELECT o.status, o.output, o.exit_code, o.duration_ms
         FROM rust_chat_terminal_outputs o JOIN sessions s ON s.id=o.session_id
         WHERE o.owner_id=?1 AND s.user_id=?1 AND s.id=?2 AND s.status='active'
            AND o.terminal_id=?3 AND o.execution_id=?4",
        params![owner, session, terminal, execution],
        |row| {
            let output: Vec<u8> = row.get(1)?;
            Ok(ExecutionSnapshot {
                terminal_id: terminal.to_owned(),
                execution_id: execution.to_owned(),
                status: row.get(0)?,
                output: Utf16Text(
                    output
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                        .collect(),
                ),
                exit_code: row.get(2)?,
                duration_ms: row.get(3)?,
            })
        },
    )
    .optional()
}

/// Read settlement metadata without loading or exposing terminal output.
pub(super) fn read_terminal_settlement(
    db: &Connection,
    owner: &str,
    session: &str,
    terminal: &str,
    execution: &str,
    after: i64,
) -> rusqlite::Result<Option<(String, Option<f64>)>> {
    if !db.table_exists(None, "rust_chat_terminal_outputs")? {
        return Ok(None);
    }
    db.prepare_cached(
        "SELECT o.status, o.exit_code
         FROM rust_chat_terminal_outputs o JOIN sessions s ON s.id=o.session_id
         WHERE o.owner_id=?1 AND s.user_id=?1 AND s.id=?2 AND s.status='active'
            AND o.terminal_id=?3 AND o.execution_id=?4 AND o.log_id>?5",
    )?
    .query_row(params![owner, session, terminal, execution, after], |row| {
        Ok((row.get(0)?, row.get(1)?))
    })
    .optional()
}

pub(crate) struct TerminalReceiptReference {
    pub terminal_id: String,
    pub execution_id: String,
    pub content: String,
}

/// A saved loop wait may outlive both the watcher and the recent notice window.
/// Resolve its exact identity from settlement metadata, never from notice text.
pub(crate) fn saved_wait_result(
    db: &Connection,
    owner: &str,
    session: &str,
    terminal: &str,
    execution: &str,
) -> rusqlite::Result<Option<TerminalReceiptReference>> {
    let Some((status, code)) =
        read_terminal_settlement(db, owner, session, terminal, execution, 0)?
    else {
        return Ok(None);
    };
    let outcome = match (status.as_str(), code) {
        ("completed" | "failed", Some(code)) if code.is_finite() => {
            format!("{status} (exit {code})")
        }
        ("timed_out", _) => "timed out".to_owned(),
        _ => return Ok(None),
    };
    Ok(Some(TerminalReceiptReference {
        terminal_id: terminal.to_owned(),
        execution_id: execution.to_owned(),
        content: format!(
            "Background terminal result · {outcome} · terminal {}, execution {}.",
            json!(terminal),
            json!(execution)
        ),
    }))
}

/// Caller has checked ownership on the same connection.
pub(crate) fn recent_terminal_receipts(
    db: &Connection,
    session: &str,
) -> Result<Vec<TerminalReceiptReference>, rusqlite::Error> {
    let events = super::chat_edit_history::source(db, session)?;
    let mut statement = db.prepare(&format!(
        "SELECT json_extract(payload,'$.terminalId'), json_extract(payload,'$.executionId'),
                json_extract(payload,'$.content')
         FROM {events} WHERE session_id=?1 AND type=?2 ORDER BY log_id DESC LIMIT 8",
    ))?;
    statement
        .query_map(params![session, TERMINAL_RECEIPT_EVENT], |row| {
            Ok(TerminalReceiptReference {
                terminal_id: row.get(0)?,
                execution_id: row.get(1)?,
                content: row.get(2)?,
            })
        })?
        .collect()
}

struct ProjectedTurnStart {
    log_id: i64,
    last_model_log_id: Option<i64>,
    assistant_index: usize,
    created_at: i64,
    segment_boundaries: Vec<(i64, usize)>,
}

// Only one turn's display payloads need to be resident during a full rebuild.
#[derive(Default)]
struct ProjectionBatch {
    turn: Option<ProjectedTurnStart>,
    rows: Vec<Projected>,
    native_receipts: HashSet<i64>,
    persona: Option<String>,
}

fn discarded_provider_attempts(db: &Connection, session: &str) -> Result<HashSet<String>, Error> {
    let events = super::chat_edit_history::source(db, session)?;
    let mut query = db.prepare_cached(&format!(
        "SELECT json_extract(payload,'$.providerAttemptId') FROM {events}
         WHERE session_id=?1 AND type='rust.chat.stream'
           AND json_extract(payload,'$.type')='content_rollback'",
    ))?;
    let mut rows = query.query([session])?;
    let mut discarded = HashSet::new();
    while let Some(row) = rows.next()? {
        if let Some(id) = row.get::<_, Option<String>>(0)? {
            discarded.insert(id);
        }
    }
    Ok(discarded)
}

// Project provider tools and the trailing display-only frames of completed turns.
// The latest turn's uncommitted tail is handled separately by stream_tail.
fn project_turn_stream(
    db: &Connection,
    events: &str,
    session: &str,
    batch: &mut ProjectionBatch,
    next_user: Option<i64>,
    discarded_attempts: &HashSet<String>,
) -> Result<(), Error> {
    let Some(start) = &batch.turn else {
        return Ok(());
    };
    let projected = &mut batch.rows;
    let native_receipts = &batch.native_receipts;
    let turn = start.log_id;
    let assistant_id = projected_assistant_id(session, turn);
    let assistant_index = projected.iter().position(|row| row.id == assistant_id);
    let last_model = start
        .last_model_log_id
        .ok_or("Missing model record for turn")?;
    let stream_end = next_user.unwrap_or(last_model);
    let mut stmt = db.prepare_cached(&format!(
        "SELECT payload,length(CAST(payload AS BLOB)),created_at,log_id FROM {events} WHERE session_id=?1 AND type='rust.chat.stream' AND log_id>?2 AND log_id<?3 ORDER BY log_id",
    ))?;
    let mut rows = stmt.query(params![session, turn, stream_end])?;
    let (mut content, mut thinking, mut segments) = (String::new(), String::new(), Vec::new());
    let mut calls = assistant_index
        .map(|index| projected[index].calls.clone())
        .unwrap_or_default();
    let uses_durable_segments = !calls.is_empty()
        || assistant_index.is_some_and(|index| {
            projected[index]
                .segments
                .iter()
                .any(|segment| segment["type"] == "steering")
        });
    let mut retry_placements: BTreeMap<usize, Vec<Value>> = BTreeMap::new();
    let mut calls_changed = false;
    let mut slots = std::collections::HashMap::new();
    let (mut provider_content, mut provider_thinking, mut provider_segments) =
        (String::new(), String::new(), Vec::new());
    let mut provider_calls = Vec::new();
    let mut earlier_notices = Vec::new();
    let (mut skill_calls, mut skill_segments) = (Vec::new(), Vec::new());
    while let Some(row) = rows.next()? {
        let size: i64 = row.get(1)?;
        if !(0..=MAX_STREAM_EVENT_BYTES as i64).contains(&size) {
            return Err("Stream frame exceeds limits".into());
        }
        let frame: Value = serde_json::from_str(&row.get::<_, String>(0)?)?;
        if is_discarded_provider_delta(&frame, discarded_attempts) {
            continue;
        }
        // Skills are announced before the first provider response, regardless of
        // how many later model records the turn writes.
        if matches!(frame["type"].as_str(), Some("skill.start" | "skill.result"))
            && frame["sessionId"] == session
        {
            apply_display_tool_frame(&mut skill_calls, &mut skill_segments, &frame, row.get(2)?);
            continue;
        }
        let log_id = row.get::<_, i64>(3)?;
        if frame["type"] == "steering" && native_receipts.contains(&log_id) {
            continue;
        }
        if log_id < last_model {
            if frame["type"] == "terminal_notice" {
                let notice = terminal_notice(&frame)?;
                earlier_notices.push(notice.clone());
                provider_segments.push(notice);
            }
            if frame["sessionId"] == session {
                match frame["type"].as_str() {
                    Some(kind @ ("token" | "thinking")) => {
                        append_display_text(
                            &mut provider_content,
                            &mut provider_thinking,
                            &mut provider_segments,
                            kind,
                            &frame,
                        )?;
                    }
                    Some("provider_retry") if uses_durable_segments => {
                        // Insert after the last committed response or steering event.
                        // This keeps retry notices between local tool groups and replies.
                        let boundary = start
                            .segment_boundaries
                            .partition_point(|(id, _)| *id < log_id);
                        let position = start.segment_boundaries[..boundary]
                            .last()
                            .map_or(0, |(_, len)| *len);
                        append_provider_retry(
                            retry_placements.entry(position).or_default(),
                            &frame,
                        )?;
                    }
                    Some("provider_retry") => {
                        append_provider_retry(&mut earlier_notices, &frame)?;
                        append_provider_retry(&mut provider_segments, &frame)?;
                    }
                    Some("steering") => {
                        let segment = steering_segment(&frame)?;
                        earlier_notices.push(segment.clone());
                        provider_segments.push(segment);
                    }
                    Some("tool.start" | "tool.output" | "tool.result") => {
                        apply_display_tool_frame(
                            &mut provider_calls,
                            &mut provider_segments,
                            &frame,
                            row.get(2)?,
                        );
                    }
                    _ => {}
                }
            }
            continue;
        }
        match frame["type"].as_str() {
            Some("terminal_notice") => segments.push(terminal_notice(&frame)?),
            Some("provider_retry") if frame["sessionId"] == session => {
                append_provider_retry(&mut segments, &frame)?;
            }
            Some("steering") if frame["hidden"] != true && frame["sessionId"] == session => {
                segments.push(steering_segment(&frame)?);
            }

            Some(kind @ ("token" | "thinking")) => {
                append_display_text(&mut content, &mut thinking, &mut segments, kind, &frame)?;
            }
            Some("error") => {
                let message = frame["message"].as_str().ok_or("Invalid error frame")?;
                let segment = json!({"type":"error","content":message});
                if !segments.contains(&segment) {
                    segments.push(segment);
                }
            }
            Some("tool_call_delta") => {
                apply_call_delta(&mut calls, &mut segments, &mut slots, &frame, row.get(2)?)?;
                calls_changed = true;
            }
            Some("tool_start" | "tool_result") => {
                calls_changed |= apply_tool_frame(&mut calls, &frame)?;
            }
            Some("tool.start" | "tool.output" | "tool.result") if frame["sessionId"] == session => {
                calls_changed |= apply_display_tool_frame(
                    &mut provider_calls,
                    &mut segments,
                    &frame,
                    row.get(2)?,
                );
            }
            Some("tool.approval-required") => {}
            _ if is_non_message_frame(&frame, session) => {}
            _ => return Err("Unprojected stream frame".into()),
        }
    }
    if !provider_calls.is_empty()
        || (assistant_index.is_some()
            && !uses_durable_segments
            && provider_segments.iter().any(|segment| {
                matches!(
                    segment["type"].as_str(),
                    Some("steering" | "provider_retry")
                )
            }))
    {
        if !provider_calls.is_empty() && !calls.is_empty() {
            return Err("Provider and local tool calls share a turn".into());
        }
        if !provider_segments.is_empty() {
            let index = assistant_index.ok_or("Provider tool calls have no assistant")?;
            let assistant = &mut projected[index];
            // The durable model message remains the source of the text. Reuse its
            // streamed segmentation when those frames describe the same response.
            if provider_content != assistant.content || provider_thinking != assistant.thinking {
                provider_segments.retain(|segment| {
                    matches!(
                        segment["type"].as_str(),
                        Some("toolGroup" | "terminal_notice" | "steering" | "provider_retry")
                    )
                });
                provider_segments.append(&mut assistant.segments);
            }
            assistant.segments = provider_segments;
        }
        if !provider_calls.is_empty() {
            calls = provider_calls;
            calls_changed = true;
        }
    } else if !earlier_notices.is_empty() {
        earlier_notices.append(&mut segments);
        segments = earlier_notices;
    }
    if !retry_placements.is_empty() {
        let index = assistant_index.ok_or("Provider retry has no assistant")?;
        let row = &mut projected[index];
        let durable = std::mem::take(&mut row.segments);
        let end = durable.len();
        for (position, segment) in durable.into_iter().enumerate() {
            if let Some(notices) = retry_placements.remove(&position) {
                row.segments.extend(notices);
            }
            row.segments.push(segment);
        }
        if let Some(notices) = retry_placements.remove(&end) {
            row.segments.extend(notices);
        }
    }
    if !skill_calls.is_empty() {
        skill_calls.append(&mut calls);
        calls = skill_calls;
        if let Some(index) = assistant_index {
            skill_segments.append(&mut projected[index].segments);
            projected[index].segments = skill_segments;
        } else {
            skill_segments.append(&mut segments);
            segments = skill_segments;
        }
        calls_changed = true;
    }
    if !segments.is_empty() || calls_changed {
        // Hidden turns can have a display-only assistant without a user bubble.
        let index = if let Some(index) = assistant_index {
            index
        } else {
            let created_at = next_stamp(start.created_at, &mut None)?;
            projected.insert(
                start.assistant_index,
                Projected::new(assistant_id, "assistant", created_at),
            );
            start.assistant_index
        };
        let row = &mut projected[index];
        row.content.push_str(&content);
        row.thinking.push_str(&thinking);
        row.calls = calls;
        for segment in segments {
            if segment["type"] != "error" || !row.segments.contains(&segment) {
                row.segments.push(segment);
            }
        }
    }
    Ok(())
}

/// Caller holds a transaction and has checked owner/active status. No independent commit.
pub(crate) fn project_log(db: &Connection, session: &str) -> Result<(), Error> {
    let tables = runtime_tables(db)?;
    if has_foreign_history_with_tables(db, session, tables)? {
        return Err("Existing non-native model history requires an explicit importer".into());
    }
    let client_ids = tables.client_ids;
    let user_segments = tables.user_segments;
    let mut batch = ProjectionBatch::default();
    let mut has_persona = false;
    let mut assistant: Option<usize> = None;
    let mut user_log: Option<i64> = None;
    let mut last_visible_stamp: Option<i64> = None;
    let mut max_event_log_id: i64 = 0;
    let mut projected_event_count: i64 = 0;
    let mut has_terminal_receipt = false;
    let through = if tables.handoff {
        super::chat_history_import::boundary(db, session)?
    } else {
        0
    };
    // Keep display order even when turn events share the same millisecond.
    let mut last_stamp = if tables.fork_messages {
        let last: Option<String> = db
            .prepare_cached(
                "SELECT MAX(m.created_at) FROM rust_chat_fork_messages f
                 JOIN messages m ON m.id=f.message_id AND m.session_id=f.session_id
                 WHERE f.session_id=?",
            )?
            .query_row([session], |row| row.get(0))?;
        last.map(|stamp| {
            chrono::DateTime::parse_from_rfc3339(&stamp).map(|date| date.timestamp_millis())
        })
        .transpose()?
    } else {
        None
    };
    if tables.imports
        && let Some(imported) = super::chat_history_import::last_stamp(db, session)?
    {
        last_stamp = Some(last_stamp.map_or(imported, |last| last.max(imported)));
    }
    let mut existing_sql =
        String::from("SELECT id FROM messages WHERE session_id=?1 AND (substr(id,1,length(?2))=?2");
    if client_ids {
        existing_sql
            .push_str(" OR id IN (SELECT client_id FROM rust_chat_client_ids WHERE session_id=?1)");
    }
    existing_sql.push(')');
    if through > 0 {
        existing_sql.push_str(
            " AND id NOT IN (SELECT message_id FROM rust_chat_imports WHERE session_id=?1)",
        );
    }
    let mut stale = db
        .prepare_cached(&existing_sql)?
        .query_map(params![session, prefix(session)], |row| {
            row.get::<_, String>(0)
        })?
        .collect::<Result<HashSet<_>, _>>()?;

    // Keep unchanged rows in place so checkpoint foreign keys survive appends.
    // The reference migration invalidates the checkpoint when covered rows change.
    let mut insert = db.prepare_cached(
        "INSERT INTO messages(id,session_id,role,content,tool_calls,created_at,segments,thinking)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
    )?;
    let mut update_message = db.prepare_cached(
        "UPDATE messages SET role=?3,content=?4,tool_calls=?5,created_at=?6
         WHERE id=?1 AND session_id=?2
           AND (role,content,tool_calls,created_at) IS NOT (?3,?4,?5,?6)",
    )?;
    let mut update_metadata = db.prepare_cached(
        "UPDATE messages SET segments=?3,thinking=?4 WHERE id=?1 AND session_id=?2
           AND (segments,thinking) IS NOT (?3,?4)",
    )?;
    let discarded =
        if read_fresh_stream_stats(db, session)?.is_some_and(|(stats, _)| !stats.has_rollback) {
            HashSet::new()
        } else {
            discarded_provider_attempts(db, session)?
        };
    let events = super::chat_edit_history::source(db, session)?;
    let mut flush = |batch: &mut ProjectionBatch, next_user| -> Result<(), Error> {
        project_turn_stream(db, events, session, batch, next_user, &discarded)?;
        for mut row in batch.rows.drain(..) {
            let millis = chrono::DateTime::parse_from_rfc3339(&row.created_at)?.timestamp_millis();
            row.created_at = next_stamp(millis, &mut last_stamp)?;
            let id = row.client_id.clone().unwrap_or_else(|| row.id.clone());
            let segments = if let Some(log) = row.segment_log {
                db.query_row(
                    "SELECT segments FROM rust_chat_user_segments WHERE session_id=? AND log_id=?",
                    params![session, log],
                    |r| r.get::<_, String>(0),
                )
                .optional()?
            } else if row.inline_receipt {
                Some(INLINE_RECEIPT.to_owned())
            } else if row.segments.is_empty() {
                None
            } else {
                Some(serde_json::to_string(&row.segments)?)
            };
            let tool_calls = (!row.calls.is_empty())
                .then(|| serde_json::to_string(&row.calls))
                .transpose()?;
            let thinking = (!row.thinking.is_empty()).then_some(row.thinking.as_str());
            let persist_calls = tool_calls.clone();
            if stale.remove(&id) {
                update_message.execute(params![
                    id,
                    session,
                    row.role,
                    row.content,
                    tool_calls,
                    row.created_at
                ])?;
                update_metadata.execute(params![id, session, segments, thinking])?;
            } else {
                insert.execute(params![
                    id,
                    session,
                    row.role,
                    row.content,
                    tool_calls,
                    row.created_at,
                    segments,
                    thinking
                ])?;
            }
            // Spawn results carry full nested transcripts; retain them keyed by
            // sub-agent id so they survive message stubbing and restarts.
            if let Some(calls) = &persist_calls {
                let _ = crate::services::sub_agent_history::persist_sub_agent_histories(
                    db,
                    session,
                    &id,
                    Some(calls.as_str()),
                );
            }
            if row.role == "assistant"
                && let Some(persona) = &batch.persona
            {
                db.execute(
                    "UPDATE messages SET persona=?1 WHERE session_id=?2 AND id=?3 AND role='assistant'",
                    params![persona, session, id],
                )?;
            }
        }
        batch.turn = None;
        batch.persona = None;
        batch.native_receipts.clear();
        Ok(())
    };

    // Merge two ordered index scans. Sorting all payloads would defeat the
    // per-turn memory savings when a long transcript needs repair.
    let mut statement = db.prepare_cached(&format!(
        "SELECT log_id,payload,created_at,length(CAST(payload AS BLOB)),type
         FROM {events} WHERE session_id=?1 AND type=?2 AND log_id>?4
         UNION ALL
         SELECT log_id,payload,created_at,length(CAST(payload AS BLOB)),type
         FROM {events} WHERE session_id=?1 AND type=?3 AND log_id>?4
         ORDER BY log_id",
    ))?;
    let mut records = statement.query(params![
        session,
        EVENT_TYPE,
        TERMINAL_RECEIPT_EVENT,
        through
    ])?;
    while let Some(record) = records.next()? {
        let size: i64 = record.get(3)?;
        let kind: String = record.get(4)?;
        let log_for_state: i64 = record.get(0)?;
        max_event_log_id = max_event_log_id.max(log_for_state);
        projected_event_count += 1;
        if kind == TERMINAL_RECEIPT_EVENT {
            has_terminal_receipt = true;
            if !(1..=MAX_TERMINAL_RECEIPT_BYTES as i64).contains(&size) {
                return Err("Terminal receipt exceeds projection limits".into());
            }
            let log: i64 = record.get(0)?;
            let payload: String = record.get(1)?;
            let now: i64 = record.get(2)?;
            let receipt: Value = serde_json::from_str(&payload)?;
            let content = receipt["content"]
                .as_str()
                .ok_or("Invalid terminal receipt")?;
            let mut row = Projected::new(
                format!("{}{log}:terminal-receipt", prefix(session)),
                "system",
                next_stamp(now, &mut last_visible_stamp)?,
            );
            row.content = content.to_owned();
            row.inline_receipt = receipt["inline"] == true;
            batch.rows.push(row);
            continue;
        }
        if !(0..=1024 * 1024).contains(&size) {
            return Err("Turn projection event exceeds limits".into());
        }
        let log: i64 = record.get(0)?;
        let payload = record.get_ref(1)?.as_str()?;
        let now: i64 = record.get(2)?;
        let value: Value = serde_json::from_str(payload)?;
        if value["version"] != 1 {
            return Err("Unsupported turn projection version".into());
        }
        let event: TurnEvent = serde_json::from_value(value["event"].clone())?;
        if matches!(
            event,
            TurnEvent::User { .. } | TurnEvent::SyntheticUser { .. }
        ) {
            flush(&mut batch, Some(log))?;
            if value["persona"].is_object() {
                batch.persona = Some(value["persona"].to_string());
                has_persona = true;
            }
        }
        match event {
            TurnEvent::HistoryCheckpoint { .. } | TurnEvent::UploadedUser { .. } => {
                return Err("Unexpected model-only event in storage".into());
            }
            // chat.ts:4558-4562: an internal continuation enters provider history as a user message
            // but never becomes a user bubble. Only the short notice is persisted, as a gray
            // `system` row that the history reader flags with `systemNotice: true`.
            TurnEvent::SyntheticUser { notice, .. } => {
                user_log = Some(log);
                assistant = None;
                if let Some(notice) = notice {
                    let mut row = Projected::new(
                        format!("{}{log}:notice", prefix(session)),
                        "system",
                        next_stamp(now, &mut last_visible_stamp)?,
                    );
                    row.content = notice;
                    batch.rows.push(row);
                }
                batch.turn = Some(ProjectedTurnStart {
                    log_id: log,
                    last_model_log_id: None,
                    assistant_index: batch.rows.len(),
                    created_at: now,
                    segment_boundaries: Vec::new(),
                });
            }
            TurnEvent::User { content } => {
                user_log = Some(log);
                assistant = None;
                let mut row = Projected::new(
                    projected_user_id(session, log),
                    "user",
                    next_stamp(now, &mut last_visible_stamp)?,
                );
                row.content = content;
                // Keep one upload at a time in memory while rebuilding the transcript.
                // The original, validated JSON is independent of assistant segments.
                row.segment_log = user_segments.then_some(log);
                if client_ids {
                    row.client_id = db
                        .query_row(
                            "SELECT client_id FROM rust_chat_client_ids WHERE session_id=? AND log_id=?",
                            params![session, log],
                            |r| r.get(0),
                        )
                        .optional()?;
                }
                batch.rows.push(row);
                batch.turn = Some(ProjectedTurnStart {
                    log_id: log,
                    last_model_log_id: None,
                    assistant_index: batch.rows.len(),
                    created_at: now,
                    segment_boundaries: Vec::new(),
                });
            }
            TurnEvent::Steering { receipt, .. } => {
                if receipt.is_null() {
                    continue;
                }
                let turn = user_log.ok_or("Steering has no user turn")?;
                let index = if let Some(index) = assistant {
                    index
                } else {
                    batch.rows.push(Projected::new(
                        format!("{}{turn}:assistant", prefix(session)),
                        "assistant",
                        next_stamp(now, &mut last_visible_stamp)?,
                    ));
                    let index = batch.rows.len() - 1;
                    assistant = Some(index);
                    index
                };
                batch.rows[index].segments.push(steering_segment(&receipt)?);
                batch
                    .turn
                    .as_mut()
                    .ok_or("Missing projected turn")?
                    .segment_boundaries
                    .push((log, batch.rows[index].segments.len()));
                batch.native_receipts.insert(log - 1);
            }
            TurnEvent::Assistant {
                content,
                thinking,
                tool_calls,
            } => {
                let turn = user_log.ok_or("Assistant has no user turn")?;
                let index = if let Some(index) = assistant {
                    index
                } else {
                    batch.rows.push(Projected::new(
                        format!("{}{turn}:assistant", prefix(session)),
                        "assistant",
                        next_stamp(now, &mut last_visible_stamp)?,
                    ));
                    let index = batch.rows.len() - 1;
                    assistant = Some(index);
                    index
                };
                let row = &mut batch.rows[index];
                row.content.push_str(&content);
                row.thinking.push_str(&thinking);
                if !thinking.is_empty() {
                    row.segments
                        .push(json!({"type":"thinking","content":thinking}));
                }
                if !content.is_empty() {
                    row.segments.push(json!({"type":"text","content":content}));
                }
                let mut ids = vec![];
                for call in tool_calls {
                    if row.calls.iter().any(|prior| prior["callId"] == call.id) {
                        return Err("Duplicate projected tool identifier".into());
                    }
                    let args = serde_json::from_str::<Value>(&call.function.arguments)
                        .ok()
                        .filter(Value::is_object)
                        .unwrap_or_else(|| json!({}));
                    ids.push(call.id.clone());
                    row.calls.push(json!({"callId":call.id,"tool":call.function.name,"args":args,"ok":false,"message":"Awaiting tool completion","status":"pending","startedAt":now}));
                }
                if !ids.is_empty() {
                    row.segments.push(json!({"type":"toolGroup","callIds":ids}));
                }
                batch
                    .turn
                    .as_mut()
                    .ok_or("Missing projected turn")?
                    .segment_boundaries
                    .push((log, row.segments.len()));
            }
            TurnEvent::Tool {
                tool_call_id,
                name,
                result,
            } => {
                let row = &mut batch.rows[assistant.ok_or("Tool result has no assistant")?];
                let call = row
                    .calls
                    .iter_mut()
                    .find(|call| call["callId"] == tool_call_id)
                    .ok_or("Tool result has no matching call")?;
                if call["status"] != "pending" {
                    return Err("Duplicate projected tool result".into());
                }
                call["tool"] = json!(name);
                call["ok"] = json!(result.ok);
                call["message"] = json!(result.message);
                call["status"] = json!(if result.ok { "success" } else { "error" });
                call["completedAt"] = json!(now);
                if let Some(data) = result.data {
                    call["data"] = data;
                }
            }
        }
        // Stream replay only needs the latest model record in each turn. The
        // previous SQL lookup excluded i64::MAX for the final turn.
        if log < i64::MAX
            && let Some(turn) = batch.turn.as_mut()
        {
            turn.last_model_log_id = Some(log);
        }
    }
    drop(records);
    drop(statement);
    let last_turn_log_id = batch.turn.as_ref().map_or(0, |t| t.log_id);
    let last_model_log_id = batch
        .turn
        .as_ref()
        .and_then(|t| t.last_model_log_id)
        .unwrap_or(0);
    flush(&mut batch, None)?;
    let mut delete = db.prepare_cached("DELETE FROM messages WHERE id=?1 AND session_id=?2")?;
    for id in stale {
        delete.execute(params![id, session])?;
    }
    let projected_message_count: i64 = db
        .prepare_cached("SELECT count(*) FROM messages WHERE session_id=?1")?
        .query_row([session], |row| row.get(0))?;
    let last_created_at_ms = last_stamp.unwrap_or(0);
    let edited = events != "session_events";
    if edited {
        // Freshness and appended IDs refer to the unfiltered journal.
        (max_event_log_id, projected_event_count) = db.query_row(
            "SELECT COALESCE(max(log_id),0),count(*) FROM session_events
             WHERE session_id=?1 AND type IN (?2,?3) AND log_id>?4",
            params![session, EVENT_TYPE, TERMINAL_RECEIPT_EVENT, through],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
    }
    let has_complex = i64::from(
        edited
            || through > 0
            || tables.fork_messages
            || tables.briefings
            || tables.imports
            || has_terminal_receipt
            || has_persona,
    );
    let save_state = |db: &Connection| -> rusqlite::Result<()> {
        db.prepare_cached(
            "INSERT INTO rust_chat_projection_state
                (session_id,projected_log_id,projected_event_count,projected_message_count,last_turn_log_id,last_model_log_id,last_created_at_ms,has_complex_tables)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8)
             ON CONFLICT(session_id) DO UPDATE SET
                projected_log_id=excluded.projected_log_id,
                projected_event_count=excluded.projected_event_count,
                projected_message_count=excluded.projected_message_count,
                last_turn_log_id=excluded.last_turn_log_id,
                last_model_log_id=excluded.last_model_log_id,
                last_created_at_ms=excluded.last_created_at_ms,
                has_complex_tables=excluded.has_complex_tables",
        )?
        .execute(params![
            session,
            max_event_log_id,
            projected_event_count,
            projected_message_count,
            last_turn_log_id,
            last_model_log_id,
            last_created_at_ms,
            has_complex,
        ])?;
        Ok(())
    };
    if save_state(db).is_err() {
        db.execute_batch(PROJECTION_STATE_SCHEMA)?;
        save_state(db)?;
    }
    Ok(())
}

/// Fast O(1) incremental materialization for an ordinary User event append.
/// Returns `Ok(true)` if materialized directly, or `Ok(false)` to fall back to full `project_log`.
#[allow(clippy::too_many_arguments)]
pub(super) fn try_project_incremental_user(
    db: &Connection,
    session: &str,
    event_log_id: i64,
    now_ms: i64,
    content: &str,
    client_id: Option<&str>,
    segments: Option<&str>,
    has_persona: bool,
    stream_stats: Option<StreamStats>,
) -> Result<bool, Error> {
    if has_persona {
        return Ok(false);
    }
    let state: Option<(i64, i64, i64, i64, i64, i64, i64)> = match db.prepare_cached(
        "SELECT projected_log_id,projected_event_count,projected_message_count,last_turn_log_id,last_model_log_id,last_created_at_ms,has_complex_tables
         FROM rust_chat_projection_state WHERE session_id=?1",
    ) {
        Ok(mut stmt) => stmt
            .query_row([session], |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                ))
            })
            .optional()?,
        Err(_) => return Ok(false),
    };
    let Some((
        projected_log_id,
        projected_event_count,
        projected_message_count,
        last_turn_log_id,
        last_model_log_id,
        last_created_at_ms,
        has_complex,
    )) = state
    else {
        return Ok(false);
    };
    if has_complex != 0 || event_log_id <= projected_log_id {
        return Ok(false);
    }
    // Confirm no unprojected events or external message mutations occurred since last projection.
    let prev_max: i64 = db
        .prepare_cached(
            "SELECT MAX(
                COALESCE((SELECT MAX(log_id) FROM session_events WHERE session_id=?1 AND type=?2 AND log_id<?4), 0),
                COALESCE((SELECT MAX(log_id) FROM session_events WHERE session_id=?1 AND type=?3 AND log_id<?4), 0)
             )",
        )?
        .query_row(
            params![session, EVENT_TYPE, TERMINAL_RECEIPT_EVENT, event_log_id],
            |row| row.get(0),
        )?;
    let cur_msgs: i64 = db
        .prepare_cached("SELECT count(*) FROM messages WHERE session_id=?1")?
        .query_row([session], |row| row.get(0))?;
    if prev_max != projected_log_id || cur_msgs != projected_message_count {
        return Ok(false);
    }
    // If there was a previous turn, ensure it had no trailing non-trivial stream frames
    // (such as an error or provider tool call) after its last model record.
    if last_turn_log_id > 0 {
        let Some(stats) = stream_stats else {
            return Ok(false);
        };
        if stats.last_special_stream_log_id > last_model_log_id
            || stats.has_rollback
            || !stats.all_valid_type
            || stats.max_frame_bytes > MAX_STREAM_EVENT_BYTES as i64
        {
            return Ok(false);
        }
        // Also ensure no token/thinking frames trailed after the previous turn's last model record.
        let has_trailing_text: bool = db
            .prepare_cached(
                "SELECT EXISTS(SELECT 1 FROM session_events
                 WHERE session_id=?1 AND type=?2 AND log_id>?3 AND log_id<?4
                   AND json_extract(payload, '$.type') NOT IN ('done', 'context_usage', 'request'))",
            )?
            .query_row(
                params![session, STREAM_EVENT_TYPE, last_model_log_id, event_log_id],
                |row| row.get(0),
            )?;
        if has_trailing_text {
            return Ok(false);
        }
    }
    let mut last_stamp = (projected_message_count > 0).then_some(last_created_at_ms);
    let created_at = next_stamp(now_ms, &mut last_stamp)?;
    let id = client_id
        .map(str::to_owned)
        .unwrap_or_else(|| projected_user_id(session, event_log_id));
    db.prepare_cached(
        "INSERT INTO messages(id,session_id,role,content,tool_calls,created_at,segments,thinking)
         VALUES(?1,?2,'user',?3,NULL,?4,?5,NULL)",
    )?
    .execute(params![id, session, content, created_at, segments])?;
    db.prepare_cached(
        "UPDATE rust_chat_projection_state
         SET projected_log_id=?2,
             projected_event_count=?3,
             projected_message_count=?4,
             last_turn_log_id=?5,
             last_model_log_id=?6,
             last_created_at_ms=?7
         WHERE session_id=?1",
    )?
    .execute(params![
        session,
        event_log_id,
        projected_event_count + 1,
        projected_message_count + 1,
        event_log_id,
        event_log_id,
        last_stamp.unwrap_or(now_ms),
    ])?;
    Ok(true)
}

/// Fast O(1) incremental materialization for an ordinary plain-text Assistant event append.
/// Returns `Ok(true)` if materialized directly, or `Ok(false)` to fall back to full `project_log`.
#[allow(clippy::too_many_arguments)]
pub(super) fn try_project_incremental_assistant(
    db: &Connection,
    session: &str,
    event_log_id: i64,
    now_ms: i64,
    content: &str,
    thinking: &str,
    has_tool_calls: bool,
    stream_stats: Option<StreamStats>,
) -> Result<bool, Error> {
    if has_tool_calls {
        return Ok(false);
    }
    let state: Option<(i64, i64, i64, i64, i64, i64, i64)> = match db.prepare_cached(
        "SELECT projected_log_id,projected_event_count,projected_message_count,last_turn_log_id,last_model_log_id,last_created_at_ms,has_complex_tables
         FROM rust_chat_projection_state WHERE session_id=?1",
    ) {
        Ok(mut stmt) => stmt
            .query_row([session], |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                ))
            })
            .optional()?,
        Err(_) => return Ok(false),
    };
    let Some((
        projected_log_id,
        projected_event_count,
        projected_message_count,
        last_turn_log_id,
        last_model_log_id,
        last_created_at_ms,
        has_complex,
    )) = state
    else {
        return Ok(false);
    };
    // Only handle the first assistant message of the current turn (single-round reply).
    if has_complex != 0
        || last_turn_log_id <= 0
        || last_turn_log_id != last_model_log_id
        || event_log_id <= projected_log_id
    {
        return Ok(false);
    }
    let Some(stats) = stream_stats else {
        return Ok(false);
    };
    if stats.last_special_stream_log_id > last_turn_log_id
        || stats.has_rollback
        || !stats.all_valid_type
        || stats.max_frame_bytes > MAX_STREAM_EVENT_BYTES as i64
    {
        return Ok(false);
    }
    let prev_max: i64 = db
        .prepare_cached(
            "SELECT MAX(
                COALESCE((SELECT MAX(log_id) FROM session_events WHERE session_id=?1 AND type=?2 AND log_id<?4), 0),
                COALESCE((SELECT MAX(log_id) FROM session_events WHERE session_id=?1 AND type=?3 AND log_id<?4), 0)
             )",
        )?
        .query_row(
            params![session, EVENT_TYPE, TERMINAL_RECEIPT_EVENT, event_log_id],
            |row| row.get(0),
        )?;
    let cur_msgs: i64 = db
        .prepare_cached("SELECT count(*) FROM messages WHERE session_id=?1")?
        .query_row([session], |row| row.get(0))?;
    if prev_max != projected_log_id || cur_msgs != projected_message_count {
        return Ok(false);
    }
    let mut last_stamp = Some(last_created_at_ms);
    let created_at = next_stamp(now_ms, &mut last_stamp)?;
    let id = projected_assistant_id(session, last_turn_log_id);
    let mut segments_vec = Vec::with_capacity(2);
    if !thinking.is_empty() {
        segments_vec.push(json!({"type":"thinking","content":thinking}));
    }
    if !content.is_empty() {
        segments_vec.push(json!({"type":"text","content":content}));
    }
    let segments = (!segments_vec.is_empty())
        .then(|| serde_json::to_string(&segments_vec))
        .transpose()?;
    let thinking_col = (!thinking.is_empty()).then_some(thinking);
    db.prepare_cached(
        "INSERT INTO messages(id,session_id,role,content,tool_calls,created_at,segments,thinking)
         VALUES(?1,?2,'assistant',?3,NULL,?4,?5,?6)",
    )?
    .execute(params![
        id,
        session,
        content,
        created_at,
        segments,
        thinking_col
    ])?;
    db.prepare_cached(
        "UPDATE rust_chat_projection_state
         SET projected_log_id=?2,
             projected_event_count=?3,
             projected_message_count=?4,
             last_model_log_id=?5,
             last_created_at_ms=?6
         WHERE session_id=?1",
    )?
    .execute(params![
        session,
        event_log_id,
        projected_event_count + 1,
        projected_message_count + 1,
        event_log_id,
        last_stamp.unwrap_or(now_ms),
    ])?;
    Ok(true)
}

/// Partial content, thinking, display segments and call summaries after the model record.
type StreamTail = (String, String, Vec<Value>, Option<Vec<Value>>);

// Reconstruct displayable frames after the last durable model record. The
// transaction pins both this tail and the returned cursor to the same snapshot.
fn terminal_notice(frame: &Value) -> Result<Value, Error> {
    let content = frame["content"].as_str().ok_or("Invalid terminal notice")?;
    Ok(json!({"type":"terminal_notice","content":content}))
}

fn is_discarded_provider_delta(frame: &Value, discarded_attempts: &HashSet<String>) -> bool {
    matches!(
        frame["type"].as_str(),
        Some("token" | "thinking" | "tool_call_delta")
    ) && frame["providerAttemptId"]
        .as_str()
        .is_some_and(|id| discarded_attempts.contains(id))
}

// These frames update live session state or diagnostics. They can share the
// transcript log without changing the reconstructed assistant message.
fn is_non_message_frame(frame: &Value, session: &str) -> bool {
    match frame["type"].as_str() {
        // The first pass applies rollbacks by identifying discarded attempts.
        Some(
            "content_rollback" | "context_usage" | "todo_list" | "file_changed" | "request"
            | "done",
        ) => true,
        // The owner stream replays this receipt. It never adds transcript content.
        Some("steering.undelivered") => {
            frame.as_object().is_some_and(|fields| fields.len() == 2)
                && frame["queuedMessageId"]
                    .as_str()
                    .is_some_and(|id| !id.trim().is_empty())
        }
        Some("steering") => frame["hidden"] == true,
        Some(
            "mode_notice" | "context_flow" | "session_info" | "provider_fallback" | "plan_complete",
        ) => true,
        Some("message") => frame["sessionId"] == session,
        // Older ACP turns persisted stderr without a chat session ID.
        Some("activity") if frame["kind"] == "stderr" && frame["sessionId"] == "" => true,
        Some(
            "activity"
            | "session.started"
            | "session.completed"
            | "session.error"
            | "turn.started"
            | "turn.completed"
            | "tool.approval-response"
            | "usage",
        ) => frame["sessionId"] == session,
        _ => false,
    }
}

fn stream_tail(
    db: &Connection,
    session: &str,
    consent: Option<&ConsentManager>,
) -> Result<StreamTail, Error> {
    let stats = match read_fresh_stream_stats(db, session)? {
        Some((stats, _)) => stats,
        None => recompute_stream_stats(db, session)?,
    };
    stream_tail_with_stats(db, session, consent, stats)
}

fn stream_tail_with_stats(
    db: &Connection,
    session: &str,
    consent: Option<&ConsentManager>,
    stats: StreamStats,
) -> Result<StreamTail, Error> {
    // A TypeScript request also ends the preceding Rust display tail.
    // Otherwise an old Rust failure can attach to a newer TypeScript reply.
    let last_turn_boundary: i64 = db
        .prepare_cached(
            "SELECT MAX(
                COALESCE((SELECT MAX(log_id) FROM session_events WHERE session_id=?1 AND type=?2), 0),
                COALESCE((SELECT MAX(log_id) FROM session_events WHERE session_id=?1 AND type='request'), 0)
             )",
        )?
        .query_row(params![session, EVENT_TYPE], |r| r.get(0))?;
    if !(0..=MAX_STREAM_EVENT_BYTES as i64).contains(&stats.max_frame_bytes) {
        return Err("Stream frame exceeds limits".into());
    }
    if !stats.all_valid_type {
        return Err("Invalid stream frame".into());
    }
    if stats.max_log_id <= last_turn_boundary {
        return Ok((String::new(), String::new(), Vec::new(), None));
    }
    let discarded_attempts = if stats.has_rollback {
        discarded_provider_attempts(db, session)?
    } else {
        HashSet::new()
    };
    let events = super::chat_edit_history::source(db, session)?;
    let mut statement = db.prepare_cached(&format!("SELECT payload,created_at FROM {events} WHERE session_id=? AND type='rust.chat.stream' AND log_id>? ORDER BY log_id"))?;
    let mut rows = statement.query(params![session, last_turn_boundary])?;
    let (mut content, mut thinking, mut segments) = (String::new(), String::new(), Vec::new());
    let mut calls_loaded = false;
    let mut calls: Vec<Value> = Vec::new();
    let mut calls_changed = false;
    let mut pending_loaded = false;
    let mut pending: Option<HashSet<String>> = None;
    let mut slots = std::collections::HashMap::new();
    let mut skill_calls = Vec::new();
    let load_calls = |db: &Connection,
                      calls_loaded: &mut bool,
                      calls: &mut Vec<Value>|
     -> Result<(), Error> {
        if *calls_loaded {
            return Ok(());
        }
        *calls_loaded = true;
        let raw_calls: Option<String> = db
            .prepare_cached(
                "SELECT tool_calls FROM messages WHERE session_id=? AND role<>'tool' AND NOT (role='system' AND COALESCE(segments,'')='\"inline-terminal-receipt\"') ORDER BY created_at DESC,id DESC LIMIT 1",
            )?
            .query_row([session], |r| r.get(0))
            .optional()?
            .flatten();
        if let Some(raw) = raw_calls {
            *calls = serde_json::from_str(&raw)?;
        }
        Ok(())
    };
    while let Some(row) = rows.next()? {
        let value: Value = serde_json::from_str(row.get_ref(0)?.as_str()?)?;
        if is_discarded_provider_delta(&value, &discarded_attempts) {
            continue;
        }
        match value["type"].as_str() {
            Some("terminal_notice") => segments.push(terminal_notice(&value)?),
            Some("provider_retry") if value["sessionId"] == session => {
                append_provider_retry(&mut segments, &value)?;
            }
            Some("steering") if value["hidden"] != true && value["sessionId"] == session => {
                segments.push(steering_segment(&value)?);
            }

            Some(kind @ ("token" | "thinking")) => {
                append_display_text(&mut content, &mut thinking, &mut segments, kind, &value)?;
            }
            Some("tool_call_delta") => {
                load_calls(db, &mut calls_loaded, &mut calls)?;
                apply_call_delta(&mut calls, &mut segments, &mut slots, &value, row.get(1)?)?;
                calls_changed = true;
            }
            Some("tool_start" | "tool_result") => {
                load_calls(db, &mut calls_loaded, &mut calls)?;
                calls_changed |= apply_tool_frame(&mut calls, &value)?;
            }
            Some("error") => {
                let message = value["message"].as_str().ok_or("Invalid error frame")?;
                let segment = json!({"type":"error","content":message});
                if !segments.contains(&segment) {
                    segments.push(segment);
                }
            }
            Some("tool.start" | "tool.output" | "tool.result") if value["sessionId"] == session => {
                load_calls(db, &mut calls_loaded, &mut calls)?;
                calls_changed |=
                    apply_display_tool_frame(&mut calls, &mut segments, &value, row.get(1)?);
            }
            Some("skill.start" | "skill.result") if value["sessionId"] == session => {
                calls_changed |=
                    apply_display_tool_frame(&mut skill_calls, &mut segments, &value, row.get(1)?);
            }
            Some("tool.approval-required") => {
                // Display only approvals that are still pending in the consent owner.
                if !pending_loaded {
                    pending_loaded = true;
                    pending = consent.map(|consent| {
                        consent
                            .list_pending(Some(session))
                            .into_iter()
                            .map(|request| request.snapshot().action_id)
                            .collect::<HashSet<_>>()
                    });
                }
                if value["sessionId"] == session
                    && let Some(request) = value["requestId"].as_str()
                    && pending.as_mut().is_some_and(|ids| ids.remove(request))
                {
                    load_calls(db, &mut calls_loaded, &mut calls)?;
                    let id = format!("approval-{request}");
                    calls.push(
                        json!({"callId":id,"tool":value["tool"],"args":value["args"],"ok":true,
                        "message":"Awaiting approval","status":"pending","approvalState":"pending",
                        "approvalRequestId":request,"startedAt":row.get::<_, i64>(1)?}),
                    );
                    add_tool_group(&mut segments, &id);
                    calls_changed = true;
                }
            }
            _ if is_non_message_frame(&value, session) => {}
            // Never advance past a frame whose UI effects we cannot reconstruct.
            _ => return Err("Unprojected stream frame".into()),
        }
    }
    if calls_changed {
        load_calls(db, &mut calls_loaded, &mut calls)?;
    }
    skill_calls.append(&mut calls);
    Ok((
        content,
        thinking,
        segments,
        calls_changed.then_some(skill_calls),
    ))
}

pub(crate) fn live_fork_snapshot(
    db: &Connection,
    session: &str,
    owner: &str,
    turn_id: &str,
    consent: Option<&ConsentManager>,
) -> Result<Option<LiveSnapshot>, Error> {
    // The lease can start before the first write and outlive the terminal write.
    // A matching durable start identifies both the live interval and its user event.
    let request: Option<i64> = db.query_row(
        "SELECT t.request_log_id FROM rust_chat_turns t JOIN sessions s ON s.id=t.session_id WHERE t.turn_id=?1 AND s.id=?2 AND t.owner_id=?3 AND s.user_id=?3 AND s.status='active' AND t.state='started'",
        params![turn_id, session, owner], |row| row.get(0),
    ).optional()?;
    let Some(request) = request else {
        return Ok(None);
    };
    let checkpoint_id = format!("{}{}:assistant", prefix(session), request - 1);
    let mut snapshot = db.query_row(
        "SELECT content,thinking,segments,tool_calls,persona FROM messages WHERE id=? AND session_id=? AND role='assistant'",
        params![checkpoint_id, session],
        |row| Ok(LiveSnapshot {
            content: row.get(0)?,
            thinking: row.get(1)?,
            segments: row.get(2)?,
            tool_calls: row.get(3)?,
            persona: row.get(4)?,
        }),
    ).optional()?.unwrap_or_default();
    let (content, thinking, segments, calls) = stream_tail(db, session, consent)?;
    snapshot.content.push_str(&content);
    if !thinking.is_empty() {
        snapshot
            .thinking
            .get_or_insert_with(String::new)
            .push_str(&thinking);
    }
    if !segments.is_empty() {
        let mut existing: Vec<Value> = snapshot
            .segments
            .as_deref()
            .map(serde_json::from_str)
            .transpose()?
            .unwrap_or_default();
        for segment in segments {
            if segment["type"] != "error" || !existing.contains(&segment) {
                existing.push(segment);
            }
        }
        snapshot.segments = Some(serde_json::to_string(&existing)?);
    }
    if let Some(calls) = calls {
        snapshot.tool_calls = Some(serde_json::to_string(&calls)?);
    }
    Ok(Some(snapshot))
}

pub async fn project_messages(
    auth: AuthState,
    owner: String,
    session: String,
    limit: Option<usize>,
    before: Option<String>,
) -> Result<Value, String> {
    project_messages_for_reader(auth, owner, session, limit, before, false, None)
        .await?
        .ok_or_else(|| "Active session is unavailable".to_owned())
}

/// Authorize and project in one SQLite transaction, so revocation and the
/// returned history are observed in the same database snapshot.
pub(crate) async fn project_messages_for_reader(
    auth: AuthState,
    reader: String,
    session: String,
    limit: Option<usize>,
    before: Option<String>,
    allow_shared: bool,
    consent: Option<ConsentManager>,
) -> Result<Option<Value>, String> {
    project_message_window(
        auth,
        reader,
        session,
        MessageWindow {
            limit,
            before,
            ..MessageWindow::default()
        },
        allow_shared,
        consent,
    )
    .await
}

#[derive(Clone, Default)]
pub(crate) struct MessageWindow {
    pub limit: Option<usize>,
    pub before: Option<String>,
    pub start: Option<usize>,
    pub summarize_tools: bool,
}

#[derive(Clone, Copy)]
struct WindowSnapshot {
    visible_message_count: Option<usize>,
    stream: Option<StreamStats>,
}

enum WindowRead {
    Ready(WindowSnapshot),
    Repair(Option<StreamStats>),
}

// Rebuild old or missing statistics on the read pool. The writer only needs to
// recheck authorization and the append-only cursor before installing the cache.
fn check_window(db: &Connection, session: &str, include_tail: bool) -> Result<WindowRead, Error> {
    let stream = if include_tail {
        match read_fresh_stream_stats(db, session)? {
            Some((stats, _)) => Some(stats),
            None => {
                let stats = recompute_stream_stats(db, session)?;
                if stats.max_log_id != 0 {
                    return Ok(WindowRead::Repair(Some(stats)));
                }
                Some(stats)
            }
        }
    } else {
        None
    };
    let Some(fresh) = check_projection_fresh(db, session)? else {
        return Ok(WindowRead::Repair(None));
    };
    Ok(WindowRead::Ready(WindowSnapshot {
        visible_message_count: fresh.visible_message_count,
        stream,
    }))
}

fn repair_window(
    db: &Connection,
    session: &str,
    include_tail: bool,
    rebuilt: Option<StreamStats>,
) -> Result<WindowSnapshot, Error> {
    repair_materialized_history(db, session)?;
    let stream = if include_tail {
        Some(match read_fresh_stream_stats(db, session)? {
            Some((stats, _)) => stats,
            None => {
                let current = max_session_log(db, session)?;
                let stats = match rebuilt {
                    Some(stats) if stats.max_log_id == current => stats,
                    _ => recompute_stream_stats(db, session)?,
                };
                save_stream_stats(db, session, stats)?;
                stats
            }
        })
    } else {
        None
    };
    Ok(WindowSnapshot {
        visible_message_count: None,
        stream,
    })
}

pub(crate) async fn project_message_window(
    auth: AuthState,
    reader: String,
    session: String,
    window: MessageWindow,
    allow_shared: bool,
    consent: Option<ConsentManager>,
) -> Result<Option<Value>, String> {
    let MessageWindow {
        limit,
        before,
        start: from,
        summarize_tools,
    } = window;
    let limit = limit.unwrap_or(50);
    if !(1..=100).contains(&limit) {
        return Err("Invalid message limit".into());
    }
    let before = before
        .map(|value| {
            if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
                return Err("Invalid message cursor".to_owned());
            }
            value
                .parse::<usize>()
                .map_err(|_| "Invalid message cursor".to_owned())
        })
        .transpose()?;
    // Fast read-only path on the WAL read pool when materialized history is already up to date.
    enum ReadAttempt {
        Done(Option<Value>),
        NeedsRepair(Option<StreamStats>),
    }
    let read_auth = auth.clone();
    let read_reader = reader.clone();
    let read_session = session.clone();
    let read_consent = consent.clone();
    let attempt = read_auth
        .with_read_database(move |db| {
            let tx = db.unchecked_transaction()?;
            let access: Option<(String, bool)> = tx
                .prepare_cached(HISTORY_ACCESS)?
                .query_row(params![read_session, read_reader, allow_shared], |row| {
                    Ok((row.get(0)?, row.get(1)?))
                })
                .optional()?;
            let Some((active, is_owner)) = access else {
                return Ok(ReadAttempt::Done(None));
            };
            let snapshot = match check_window(&tx, &read_session, from.is_none())? {
                WindowRead::Ready(snapshot) => snapshot,
                WindowRead::Repair(stats) => return Ok(ReadAttempt::NeedsRepair(stats)),
            };
            let result = read_projected_message_window(
                &tx,
                &read_session,
                active,
                is_owner,
                limit,
                before,
                from,
                summarize_tools,
                read_consent.as_ref(),
                snapshot,
            )?;
            Ok(ReadAttempt::Done(Some(result)))
        })
        .await
        .map_err(|_| "Messages could not be loaded".to_owned())?;
    let rebuilt = match attempt {
        ReadAttempt::Done(result) => return Ok(result),
        ReadAttempt::NeedsRepair(stats) => stats,
    };
    auth.with_database(move |db| {
        let tx = db.unchecked_transaction()?;
        let access: Option<(String, bool)> = tx
            .prepare_cached(HISTORY_ACCESS)?
            .query_row(params![session, reader, allow_shared], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .optional()?;
        let Some((active, is_owner)) = access else {
            return Ok(None);
        };
        let snapshot = repair_window(&tx, &session, from.is_none(), rebuilt)?;
        let result = read_projected_message_window(
            &tx,
            &session,
            active,
            is_owner,
            limit,
            before,
            from,
            summarize_tools,
            consent.as_ref(),
            snapshot,
        )?;
        tx.commit()?;
        Ok(Some(result))
    })
    .await
    .map_err(|_| "Messages could not be loaded".into())
}

const MESSAGES_WINDOW_ASC_SQL: &str = "SELECT role,content,tool_calls,segments,thinking,id,author_user_id,
              length(CAST(content AS BLOB))+COALESCE(length(CAST(tool_calls AS BLOB)),0)
                +COALESCE(length(CAST(segments AS BLOB)),0)
                +COALESCE(length(CAST(thinking AS BLOB)),0)
                +COALESCE(length(CAST(author_user_id AS BLOB)),0)
                +COALESCE(length(CAST(persona AS BLOB)),0),
              created_at,persona
          FROM messages WHERE session_id=? AND role<>'tool' AND NOT (role='system' AND COALESCE(segments,'')='\"inline-terminal-receipt\"')
          ORDER BY created_at, id LIMIT ? OFFSET ?";
const MESSAGES_WINDOW_DESC_SQL: &str = "SELECT role,content,tool_calls,segments,thinking,id,author_user_id,
              length(CAST(content AS BLOB))+COALESCE(length(CAST(tool_calls AS BLOB)),0)
                +COALESCE(length(CAST(segments AS BLOB)),0)
                +COALESCE(length(CAST(thinking AS BLOB)),0)
                +COALESCE(length(CAST(author_user_id AS BLOB)),0)
                +COALESCE(length(CAST(persona AS BLOB)),0),
              created_at,persona
          FROM messages WHERE session_id=? AND role<>'tool' AND NOT (role='system' AND COALESCE(segments,'')='\"inline-terminal-receipt\"')
          ORDER BY created_at DESC, id DESC LIMIT ? OFFSET ?";

/// A started turn whose provider has not emitted yet: the durable user
/// message is the last visible row, so snapshots need the synthetic empty
/// assistant bubble the client renders its typing indicator on. Bare user
/// appends without a started turn (history fixtures, imports) stay bare.
fn live_turn_awaiting_first_token(tx: &Connection, session: &str) -> Result<bool, Error> {
    let started: bool = match tx.prepare_cached(
        "SELECT EXISTS(SELECT 1 FROM rust_chat_turns WHERE session_id=?1 AND state='started')",
    ) {
        Ok(mut stmt) => stmt.query_row([session], |row| row.get(0))?,
        Err(_) => false,
    };
    if !started {
        return Ok(false);
    }
    let last_role: Option<String> = tx
        .prepare_cached(
            "SELECT role FROM messages WHERE session_id=? AND role<>'tool' AND NOT (role='system' AND COALESCE(segments,'')='\"inline-terminal-receipt\"') ORDER BY created_at DESC,id DESC LIMIT 1",
        )?
        .query_row([session], |row| row.get(0))
        .optional()?;
    Ok(last_role.as_deref() != Some("assistant"))
}

#[allow(clippy::too_many_arguments)]
fn read_projected_message_window(
    tx: &Connection,
    session: &str,
    active: String,
    is_owner: bool,
    limit: usize,
    before: Option<usize>,
    from: Option<usize>,
    summarize_tools: bool,
    consent: Option<&ConsentManager>,
    snapshot: WindowSnapshot,
) -> Result<Value, Error> {
    let may_include_tail = from.is_none();
    let (partial_content, partial_thinking, partial_segments, partial_calls) =
        if let Some(stats) = snapshot.stream {
            stream_tail_with_stats(tx, session, consent.filter(|_| is_owner), stats)?
        } else {
            (String::new(), String::new(), Vec::new(), None)
        };
    let has_partial = !partial_segments.is_empty();
    let live_empty = may_include_tail && live_turn_awaiting_first_token(tx, session)?;
    let synthetic = if has_partial {
        // Inline terminal receipts are internal bookkeeping rows, not history.
        let last_role: Option<String> = tx
            .prepare_cached(
                "SELECT role FROM messages WHERE session_id=? AND role<>'tool' AND NOT (role='system' AND COALESCE(segments,'')='\"inline-terminal-receipt\"') ORDER BY created_at DESC,id DESC LIMIT 1",
            )?
            .query_row([session], |row| row.get(0))
            .optional()?;
        last_role.as_deref() != Some("assistant")
    } else {
        live_empty
    };
    let db_total = match snapshot.visible_message_count {
        Some(count) => count,
        None => {
            let count: i64 = tx
                .prepare_cached(
                    "SELECT count(*) FROM messages WHERE session_id=? AND role<>'tool' AND NOT (role='system' AND COALESCE(segments,'')='\"inline-terminal-receipt\"')",
                )?
                .query_row([session], |row| row.get(0))?;
            usize::try_from(count).map_err(|_| "Invalid message count")?
        }
    };
    let total = db_total + usize::from(synthetic);
    let (start, end) = if let Some(from) = from {
        (from.min(total), from.saturating_add(limit).min(total))
    } else {
        let end = before.filter(|&before| before < total).unwrap_or(total);
        (end.saturating_sub(limit), end)
    };
    let db_end = end.min(db_total);
    let db_start = start.min(db_end);
    let include_tail = may_include_tail && end == total;
    let summarize = is_owner && summarize_tools;
    let from_tail = summarize && from.is_none();
    let (sql, offset) = if from_tail {
        (MESSAGES_WINDOW_DESC_SQL, db_total - db_end)
    } else {
        (MESSAGES_WINDOW_ASC_SQL, db_start)
    };
    let mut statement = tx.prepare_cached(sql)?;
    let mut rows = statement.query(params![session, (db_end - db_start) as i64, offset as i64])?;
    let mut messages = Vec::new();
    let mut raw_bytes = 0usize;
    let mut projected_bytes = 2usize;
    while let Some(row) = rows.next()? {
        let mut size =
            usize::try_from(row.get::<_, i64>(7)?).map_err(|_| "Invalid stored message length")?;
        let mut compact = None;
        // Do not make a whole conversation unreadable because a file alone
        // exceeds the display budget. Keep the original in SQLite for tools.
        let page_limit = if from_tail {
            SUMMARY_PAGE_BYTES
        } else {
            MAX_BYTES - 128 * 1024
        };
        if raw_bytes.saturating_add(size) > page_limit
            && row.get::<_, String>(0)? == "user"
            && let rusqlite::types::ValueRef::Text(raw) = row.get_ref(3)?
            && let Some(short) = compact_uploads(raw)
        {
            size = size
                .saturating_sub(raw.len())
                .saturating_add(short.to_string().len());
            compact = Some(short);
        }
        raw_bytes = raw_bytes.checked_add(size).ok_or("Message size overflow")?;
        // Stored bytes only bound the output when nothing is summarized away.
        // A summarized page is governed by its projected size below, so a few
        // multi-MB stored tool calls cannot fail the whole window.
        if (from_tail && size > MAX_BYTES) || (!summarize && !from_tail && raw_bytes > MAX_BYTES) {
            if !messages.is_empty() {
                break;
            }
            return Err("Message page exceeds output limits".into());
        }
        let index = if from_tail {
            db_end - 1 - messages.len()
        } else {
            db_start + messages.len()
        };
        // A live tool tail replaces this row's persisted calls, so it
        // cannot be advertised as deferred details belonging to the row.
        let overridden = include_tail && index + 1 == total && partial_calls.is_some();
        let message = display_history_row(row, session, index, summarize && !overridden, compact)?;
        let projected_cap = if from_tail {
            SUMMARY_PAGE_BYTES
        } else {
            MAX_BYTES
        };
        if summarize {
            let mut encoded_size = JsonBudget(0);
            let measured = serde_json::to_writer(&mut encoded_size, &message);
            if measured.is_err() && messages.is_empty() {
                return Err("Serialized message page exceeds output limits".into());
            }
            projected_bytes += encoded_size.0 + usize::from(!messages.is_empty());
            if !messages.is_empty() && (measured.is_err() || projected_bytes > projected_cap) {
                break;
            }
        }
        messages.push(message);
        if summarize && projected_bytes >= projected_cap {
            break;
        }
    }
    drop(rows);
    drop(statement);
    let first_retained = if from_tail {
        db_end - messages.len()
    } else {
        start
    };
    // A page cut short by the byte budget ends at the first index not yet
    // returned; callers compare this against their requested window.
    let returned_end = if from_tail {
        end
    } else {
        db_start + messages.len()
    };
    if from_tail {
        messages.reverse();
    }
    if (has_partial || live_empty) && include_tail {
        if synthetic {
            messages.push(
                json!({"id":format!("{session}-{}",total-1),"role":"assistant","content":""}),
            );
        }
        if has_partial && let Some(last) = messages.last_mut() {
            let existing = last["content"].as_str().unwrap_or("").to_owned();
            last["content"] = json!(existing + &partial_content);
            let existing = last["thinking"].as_str().unwrap_or("").to_owned();
            if !existing.is_empty() || !partial_thinking.is_empty() {
                last["thinking"] = json!(existing + &partial_thinking);
            }
            if !last["segments"].is_array() {
                last["segments"] = json!([]);
            }
            let existing_segments = last["segments"].as_array_mut().unwrap();
            for segment in partial_segments {
                if segment["type"] != "error" || !existing_segments.contains(&segment) {
                    existing_segments.push(segment);
                }
            }
        }
    }
    if include_tail && let Some(calls) = partial_calls {
        let last = messages
            .last_mut()
            .ok_or("Tool start has no assistant message")?;
        if last["role"] != "assistant" {
            return Err("Tool start has no assistant message".into());
        }
        last["toolCalls"] = json!(calls);
    }
    if !is_owner {
        messages.retain(|message| matches!(message["role"].as_str(), Some("user" | "assistant")));
        for message in &mut messages {
            let mut filtered = serde_json::Map::new();
            for key in ["id", "role", "content", "authorUserId"] {
                if let Some(value) = message.get(key) {
                    filtered.insert(key.to_owned(), value.clone());
                }
            }
            *message = Value::Object(filtered);
        }
    }
    let seq = match snapshot.stream {
        Some(stats) => stats.max_log_id,
        None => max_session_log(tx, session)?,
    };
    // Only the runtime route can establish live ownership; persisted frames cannot.
    let mut result = json!({"sessionId":session,"streaming":false,"seq":seq,"lastActiveAt":active,"total":total,"hasMore":first_retained>0,"limit":limit,"messages":messages});
    if from.is_some() {
        result["start"] = json!(start);
        result["end"] = json!(returned_end);
    }
    if serde_json::to_writer(JsonBudget(0), &result).is_err() {
        return Err("Serialized message page exceeds output limits".into());
    }
    Ok(result)
}

pub(crate) enum HttpWindowResult {
    Unauthorized,
    NotFound,
    Ready { owner: String, value: Value },
    ReadyBytes { bytes: Vec<u8> },
}

/// Single-hop authenticated HTTP history read: verifies user existence, session access,
/// projection freshness, stream tail, and message page in one read-pool snapshot, falling
/// back to the writer only when legacy history actually requires repair.
pub(crate) async fn project_message_window_for_http(
    auth: AuthState,
    reader: String,
    session: String,
    window: MessageWindow,
    allow_shared: bool,
    consent: Option<ConsentManager>,
    streaming_owner: Option<String>,
) -> Result<HttpWindowResult, String> {
    let MessageWindow {
        limit,
        before,
        start: from,
        summarize_tools,
    } = window;
    let limit = limit.unwrap_or(50);
    if !(1..=100).contains(&limit) {
        return Err("Invalid message limit".into());
    }
    let before = before
        .map(|value| {
            if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
                return Err("Invalid message cursor".to_owned());
            }
            value
                .parse::<usize>()
                .map_err(|_| "Invalid message cursor".to_owned())
        })
        .transpose()?;
    const HTTP_HISTORY_ACCESS: &str =
        "SELECT s.user_id, s.last_active_at, s.user_id=?2 FROM sessions s
         WHERE s.id=?1 AND s.status='active' AND (s.user_id=?2 OR
            (?3 AND s.shared_with_project=1 AND EXISTS (
                SELECT 1 FROM projects p WHERE p.id=s.project_id AND p.status='active' AND
                    (p.user_id=?2 OR EXISTS (
                        SELECT 1 FROM project_members m WHERE m.project_id=p.id AND m.user_id=?2
                    ))
            ))
         )";
    enum FastResult {
        Unauthorized,
        NotFound,
        NeedsRepair(Option<StreamStats>),
        Ready { owner: String, value: Value },
        ReadyBytes { bytes: Vec<u8> },
    }
    let read_auth = auth.clone();
    let read_reader = reader.clone();
    let read_session = session.clone();
    let read_consent = consent.clone();
    let read_streaming_owner = streaming_owner.clone();
    let fast = read_auth
        .with_read_database(move |db| {
            let tx = db.unchecked_transaction()?;
            if !crate::services::users::UserService::new(&tx).exists(&read_reader)? {
                return Ok(FastResult::Unauthorized);
            }
            let access: Option<(Option<String>, String, bool)> = tx
                .prepare_cached(HTTP_HISTORY_ACCESS)?
                .query_row(params![read_session, read_reader, allow_shared], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                })
                .optional()?;
            let Some((Some(owner), active, is_owner)) = access else {
                return Ok(FastResult::NotFound);
            };
            let snapshot = match check_window(&tx, &read_session, from.is_none())? {
                WindowRead::Ready(snapshot) => snapshot,
                WindowRead::Repair(stats) => return Ok(FastResult::NeedsRepair(stats)),
            };
            let streaming = read_streaming_owner.as_deref() == Some(owner.as_str());
            if let Some(bytes) = try_read_projected_message_window_bytes(
                &tx,
                &read_session,
                &active,
                is_owner,
                streaming,
                limit,
                before,
                from,
                summarize_tools,
                read_consent.as_ref(),
                snapshot,
            )? {
                return Ok(FastResult::ReadyBytes { bytes });
            }
            let value = read_projected_message_window(
                &tx,
                &read_session,
                active,
                is_owner,
                limit,
                before,
                from,
                summarize_tools,
                read_consent.as_ref(),
                snapshot,
            )?;
            Ok(FastResult::Ready { owner, value })
        })
        .await
        .map_err(|_| "Messages could not be loaded".to_owned())?;
    let rebuilt = match fast {
        FastResult::Unauthorized => return Ok(HttpWindowResult::Unauthorized),
        FastResult::NotFound => return Ok(HttpWindowResult::NotFound),
        FastResult::Ready { owner, value } => return Ok(HttpWindowResult::Ready { owner, value }),
        FastResult::ReadyBytes { bytes } => return Ok(HttpWindowResult::ReadyBytes { bytes }),
        FastResult::NeedsRepair(stats) => stats,
    };
    auth.with_database(move |db| {
        let tx = db.unchecked_transaction()?;
        if !crate::services::users::UserService::new(&tx).exists(&reader)? {
            return Ok(HttpWindowResult::Unauthorized);
        }
        let access: Option<(Option<String>, String, bool)> = tx
            .prepare_cached(HTTP_HISTORY_ACCESS)?
            .query_row(params![session, reader, allow_shared], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .optional()?;
        let Some((Some(owner), active, is_owner)) = access else {
            return Ok(HttpWindowResult::NotFound);
        };
        let snapshot = repair_window(&tx, &session, from.is_none(), rebuilt)?;
        let value = read_projected_message_window(
            &tx,
            &session,
            active,
            is_owner,
            limit,
            before,
            from,
            summarize_tools,
            consent.as_ref(),
            snapshot,
        )?;
        tx.commit()?;
        Ok(HttpWindowResult::Ready { owner, value })
    })
    .await
    .map_err(|_| "Messages could not be loaded".into())
}

struct FreshProjection {
    visible_message_count: Option<usize>,
}

fn check_projection_fresh(
    db: &Connection,
    session: &str,
) -> Result<Option<FreshProjection>, Error> {
    let cur_max_event: i64 = db
        .prepare_cached(
            "SELECT MAX(
                COALESCE((SELECT MAX(log_id) FROM session_events WHERE session_id=?1 AND type=?2), 0),
                COALESCE((SELECT MAX(log_id) FROM session_events WHERE session_id=?1 AND type=?3), 0)
             )",
        )?
        .query_row(params![session, EVENT_TYPE, TERMINAL_RECEIPT_EVENT], |row| {
            row.get(0)
        })?;
    if cur_max_event == 0 {
        return Ok(Some(FreshProjection {
            visible_message_count: None,
        }));
    }
    let state: Option<(i64, i64)> = match db.prepare_cached(
        "SELECT projected_log_id,projected_message_count
         FROM rust_chat_projection_state WHERE session_id=?1",
    ) {
        Ok(mut stmt) => stmt
            .query_row([session], |row| Ok((row.get(0)?, row.get(1)?)))
            .optional()?,
        Err(_) => return Ok(None),
    };
    let Some((projected_log_id, projected_message_count)) = state else {
        return Ok(None);
    };
    if projected_log_id != cur_max_event {
        return Ok(None);
    }
    // Single pass over this session's messages checks total row count, native prefix,
    // and visible message count together without querying sqlite_schema on the common path.
    let pfx = prefix(session);
    let (cur_msgs, non_prefixed, visible_msgs): (i64, i64, i64) = db
        .prepare_cached(
            "SELECT count(*),
                    COALESCE(SUM(CASE WHEN substr(id,1,length(?2))<>?2 THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN role<>'tool' AND NOT (role='system' AND COALESCE(segments,'')='\"inline-terminal-receipt\"') THEN 1 ELSE 0 END), 0)
             FROM messages WHERE session_id=?1",
        )?
        .query_row(params![session, pfx], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })?;
    if cur_msgs != projected_message_count {
        return Ok(None);
    }
    if non_prefixed > 0 && has_foreign_history(db, session)? {
        return Ok(None);
    }
    let visible = usize::try_from(visible_msgs).map_err(|_| "Invalid message count")?;
    Ok(Some(FreshProjection {
        visible_message_count: Some(visible),
    }))
}

fn is_projection_fresh(db: &Connection, session: &str) -> Result<bool, Error> {
    Ok(check_projection_fresh(db, session)?.is_some())
}

/// Direct single-pass serializer for the common owner HTTP history read path (no live stream
/// tail, no tool summarization, no non-owner redaction). Avoids constructing an intermediate
/// `serde_json::Value` DOM or serializing the response twice.
#[allow(clippy::too_many_arguments)]
fn try_read_projected_message_window_bytes(
    tx: &Connection,
    session: &str,
    active: &str,
    is_owner: bool,
    streaming: bool,
    limit: usize,
    before: Option<usize>,
    from: Option<usize>,
    summarize_tools: bool,
    consent: Option<&ConsentManager>,
    snapshot: WindowSnapshot,
) -> Result<Option<Vec<u8>>, Error> {
    if !is_owner || summarize_tools {
        return Ok(None);
    }
    let may_include_tail = from.is_none();
    let (_partial_content, _partial_thinking, partial_segments, partial_calls) =
        if let Some(stats) = snapshot.stream {
            stream_tail_with_stats(tx, session, consent, stats)?
        } else {
            (String::new(), String::new(), Vec::new(), None)
        };
    if !partial_segments.is_empty() || partial_calls.is_some() {
        return Ok(None);
    }
    // A live turn before its first token needs the synthetic empty assistant
    // bubble, which only the Value projection below can add.
    if may_include_tail && live_turn_awaiting_first_token(tx, session)? {
        return Ok(None);
    }
    let db_total = match snapshot.visible_message_count {
        Some(count) => count,
        None => {
            let count: i64 = tx
                .prepare_cached(
                    "SELECT count(*) FROM messages WHERE session_id=? AND role<>'tool' AND NOT (role='system' AND COALESCE(segments,'')='\"inline-terminal-receipt\"')",
                )?
                .query_row([session], |row| row.get(0))?;
            usize::try_from(count).map_err(|_| "Invalid message count")?
        }
    };
    let total = db_total;
    let (start, end) = if let Some(from) = from {
        (from.min(total), from.saturating_add(limit).min(total))
    } else {
        let end = before.filter(|&before| before < total).unwrap_or(total);
        (end.saturating_sub(limit), end)
    };
    let db_end = end.min(db_total);
    let db_start = start.min(db_end);
    let mut statement = tx.prepare_cached(MESSAGES_WINDOW_ASC_SQL)?;
    let mut rows = statement.query(params![
        session,
        (db_end - db_start) as i64,
        db_start as i64
    ])?;
    #[derive(serde::Serialize)]
    #[serde(rename_all = "camelCase")]
    struct FastHistoryMessage {
        id: String,
        role: String,
        content: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        system_notice: Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")]
        client_message_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        author_user_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        persona: Option<Value>,
        #[serde(skip_serializing_if = "Option::is_none")]
        tool_calls: Option<Box<serde_json::value::RawValue>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        segments: Option<Box<serde_json::value::RawValue>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        thinking: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        history_row_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        created_at: Option<String>,
    }
    #[derive(serde::Serialize)]
    #[serde(rename_all = "camelCase")]
    struct FastHistoryResponse<'a> {
        session_id: &'a str,
        streaming: bool,
        seq: i64,
        last_active_at: &'a str,
        total: usize,
        has_more: bool,
        limit: usize,
        messages: Vec<FastHistoryMessage>,
        #[serde(skip_serializing_if = "Option::is_none")]
        start: Option<usize>,
        #[serde(skip_serializing_if = "Option::is_none")]
        end: Option<usize>,
    }
    let mut messages = Vec::with_capacity(db_end - db_start);
    let mut raw_bytes = 0usize;
    let page_limit = MAX_BYTES - 128 * 1024;
    while let Some(row) = rows.next()? {
        let mut size =
            usize::try_from(row.get::<_, i64>(7)?).map_err(|_| "Invalid stored message length")?;
        let role: String = row.get(0)?;
        let mut compact_raw: Option<Box<serde_json::value::RawValue>> = None;
        if raw_bytes.saturating_add(size) > page_limit
            && role == "user"
            && let rusqlite::types::ValueRef::Text(raw) = row.get_ref(3)?
            && let Some(short) = compact_uploads(raw)
        {
            let encoded = short.to_string();
            size = size.saturating_sub(raw.len()).saturating_add(encoded.len());
            compact_raw = serde_json::value::RawValue::from_string(encoded).ok();
        }
        raw_bytes = raw_bytes.checked_add(size).ok_or("Message size overflow")?;
        if raw_bytes > MAX_BYTES {
            // Defer to the slow projected window, which returns a partial page.
            return Ok(None);
        }
        let index = db_start + messages.len();
        let persisted_id: String = row.get(5)?;
        let content: String = row.get(1)?;
        let system_notice = (role == "system").then_some(true);
        let (client_message_id, author_user_id) = if role == "user" {
            let cid = persisted_id
                .starts_with("user-")
                .then(|| persisted_id.clone());
            let author = row
                .get::<_, Option<String>>(6)?
                .filter(|author| !author.is_empty());
            (cid, author)
        } else {
            (None, None)
        };
        let persona = if role == "assistant"
            && let Some(raw) = row.get::<_, Option<String>>(9)?
            && let Ok(persona) = serde_json::from_str::<Value>(&raw)
            && ["id", "name", "avatar", "providerId"]
                .iter()
                .all(|key| persona[*key].is_string())
        {
            let mut public = serde_json::Map::new();
            for key in [
                "id",
                "name",
                "avatar",
                "role",
                "providerId",
                "model",
                "sourceThreadId",
                "sourceSessionId",
            ] {
                if let Some(field) = persona.get(key)
                    && (field.is_string() || (key == "model" && field.is_null()))
                {
                    public.insert(key.to_owned(), field.clone());
                }
            }
            Some(Value::Object(public))
        } else {
            None
        };
        let tool_calls = match row.get_ref(2)? {
            rusqlite::types::ValueRef::Text(bytes) => std::str::from_utf8(bytes)
                .ok()
                .and_then(|raw| serde_json::from_str::<Box<serde_json::value::RawValue>>(raw).ok()),
            _ => None,
        };
        let segments = if compact_raw.is_some() {
            compact_raw
        } else {
            match row.get_ref(3)? {
                rusqlite::types::ValueRef::Text(bytes) => {
                    std::str::from_utf8(bytes).ok().and_then(|raw| {
                        serde_json::from_str::<Box<serde_json::value::RawValue>>(raw).ok()
                    })
                }
                _ => None,
            }
        };
        let thinking = row
            .get::<_, Option<String>>(4)?
            .filter(|text| !text.is_empty());
        let is_voice = persisted_id.starts_with(VOICE_TRANSCRIPT_MESSAGE_PREFIX);
        let history_row_id = is_voice.then_some(persisted_id);
        let created_at = if persona.is_some() || is_voice {
            Some(row.get::<_, String>(8)?)
        } else {
            None
        };
        messages.push(FastHistoryMessage {
            id: format!("{session}-{index}"),
            role,
            content,
            system_notice,
            client_message_id,
            author_user_id,
            persona,
            tool_calls,
            segments,
            thinking,
            history_row_id,
            created_at,
        });
    }
    drop(rows);
    drop(statement);
    let seq = match snapshot.stream {
        Some(stats) => stats.max_log_id,
        None => max_session_log(tx, session)?,
    };
    let response = FastHistoryResponse {
        session_id: session,
        streaming,
        seq,
        last_active_at: active,
        total,
        has_more: start > 0,
        limit,
        messages,
        start: from.map(|_| start),
        end: from.map(|_| end),
    };
    let mut out = BoundedJsonBuf(Vec::with_capacity(
        raw_bytes.saturating_add(512).min(MAX_BYTES),
    ));
    if serde_json::to_writer(&mut out, &response).is_err() {
        // Defer to the slow projected window, which returns a partial page.
        return Ok(None);
    }
    Ok(Some(out.0))
}

fn repair_materialized_history(db: &Connection, session: &str) -> Result<(), Error> {
    if is_projection_fresh(db, session)? {
        return Ok(());
    }
    let has_log: bool = db
        .prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM session_events WHERE session_id=? AND type=?)",
        )?
        .query_row(params![session, EVENT_TYPE], |row| row.get(0))?;
    // Repair logs written before materialization existed; all writes are atomic.
    if has_log {
        project_log(db, session)?;
    }
    Ok(())
}

fn compact_uploads(raw: &[u8]) -> Option<Value> {
    if raw.len() > crate::routes::auth::BODY_LIMIT {
        return None;
    }
    let mut segments: Vec<Value> = serde_json::from_slice(raw).ok()?;
    if segments.len() > 64 {
        return None;
    }
    let mut changed = false;
    for segment in &mut segments {
        if matches!(segment["type"].as_str(), Some("attachment" | "image"))
            && segment["data"].is_string()
        {
            let name = segment["name"]
                .as_str()
                .filter(|s| s.len() <= 512)
                .unwrap_or("upload");
            *segment = json!({"type":"text","text":format!(" [File: {name}. The original is available through chat.attachment.list.]")});
            changed = true;
        }
    }
    changed.then_some(Value::Array(segments))
}

fn display_history_row(
    row: &rusqlite::Row<'_>,
    session: &str,
    index: usize,
    summarize: bool,
    mut compact: Option<Value>,
) -> rusqlite::Result<Value> {
    let role: String = row.get(0)?;
    let persisted_id: String = row.get(5)?;
    let mut value = json!({
        "id": format!("{session}-{index}"),
        "role": role,
        "content": row.get::<_, String>(1)?,
    });
    if role == "system" {
        value["systemNotice"] = json!(true);
    }
    if role == "user" {
        if persisted_id.starts_with("user-") {
            value["clientMessageId"] = json!(persisted_id);
        }
        if let Some(author) = row
            .get::<_, Option<String>>(6)?
            .filter(|author| !author.is_empty())
        {
            value["authorUserId"] = json!(author);
        }
    }
    // Expose only the public ChatPersona snapshot. Imported message rows can
    // contain additional fields that must never appear in the web response.
    if role == "assistant"
        && let Some(raw) = row.get::<_, Option<String>>(9)?
        && let Ok(persona) = serde_json::from_str::<Value>(&raw)
        && ["id", "name", "avatar", "providerId"]
            .iter()
            .all(|key| persona[*key].is_string())
    {
        let mut public = serde_json::Map::new();
        for key in [
            "id",
            "name",
            "avatar",
            "role",
            "providerId",
            "model",
            "sourceThreadId",
            "sourceSessionId",
        ] {
            if let Some(field) = persona.get(key)
                && (field.is_string() || (key == "model" && field.is_null()))
            {
                public.insert(key.to_owned(), field.clone());
            }
        }
        value["persona"] = Value::Object(public);
    }
    for (column, key) in [(2, "toolCalls"), (3, "segments")] {
        if column == 3
            && let Some(segments) = compact.take()
        {
            value[key] = segments;
            continue;
        }
        if let Some(raw) = row.get::<_, Option<String>>(column)?
            && let Ok(data) = serde_json::from_str::<Value>(&raw)
        {
            value[key] = data;
        }
    }
    if let Some(thinking) = row
        .get::<_, Option<String>>(4)?
        .filter(|text| !text.is_empty())
    {
        value["thinking"] = json!(thinking);
    }
    if persisted_id.starts_with(VOICE_TRANSCRIPT_MESSAGE_PREFIX) {
        value["historyRowId"] = json!(persisted_id);
    }
    if value.get("persona").is_some() || persisted_id.starts_with(VOICE_TRANSCRIPT_MESSAGE_PREFIX) {
        value["createdAt"] = json!(row.get::<_, String>(8)?);
    }
    if summarize
        && role == "assistant"
        && let Some(calls) = value["toolCalls"].as_array_mut()
    {
        let mut deferred = false;
        for call in calls {
            deferred |= summarize_tool_call(call);
        }
        if deferred {
            value["historyRowId"] = json!(persisted_id);
        }
    }
    Ok(value)
}

pub(crate) async fn project_prompt_index(
    auth: AuthState,
    reader: String,
    session: String,
) -> Result<Option<Value>, Error> {
    auth.with_database(move |db| {
        let tx = db.unchecked_transaction()?;
        if tx
            .query_row(HISTORY_ACCESS, params![session, reader, true], |_| Ok(()))
            .optional()?
            .is_none()
        {
            return Ok(None);
        }
        repair_materialized_history(&tx, &session)?;
        let mut stmt = tx.prepare(
            "WITH ranked AS (
                SELECT id, role, row_number() OVER (ORDER BY created_at,id) - 1 AS position
                FROM messages WHERE session_id=? AND role<>'tool'
             )
             SELECT ranked.id, position, substr(messages.content,1,321)
             FROM ranked JOIN messages ON messages.id=ranked.id
             WHERE ranked.role='user' ORDER BY position",
        )?;
        let prompts = stmt
            .query_map([&session], |row| {
                let row_id: String = row.get(0)?;
                let index: i64 = row.get(1)?;
                let preview: String = row.get(2)?;
                let mut value = json!({
                    "id": format!("{session}-{index}"),
                    "index": index,
                    "preview": preview,
                });
                if row_id.starts_with("user-") {
                    value["clientMessageId"] = json!(row_id);
                }
                Ok(value)
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        drop(stmt);
        tx.commit()?;
        Ok(Some(json!({"prompts": prompts})))
    })
    .await
}

/// Aggregated per-session token/timing metrics for `?view=metrics`, mirroring
/// the TypeScript gateway's `persistedSessionMetrics` aggregation.
pub(crate) async fn project_session_metrics(
    auth: AuthState,
    reader: String,
    session: String,
) -> Result<Option<Value>, Error> {
    auth.with_read_database(move |db| {
        let access: Option<(String, bool)> = db
            .prepare_cached(HISTORY_ACCESS)?
            .query_row(params![session, reader, true], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .optional()?;
        let Some((_, is_owner)) = access else {
            return Ok(None);
        };
        let zero = || {
            json!({"metrics": {"completionTokens": 0, "promptTokens": 0, "totalDurationMs": 0, "tokensPerSecond": Value::Null, "textWritten": 0, "assistantTurns": 0, "tokenUsageEstimated": false}})
        };
        if !is_owner {
            return Ok(Some(zero()));
        }
        let mut stmt = db.prepare(
            "SELECT coalesce(length(content),0), coalesce(length(thinking),0), \
             CASE WHEN context_flow IS NOT NULL AND json_valid(context_flow) THEN json_extract(context_flow,'$.usageSummary') ELSE NULL END, \
             CASE WHEN context_flow IS NOT NULL AND json_valid(context_flow) AND json_extract(context_flow,'$.usageSummary') IS NULL \
                  THEN (SELECT json_group_array(json_extract(value,'$.metrics')) FROM json_each(context_flow,'$.rounds') WHERE json_extract(value,'$.metrics') IS NOT NULL) ELSE NULL END \
             FROM messages WHERE session_id=? AND role='assistant'",
        )?;
        let rows = stmt
            .query_map([&session], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, Option<String>>(3)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        drop(stmt);
        let finite = |entry: &Value, key: &str| {
            entry
                .get(key)
                .and_then(Value::as_f64)
                .filter(|value| value.is_finite())
                .unwrap_or(0.0)
        };
        let (mut completion_tokens, mut prompt_tokens, mut total_duration_ms) = (0.0, 0.0, 0.0);
        let (mut text_written, mut assistant_turns) = (0i64, 0i64);
        let mut token_usage_estimated = false;
        let (mut speed_completion, mut speed_duration_ms) = (0.0, 0.0);
        let (mut implied_tokens, mut implied_seconds) = (0.0, 0.0);
        let mut fallback_rates: Vec<f64> = Vec::new();
        for (content_len, thinking_len, summary_json, rounds_json) in rows {
            if content_len > 0 || thinking_len > 0 {
                assistant_turns += 1;
                text_written += content_len + thinking_len;
            }
            let mut entries: Vec<Value> = Vec::new();
            if let Some(summary) = summary_json
                && let Ok(parsed) = serde_json::from_str::<Value>(&summary)
                && parsed.is_object()
            {
                entries.push(parsed);
            } else if let Some(rounds) = rounds_json
                && let Ok(parsed) = serde_json::from_str::<Value>(&rounds)
                && let Some(array) = parsed.as_array()
            {
                entries.extend(
                    array
                        .iter()
                        .filter(|entry| entry.is_object())
                        .cloned(),
                );
            }
            for entry in &entries {
                if entry.get("tokenUsageEstimated") == Some(&Value::Bool(true)) {
                    token_usage_estimated = true;
                }
                let duration_ms = finite(entry, "durationMs");
                let prompt = finite(entry, "promptTokens");
                let completion = finite(entry, "completionTokens");
                let reported_rate = finite(entry, "tokensPerSecond");
                if duration_ms > 0.0 {
                    total_duration_ms += duration_ms;
                }
                if prompt > 0.0 {
                    prompt_tokens += prompt;
                }
                if completion > 0.0 {
                    completion_tokens += completion;
                }
                if duration_ms > 0.0 && completion > 0.0 {
                    speed_completion += completion;
                    speed_duration_ms += duration_ms;
                } else if reported_rate > 0.0 && completion > 0.0 {
                    implied_tokens += completion;
                    implied_seconds += completion / reported_rate;
                } else if reported_rate > 0.0 {
                    fallback_rates.push(reported_rate);
                }
            }
        }
        let tokens_per_second = if speed_duration_ms > 0.0 && speed_completion > 0.0 {
            Some(speed_completion / (speed_duration_ms / 1000.0))
        } else if implied_seconds > 0.0 && implied_tokens > 0.0 {
            Some(implied_tokens / implied_seconds)
        } else if !fallback_rates.is_empty() {
            Some(fallback_rates.iter().sum::<f64>() / fallback_rates.len() as f64)
        } else {
            None
        };
        Ok(Some(json!({"metrics": {
            "completionTokens": completion_tokens,
            "promptTokens": prompt_tokens,
            "totalDurationMs": total_duration_ms,
            "tokensPerSecond": tokens_per_second,
            "textWritten": text_written,
            "assistantTurns": assistant_turns,
            "tokenUsageEstimated": token_usage_estimated,
        }})))
    })
    .await
}

struct BoundedJsonBuf(Vec<u8>);
impl std::io::Write for BoundedJsonBuf {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if bytes.len() > MAX_BYTES.saturating_sub(self.0.len()) {
            return Err(std::io::Error::other("message byte budget exceeded"));
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

struct JsonBudget(usize);
impl std::io::Write for JsonBudget {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if bytes.len() > MAX_BYTES.saturating_sub(self.0) {
            return Err(std::io::Error::other("message byte budget exceeded"));
        }
        self.0 += bytes.len();
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        db,
        providers::openai_stream::{OpenAiFunction, OpenAiToolCall},
        runtime::{chat_store::SqliteTurnStore, chat_turn::TurnPersistence},
        security::consent_executor::ToolResult,
    };
    fn setup() -> (AuthState, SqliteTurnStore) {
        let db = db::open_database(std::path::Path::new(":memory:")).unwrap();
        db::migrate_database(&db).unwrap();
        db.execute("INSERT INTO sessions(id,user_id,created_at,last_active_at,status) VALUES('s','u','2026-10-21T00:00:00Z','2026-10-21T00:00:00Z','active')",[]).unwrap();
        let auth = AuthState::new(db, "fixture-secret".into()).unwrap();
        let store = SqliteTurnStore::new(auth.clone(), "u".into(), "s".into()).unwrap();
        (auth, store)
    }
    async fn page(auth: &AuthState, limit: usize, before: Option<&str>) -> Value {
        project_messages(
            auth.clone(),
            "u".into(),
            "s".into(),
            Some(limit),
            before.map(String::from),
        )
        .await
        .unwrap()
    }
    #[tokio::test]
    async fn appending_preserves_history_checkpoint_until_a_covered_message_changes() {
        const SUMMARY: &str = "[conversation-summary]\nFirst request\n[/conversation-summary]";
        let (auth, store) = setup();
        for content in ["First request", "Retained request", "Source request"] {
            store
                .append(TurnEvent::User {
                    content: content.into(),
                })
                .await
                .unwrap();
        }
        auth.with_database(|db| {
            db.execute(
                "INSERT INTO users (id,username,password_hash,created_at,updated_at)
                 VALUES ('u','owner','unused','1','1')",
                [],
            )?;
            db.execute(
                "INSERT INTO chat_history_checkpoints (session_id,user_id,first_retained_id,source_prompt_id,summary)
                 VALUES ('s','u',(SELECT id FROM messages WHERE session_id='s' AND content='Retained request'),
                                 (SELECT id FROM messages WHERE session_id='s' AND content='Source request'),?1)",
                [SUMMARY],
            )?;
            Ok(())
        }).await.unwrap();
        store
            .append(TurnEvent::Assistant {
                content: "An answer".into(),
                thinking: String::new(),
                tool_calls: vec![],
            })
            .await
            .unwrap();
        store
            .append(TurnEvent::User {
                content: "A follow-up".into(),
            })
            .await
            .unwrap();
        let saved_summary = || {
            auth.with_database(|db| {
                Ok(db
                    .query_row(
                        "SELECT summary FROM chat_history_checkpoints WHERE session_id='s'",
                        [],
                        |row| row.get::<_, String>(0),
                    )
                    .optional()?)
            })
        };
        assert_eq!(saved_summary().await.unwrap().as_deref(), Some(SUMMARY));
        assert_eq!(
            page(&auth, 10, None).await["messages"]
                .as_array()
                .unwrap()
                .len(),
            5
        );

        auth.with_database(|db| {
            let tx = db.unchecked_transaction()?;
            let changed = tx.execute(
                "UPDATE session_events SET payload=json_set(payload,'$.event.content','Edited first request')
                 WHERE session_id='s' AND type=?1 AND json_extract(payload,'$.event.content')='First request'",
                [EVENT_TYPE],
            )?;
            assert_eq!(changed, 1);
            project_log(&tx, "s")?;
            tx.commit()?;
            Ok(())
        }).await.unwrap();
        assert!(saved_summary().await.unwrap().is_none());
        let visible = page(&auth, 10, None).await;
        assert_eq!(visible["messages"][0]["content"], "Edited first request");
    }

    fn test_terminal_snapshot(execution: &str) -> ExecutionSnapshot {
        ExecutionSnapshot {
            terminal_id: "t".into(),
            execution_id: execution.into(),
            status: "completed".into(),
            output: "fixture output".into(),
            exit_code: Some(0.0),
            duration_ms: 1000.0,
        }
    }

    async fn checked_stream_stats(auth: &AuthState) -> StreamStats {
        auth.with_database(|db| {
            let (cached, _) = read_fresh_stream_stats(db, "s")?.expect("statistics are current");
            assert_eq!(cached, recompute_stream_stats(db, "s")?);
            Ok(cached)
        })
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn rebuilding_preserves_early_terminal_notices_after_many_commands() {
        let (auth, store) = setup();
        auth.with_database(|db| {
            db.execute(
                "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<513)
                 INSERT INTO session_events(session_id,log_id,type,payload,created_at)
                 SELECT 's',i,?1,json_object('content',printf('command %d',i),'inline',0),i FROM n",
                [TERMINAL_RECEIPT_EVENT],
            )?;
            Ok(())
        })
        .await
        .unwrap();
        store
            .append(TurnEvent::User {
                content: "later".into(),
            })
            .await
            .unwrap();
        let oldest = page(&auth, 1, Some("1")).await;
        assert_eq!(oldest["total"], 514);
        assert_eq!(oldest["messages"][0]["content"], "command 1");
        assert_eq!(
            page(&auth, 1, None).await["messages"][0]["content"],
            "later"
        );
        auth.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn chat_window_repairs_stale_and_missing_stream_stats_once() {
        let (auth, store) = setup();
        auth.with_database(|db| {
            db.execute(
                "INSERT INTO users (id,username,password_hash,created_at,updated_at)
                 VALUES ('u','owner','unused','1','1')",
                [],
            )?;
            db.execute(
                "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<8192)
                 INSERT INTO session_events(session_id,log_id,type,payload,created_at)
                 SELECT 's',i,?1,?2,i FROM n",
                params![
                    STREAM_EVENT_TYPE,
                    json!({"type":"token","content":"old"}).to_string()
                ],
            )?;
            Ok(())
        })
        .await
        .unwrap();
        for i in 1..=6 {
            store
                .append(TurnEvent::User {
                    content: format!("message {i}"),
                })
                .await
                .unwrap();
        }
        let expected = page(&auth, 5, None).await;
        assert_eq!(expected["messages"].as_array().unwrap().len(), 5);
        let stats = checked_stream_stats(&auth).await;
        // Each user append also records one request frame.
        assert_eq!(stats.stream_count, 8192 + 6);
        auth.with_database(|db| {
            db.execute("UPDATE rust_chat_stream_stats SET max_log_id=max_log_id-1,stream_count=0 WHERE session_id='s'", [])?;
            Ok(())
        }).await.unwrap();
        assert!(
            project_messages_for_reader(
                auth.clone(),
                "other".into(),
                "s".into(),
                Some(5),
                None,
                false,
                None,
            )
            .await
            .unwrap()
            .is_none()
        );
        auth.with_database(|db| {
            assert!(read_fresh_stream_stats(db, "s")?.is_none());
            Ok(())
        })
        .await
        .unwrap();
        let http_page = || {
            project_message_window_for_http(
                auth.clone(),
                "u".into(),
                "s".into(),
                MessageWindow {
                    limit: Some(5),
                    ..Default::default()
                },
                false,
                None,
                None,
            )
        };
        let HttpWindowResult::Ready { value, .. } = http_page().await.unwrap() else {
            panic!("expected repair");
        };
        assert_eq!(value, expected);
        assert_eq!(checked_stream_stats(&auth).await, stats);
        let HttpWindowResult::ReadyBytes { bytes } = http_page().await.unwrap() else {
            panic!("expected direct serialization after repair");
        };
        assert_eq!(serde_json::from_slice::<Value>(&bytes).unwrap(), expected);
        auth.with_database(|db| {
            db.execute(
                "DELETE FROM rust_chat_stream_stats WHERE session_id='s'",
                [],
            )?;
            Ok(())
        })
        .await
        .unwrap();
        assert_eq!(page(&auth, 5, None).await, expected);
        assert_eq!(checked_stream_stats(&auth).await, stats);
        auth.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn stream_stats_repair_rechecks_cursor_and_rejects_bad_frames() {
        let (auth, store) = setup();
        store
            .append(TurnEvent::User {
                content: "Start".into(),
            })
            .await
            .unwrap();
        auth.with_database(|db| {
            let insert = |payload: Value| {
                db.execute(
                    "INSERT INTO session_events(session_id,log_id,type,payload,created_at) VALUES('s',?1,?2,?3,1)",
                    params![max_session_log(db, "s")? + 1, STREAM_EVENT_TYPE, payload.to_string()],
                )
            };
            insert(json!({"type":"token","content":"discarded","providerAttemptId":"a"}))?;
            let WindowRead::Repair(Some(before)) = check_window(db, "s", true)? else {
                panic!("expected stale stream");
            };
            insert(json!({"type":"content_rollback","providerAttemptId":"a"}))?;
            insert(json!({"type":"token","content":"kept"}))?;
            let tx = db.unchecked_transaction()?;
            let after = repair_window(&tx, "s", true, Some(before))?.stream.unwrap();
            assert!(after.has_rollback);
            assert_eq!(after.stream_count, before.stream_count + 2);
            tx.commit()?;
            Ok(())
        }).await.unwrap();
        let result = page(&auth, 5, None).await;
        assert_eq!(result["messages"][1]["content"], "kept");
        checked_stream_stats(&auth).await;
        for bad in [
            json!({"missing":"type"}),
            json!({"type":"token","content":"x".repeat(MAX_STREAM_EVENT_BYTES)}),
        ] {
            auth.with_database(move |db| {
                db.execute(
                    "INSERT OR REPLACE INTO session_events(session_id,log_id,type,payload,created_at) VALUES('s',99,?1,?2,1)",
                    params![STREAM_EVENT_TYPE, bad.to_string()],
                )?;
                Ok(())
            }).await.unwrap();
            assert!(
                project_messages(auth.clone(), "u".into(), "s".into(), Some(5), None)
                    .await
                    .is_err()
            );
            auth.with_database(|db| {
                assert!(read_fresh_stream_stats(db, "s")?.is_none());
                Ok(())
            })
            .await
            .unwrap();
        }
        auth.shutdown().await.unwrap();
    }

    #[test]
    fn saved_wait_result_requires_an_active_owner_and_conclusive_settlement() {
        let db = Connection::open_in_memory().unwrap();
        db::migrate_database(&db).unwrap();
        db.execute_batch(
            "INSERT INTO sessions(id,user_id,created_at,last_active_at,status)
            VALUES('chat','u','now','now','active'),('other','u','now','now','active');",
        )
        .unwrap();
        let read = || saved_wait_result(&db, "u", "chat", "term", "exec").unwrap();
        assert!(read().is_none());
        db.execute_batch(TERMINAL_OUTPUT_SCHEMA).unwrap();
        db.execute_batch("INSERT INTO rust_chat_terminal_outputs
            (session_id,owner_id,log_id,terminal_id,execution_id,status,output,exit_code,duration_ms)
            VALUES('chat','u',1,'term','exec','completed',CAST('private' AS BLOB),0,100);").unwrap();
        for (owner, session, terminal, execution) in [
            ("other", "chat", "term", "exec"),
            ("u", "other", "term", "exec"),
            ("u", "chat", "different", "exec"),
            ("u", "chat", "term", "different"),
        ] {
            assert!(
                saved_wait_result(&db, owner, session, terminal, execution)
                    .unwrap()
                    .is_none()
            );
        }
        let receipt = read().unwrap();
        assert!(receipt.content.contains("completed (exit 0)"));
        assert!(!receipt.content.contains("private"));
        for (status, code, expected) in [
            ("failed", Some(7.0), Some("failed (exit 7)")),
            ("timed_out", None, Some("timed out")),
            ("running", None, None),
            ("cancelled", None, None),
            ("failed", None, None),
            ("completed", Some(f64::INFINITY), None),
            ("unknown", Some(0.0), None),
        ] {
            db.execute(
                "UPDATE rust_chat_terminal_outputs SET status=?1,exit_code=?2",
                params![status, code],
            )
            .unwrap();
            match expected {
                Some(text) => assert!(read().unwrap().content.contains(text)),
                None => assert!(read().is_none()),
            }
        }
        db.execute_batch(
            "UPDATE rust_chat_terminal_outputs SET status='completed',exit_code=0;
            UPDATE sessions SET status='archived' WHERE id='chat';",
        )
        .unwrap();
        assert!(read().is_none());
        db.execute_batch("UPDATE sessions SET status='active',user_id='new' WHERE id='chat';")
            .unwrap();
        assert!(read().is_none());
        assert!(
            saved_wait_result(&db, "new", "chat", "term", "exec")
                .unwrap()
                .is_none()
        );
        db.execute_batch(
            "UPDATE sessions SET user_id='u'; DELETE FROM rust_chat_terminal_outputs;",
        )
        .unwrap();
        assert!(read().is_none());
    }

    #[tokio::test]
    async fn terminal_receipt_survives_projection_without_entering_model_history() {
        let (auth, store) = setup();
        store
            .append(TurnEvent::User {
                content: "Check the build".into(),
            })
            .await
            .unwrap();
        let receipt = "Background terminal result · finished · terminal t, execution e.";
        store
            .append_stream_event(json!({"type":"context_usage"}))
            .await
            .unwrap();
        let before = checked_stream_stats(&auth).await;
        let write_receipt = |owner: &str, execution: &str| {
            let owner = owner.to_owned();
            let snapshot = test_terminal_snapshot(execution);
            let auth = &auth;
            async move {
                record_terminal_receipt(
                    auth,
                    EventBus::new(),
                    owner,
                    "s".into(),
                    &snapshot,
                    receipt.into(),
                )
                .await
            }
        };
        assert!(matches!(
            write_receipt("other", "e").await.unwrap(),
            ReceiptWrite::Ignored
        ));
        assert!(matches!(
            write_receipt("u", "e").await.unwrap(),
            ReceiptWrite::Recorded {
                inline: None,
                has_saved_loop: false
            }
        ));
        assert!(matches!(
            write_receipt("u", "e").await.unwrap(),
            ReceiptWrite::Ignored
        ));
        assert_eq!(
            checked_stream_stats(&auth).await,
            StreamStats {
                max_log_id: before.max_log_id + 1,
                ..before
            }
        );
        store
            .append(TurnEvent::User {
                content: "Continue".into(),
            })
            .await
            .unwrap();
        let history = store.load().await.unwrap();
        assert_eq!(history.len(), 2);
        assert!(
            history
                .iter()
                .all(|message| matches!(message, TurnEvent::User { .. }))
        );
        let page = page(&auth, 10, None).await;
        let messages = page["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 3, "{page}");
        assert_eq!(messages[1]["role"], "system");
        assert_eq!(messages[1]["systemNotice"], true);
        assert_eq!(messages[1]["content"], receipt);
        auth.with_database(move |db| {
            let references = recent_terminal_receipts(db, "s")?;
            assert_eq!(references.len(), 1);
            let reference = &references[0];
            assert_eq!(reference.content, receipt);
            assert_eq!(reference.terminal_id, "t");
            assert_eq!(reference.execution_id, "e");
            assert!(recent_terminal_receipts(db, "other")?.is_empty());
            db.execute("UPDATE sessions SET status='archived' WHERE id='s'", [])?;
            Ok(())
        })
        .await
        .unwrap();
        assert!(matches!(
            write_receipt("u", "new").await.unwrap(),
            ReceiptWrite::Ignored
        ));
        auth.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn historical_stream_frames_stay_with_their_hidden_turn() {
        let (auth, store) = setup();
        store
            .append(TurnEvent::User {
                content: "Start".into(),
            })
            .await
            .unwrap();
        store
            .append(TurnEvent::Assistant {
                content: "First reply".into(),
                thinking: String::new(),
                tool_calls: vec![],
            })
            .await
            .unwrap();
        for (notice, text) in [
            (None, "First continuation"),
            (Some("Continuing"), "Second continuation"),
        ] {
            store
                .append(TurnEvent::SyntheticUser {
                    content: "Private notification".into(),
                    notice: notice.map(String::from),
                })
                .await
                .unwrap();
            store
                .append_stream_event(json!({"type":"token","content":text}))
                .await
                .unwrap();
        }
        store
            .append(TurnEvent::User {
                content: "Next".into(),
            })
            .await
            .unwrap();
        let result = page(&auth, 10, None).await;
        let messages = result["messages"].as_array().unwrap();
        let projected: Vec<_> = messages
            .iter()
            .map(|message| {
                (
                    message["role"].as_str().unwrap(),
                    message["content"].as_str().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            projected,
            [
                ("user", "Start"),
                ("assistant", "First reply"),
                ("assistant", "First continuation"),
                ("system", "Continuing"),
                ("assistant", "Second continuation"),
                ("user", "Next"),
            ]
        );
        assert_eq!(messages[3]["systemNotice"], true);
        auth.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn inline_terminal_receipt_commits_before_fanout_and_survives_reconnect() {
        let (auth, store) = setup();
        let bus = EventBus::new();
        let store = store.with_events(bus.clone()).with_turn();
        store
            .append(TurnEvent::User {
                content: "Check the build".into(),
            })
            .await
            .unwrap();
        let before = checked_stream_stats(&auth).await;
        let (mut live, _) = bus.subscribe("s", "u").unwrap();
        let receipt = "Background terminal result · finished · terminal t, execution e.";
        let result = record_terminal_receipt(
            &auth,
            bus,
            "u".into(),
            "s".into(),
            &test_terminal_snapshot("e"),
            receipt.into(),
        )
        .await
        .unwrap();
        assert!(
            matches!(result, ReceiptWrite::Recorded { inline: Some((turn_id, _)), .. }
                if Some(turn_id.as_str()) == store.turn_id())
        );
        let super::super::chat_events::Message::Durable(frame) = live.try_recv().unwrap() else {
            panic!("expected a durable terminal notice");
        };
        let after = checked_stream_stats(&auth).await;
        assert_eq!(after.max_log_id, before.max_log_id + 2);
        assert_eq!(after.stream_count, before.stream_count + 1);
        assert_eq!(after.last_special_stream_log_id, frame.log_id);
        let notice = json!({"type":"terminal_notice","content":receipt});
        assert_eq!(serde_json::from_str::<Value>(&frame.data).unwrap(), notice);
        let live_page = page(&auth, 10, None).await;
        assert_eq!(live_page["seq"], frame.log_id);
        assert_eq!(live_page["total"], 2);
        assert_eq!(live_page["messages"][1]["role"], "assistant");
        assert_eq!(live_page["messages"][1]["segments"], json!([notice]));
        store
            .append(TurnEvent::Assistant {
                content: "Build checked".into(),
                thinking: String::new(),
                tool_calls: vec![],
            })
            .await
            .unwrap();
        store
            .append_stream_terminal(json!({"type":"done"}))
            .await
            .unwrap();
        let after = page(&auth, 10, None).await;
        assert_eq!(after["total"], 2);
        assert_eq!(after["messages"][1]["content"], "Build checked");
        assert_eq!(
            after["messages"][1]["segments"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|segment| **segment == notice)
                .count(),
            1
        );
        assert_eq!(store.load().await.unwrap().len(), 2);
        auth.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn native_events_materialize_compatible_rows_and_rebuild_idempotently() {
        let (auth, store) = setup();
        let call = OpenAiToolCall {
            id: "call".into(),
            kind: "function".into(),
            function: OpenAiFunction {
                name: "file_read".into(),
                arguments: r#"{"path":"owned"}"#.into(),
            },
        };
        for event in [
            TurnEvent::User {
                content: "Check".into(),
            },
            TurnEvent::Assistant {
                content: "Before".into(),
                thinking: "Think".into(),
                tool_calls: vec![call],
            },
            TurnEvent::Tool {
                tool_call_id: "call".into(),
                name: "file.read".into(),
                result: ToolResult {
                    ok: true,
                    message: "checked".into(),
                    data: Some(json!({"result":42})),
                },
            },
            TurnEvent::Assistant {
                content: "After".into(),
                thinking: String::new(),
                tool_calls: vec![],
            },
        ] {
            store.append(event).await.unwrap();
        }
        let result = page(&auth, 50, None).await;
        assert_eq!(result["total"], 2);
        assert_eq!(result["messages"][0]["role"], "user");
        let assistant = &result["messages"][1];
        assert_eq!(assistant["content"], "BeforeAfter");
        assert_eq!(assistant["thinking"], "Think");
        assert_eq!(assistant["toolCalls"][0]["status"], "success");
        assert_eq!(assistant["toolCalls"][0]["tool"], "file.read");
        assert_eq!(assistant["toolCalls"][0]["data"]["result"], 42);
        assert_eq!(
            assistant["segments"][2],
            json!({"type":"toolGroup","callIds":["call"]})
        );
        assert_eq!(page(&auth, 50, None).await, result);
        let rows = auth
            .with_database(|db| {
                Ok(db.query_row(
                    "SELECT count(*) FROM messages WHERE session_id='s'",
                    [],
                    |row| row.get::<_, i64>(0),
                )?)
            })
            .await
            .unwrap();
        assert_eq!(rows, 2);
        auth.shutdown().await.unwrap();
    }
    #[tokio::test]
    async fn equal_clock_rows_keep_user_assistant_order_and_visible_pagination() {
        let (auth, _) = setup();
        auth.with_database(|db|{
            for (log,event) in [TurnEvent::User{content:"one".into()},TurnEvent::Assistant{content:"answer1".into(),thinking:String::new(),tool_calls:vec![]},TurnEvent::User{content:"two".into()},TurnEvent::Assistant{content:"answer2".into(),thinking:String::new(),tool_calls:vec![]}].into_iter().enumerate(){
                db.execute("INSERT INTO session_events(session_id,log_id,type,payload,created_at) VALUES('s',?,'rust.chat.message',?,0)",params![log as i64+1,json!({"version":1,"event":event}).to_string()])?;
            }Ok(())
        }).await.unwrap();
        let latest = page(&auth, 2, None).await;
        assert_eq!(latest["messages"][0]["id"], "s-2");
        assert_eq!(latest["messages"][0]["role"], "user");
        assert_eq!(latest["messages"][1]["role"], "assistant");
        assert_eq!(latest["hasMore"], true);
        let previous = page(&auth, 2, Some("2")).await;
        assert_eq!(previous["messages"][0]["content"], "one");
        assert_eq!(previous["messages"][1]["content"], "answer1");
        assert_eq!(previous["hasMore"], false);
        assert_eq!(page(&auth, 2, Some("0")).await["messages"], json!([]));
        auth.shutdown().await.unwrap();
    }
    #[tokio::test]
    async fn legacy_user_client_ids_survive_pagination_without_exposing_other_ids() {
        let (auth, _) = setup();
        auth.with_database(|db| {
            for (id, role, stamp) in [
                ("user-abc12345", "user", "2026-01-01"),
                ("user-assistant", "assistant", "2026-01-02"),
                ("ordinary", "user", "2026-01-03"),
            ] {
                db.execute("INSERT INTO messages(id,session_id,role,content,created_at) VALUES(?,'s',?,'text',?)", params![id, role, stamp])?;
            }
            Ok(())
        }).await.unwrap();
        let first = page(&auth, 1, Some("1")).await;
        assert_eq!(first["messages"][0]["id"], "s-0");
        assert_eq!(first["messages"][0]["clientMessageId"], "user-abc12345");
        let latest = page(&auth, 2, None).await;
        assert!(latest["messages"][0].get("clientMessageId").is_none());
        assert!(latest["messages"][1].get("clientMessageId").is_none());
        assert!(
            project_messages(auth.clone(), "other".into(), "s".into(), None, None)
                .await
                .is_err()
        );
        auth.shutdown().await.unwrap();
    }
    #[tokio::test]
    async fn foreign_history_is_readable_but_never_silently_omitted_from_model_context() {
        let (auth, store) = setup();
        auth.with_database(|db|{db.execute("INSERT INTO messages(id,session_id,role,content,created_at) VALUES('user-abcdefgh','s','user','old context','2026-10-21T00:00:00Z')",[])?;Ok(())}).await.unwrap();
        assert_eq!(
            page(&auth, 10, None).await["messages"][0]["content"],
            "old context"
        );
        assert_eq!(
            page(&auth, 10, None).await["messages"][0]["clientMessageId"],
            "user-abcdefgh"
        );
        assert!(store.load().await.is_err());
        assert!(
            store
                .append(TurnEvent::User {
                    content: "new".into()
                })
                .await
                .is_err()
        );
        assert_eq!(page(&auth, 10, None).await["total"], 1);
        auth.shutdown().await.unwrap();
    }
    #[tokio::test]
    async fn projection_failure_rolls_back_event_and_activity_changes() {
        let (auth, store) = setup();
        assert!(
            store
                .append(TurnEvent::Tool {
                    tool_call_id: "orphan".into(),
                    name: "file.read".into(),
                    result: ToolResult::message(true, "must not persist")
                })
                .await
                .is_err()
        );
        assert!(store.load().await.unwrap().is_empty());
        assert_eq!(page(&auth, 10, None).await["total"], 0);
        let activity = auth
            .with_database(|db| {
                Ok(db.query_row(
                    "SELECT last_active_at FROM sessions WHERE id='s'",
                    [],
                    |row| row.get::<_, String>(0),
                )?)
            })
            .await
            .unwrap();
        assert_eq!(activity, "2026-10-21T00:00:00Z");
        auth.shutdown().await.unwrap();
    }
    #[tokio::test]
    async fn snapshot_includes_partial_frames_at_its_cursor_and_terminal_state() {
        let (auth, store) = setup();
        store
            .append(TurnEvent::User {
                content: "hello".into(),
            })
            .await
            .unwrap();
        store
            .append_stream_event(json!({"type":"thinking","content":"reason"}))
            .await
            .unwrap();
        store
            .append_stream_event(json!({"type":"token","content":"partial"}))
            .await
            .unwrap();
        let snapshot = page(&auth, 10, None).await;
        // An unfinished durable request alone cannot establish live authority.
        assert_eq!(snapshot["streaming"], false);
        assert_eq!(snapshot["messages"][1]["content"], "partial");
        assert_eq!(snapshot["messages"][1]["thinking"], "reason");
        assert_eq!(snapshot["seq"], 4);
        store
            .append(TurnEvent::Assistant {
                content: "partial".into(),
                thinking: "reason".into(),
                tool_calls: vec![],
            })
            .await
            .unwrap();
        store
            .append_stream_terminal(json!({"type":"done"}))
            .await
            .unwrap();
        let snapshot = page(&auth, 10, None).await;
        assert_eq!(snapshot["streaming"], false);
        assert_eq!(snapshot["messages"][1]["content"], "partial");
        assert_eq!(snapshot["seq"], 6);
        auth.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn snapshot_includes_empty_assistant_before_first_token_of_live_turn() {
        let (auth, store) = setup();
        let store = store.with_turn();
        store
            .append(TurnEvent::User {
                content: "hello".into(),
            })
            .await
            .unwrap();
        // The turn has started (its `request` frame is durable) but the
        // provider has not emitted anything yet. The snapshot must still carry
        // the empty assistant bubble the client renders its typing indicator
        // on, matching the TypeScript gateway's streaming accumulator.
        let snapshot = page(&auth, 10, None).await;
        assert_eq!(snapshot["total"], 2);
        assert_eq!(snapshot["messages"][1]["role"], "assistant");
        assert_eq!(snapshot["messages"][1]["content"], "");
        store
            .append(TurnEvent::Assistant {
                content: "answer".into(),
                thinking: String::new(),
                tool_calls: vec![],
            })
            .await
            .unwrap();
        store
            .append_stream_terminal(json!({"type":"done"}))
            .await
            .unwrap();
        let snapshot = page(&auth, 10, None).await;
        assert_eq!(snapshot["total"], 2);
        assert_eq!(snapshot["messages"][1]["content"], "answer");
        auth.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn restart_interruption_survives_later_turn_and_pagination() {
        let (auth, store) = setup();
        let first = store.with_turn();
        first
            .append(TurnEvent::User {
                content: "first".into(),
            })
            .await
            .unwrap();
        first
            .append_stream_event(json!({"type":"token","content":"partial"}))
            .await
            .unwrap();
        super::super::chat_store::reconcile_startup_owned(
            &auth,
            std::sync::Arc::new(
                std::fs::File::open(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml")).unwrap(),
            ),
        )
        .await
        .unwrap();
        let snapshot = page(&auth, 10, None).await;
        assert_eq!(snapshot["messages"][1]["content"], "partial");
        assert_eq!(
            snapshot["messages"][1]["segments"],
            json!([{"type":"text","content":"partial"},{"type":"error","content":"Chat turn interrupted by gateway restart"}])
        );
        let seq = snapshot["seq"].as_i64().unwrap();
        let next = SqliteTurnStore::new(auth.clone(), "u".into(), "s".into())
            .unwrap()
            .with_turn();
        next.append(TurnEvent::User {
            content: "second".into(),
        })
        .await
        .unwrap();
        next.append_stream_terminal(json!({"type":"error","message":"ordinary failure"}))
            .await
            .unwrap();
        let latest = page(&auth, 2, None).await;
        assert!(latest["seq"].as_i64().unwrap() > seq);
        assert_eq!(latest["total"], 4);
        assert_eq!(latest["messages"][0]["content"], "second");
        assert_eq!(latest["messages"][1]["content"], "");
        assert_eq!(
            latest["messages"][1]["segments"],
            json!([{"type":"error","content":"ordinary failure"}])
        );
        let previous = page(&auth, 2, Some("2")).await;
        assert_eq!(previous["messages"][0]["content"], "first");
        assert_eq!(
            previous["messages"][1]["segments"],
            snapshot["messages"][1]["segments"]
        );
        assert_eq!(previous["seq"], latest["seq"]);
        assert_eq!(page(&auth, 2, Some("0")).await["messages"], json!([]));
        assert_eq!(page(&auth, 2, None).await, latest);
        auth.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn terminal_error_follows_durable_response_and_deduplicates_existing_segment() {
        let (auth, store) = setup();
        store
            .append(TurnEvent::User {
                content: "hello".into(),
            })
            .await
            .unwrap();
        store
            .append(TurnEvent::Assistant {
                content: "answer".into(),
                thinking: String::new(),
                tool_calls: vec![],
            })
            .await
            .unwrap();
        store
            .append_stream_terminal(json!({"type":"error","message":"failed"}))
            .await
            .unwrap();
        let snapshot = page(&auth, 10, None).await;
        assert_eq!(snapshot["messages"][1]["content"], "answer");
        assert_eq!(
            snapshot["messages"][1]["segments"],
            json!([{"type":"text","content":"answer"},{"type":"error","content":"failed"}])
        );
        auth.shutdown().await.unwrap();

        let (auth, _) = setup();
        auth.with_database(|db| {
            db.execute("INSERT INTO messages(id,session_id,role,content,segments,created_at) VALUES('legacy','s','assistant','','[{\"type\":\"error\",\"content\":\"failed\"}]','2026-10-21T00:00:00Z')", [])?;
            db.execute("INSERT INTO session_events(session_id,log_id,type,payload,created_at) VALUES('s',1,'rust.chat.stream',?,0)", [json!({"type":"error","message":"failed"}).to_string()])?;
            Ok(())
        }).await.unwrap();
        assert_eq!(
            page(&auth, 10, None).await["messages"][0]["segments"],
            json!([{"type":"error","content":"failed"}])
        );
        auth.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn newer_typescript_turn_does_not_inherit_a_rust_failure() {
        let (auth, store) = setup();
        auth.with_database(|db| {
            db.execute(
                "INSERT INTO messages(id,session_id,role,content,created_at)
                 VALUES('old-prompt','s','user','rust prompt','2026-10-21T00:00:00Z')",
                [],
            )?;
            Ok(())
        })
        .await
        .unwrap();
        store
            .append_stream_terminal(json!({"type":"error","message":"rust failure"}))
            .await
            .unwrap();
        let snapshot = page(&auth, 10, None).await;
        assert_eq!(
            snapshot["messages"][1]["segments"][0]["content"],
            "rust failure"
        );

        auth.with_database(|db| {
            db.execute(
                "INSERT INTO session_events(session_id,log_id,type,payload,created_at)
                SELECT 's',MAX(log_id)+1,'request',?,0 FROM session_events WHERE session_id='s'",
                [json!({"type":"request"}).to_string()],
            )?;
            db.execute(
                "INSERT INTO messages(id,session_id,role,content,created_at)
                VALUES('ts-assistant','s','assistant','typescript answer','2099-01-01T00:00:00Z')",
                [],
            )?;
            Ok(())
        })
        .await
        .unwrap();

        let snapshot = page(&auth, 10, None).await;
        let answer = snapshot["messages"].as_array().unwrap().last().unwrap();
        assert_eq!(answer["content"], "typescript answer");
        assert!(!answer.to_string().contains("rust failure"));
        auth.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn snapshot_recovers_parallel_provisional_tool_deltas() {
        let (auth, store) = setup();
        store
            .append(TurnEvent::User {
                content: "go".into(),
            })
            .await
            .unwrap();
        for frame in [
            json!({"type":"tool_call_delta","call_id":"pending-0","index":0,"name_delta":"file_","args_delta":"{\"p\":"}),
            json!({"type":"tool_call_delta","call_id":"pending-1","index":1,"name_delta":"other"}),
            json!({"type":"tool_call_delta","call_id":"real-a","index":0,"name_delta":"read","args_delta":"1}"}),
        ] {
            store.append_stream_event(frame).await.unwrap();
        }
        let snapshot = page(&auth, 10, None).await;
        let message = &snapshot["messages"][1];
        assert_eq!(message["toolCalls"][0]["callId"], "real-a");
        assert_eq!(message["toolCalls"][0]["tool"], "file_read");
        assert_eq!(message["toolCalls"][0]["streamingArgs"], "{\"p\":1}");
        assert_eq!(message["toolCalls"][1]["callId"], "pending-1");
        assert_eq!(
            message["segments"][0]["callIds"],
            json!(["real-a", "pending-1"])
        );
        auth.shutdown().await.unwrap();
    }
    #[tokio::test]
    async fn snapshot_recovers_durable_tool_start_and_result_at_cursor() {
        let (auth, store) = setup();
        store
            .append(TurnEvent::User {
                content: "check".into(),
            })
            .await
            .unwrap();
        for frame in [
            json!({"type":"skill.start","sessionId":"s","callId":"skill-fixture","tool":"skill","args":{"skills":"Fixture"}}),
            json!({"type":"skill.result","sessionId":"s","callId":"skill-fixture","tool":"skill","ok":true,"message":"Using skills: Fixture"}),
        ] {
            store.append_stream_event(frame).await.unwrap();
        }
        let early = page(&auth, 10, None).await;
        assert_eq!(early["messages"][1]["toolCalls"][0]["status"], "success");
        store
            .append(TurnEvent::Assistant {
                content: String::new(),
                thinking: String::new(),
                tool_calls: vec![OpenAiToolCall {
                    id: "c".into(),
                    kind: "function".into(),
                    function: OpenAiFunction {
                        name: "file_read".into(),
                        arguments: r#"{"path":"a"}"#.into(),
                    },
                }],
            })
            .await
            .unwrap();
        store
            .append_stream_event(
                json!({"type":"tool_start","call_id":"c","tool":"file.read","args":{"path":"a"}}),
            )
            .await
            .unwrap();
        let snapshot = page(&auth, 10, None).await;
        let call = &snapshot["messages"][1]["toolCalls"][1];
        assert_eq!(call["status"], "running");
        assert_eq!(call["tool"], "file.read");
        assert_eq!(call["args"], json!({"path":"a"}));
        assert_eq!(
            snapshot["messages"][1]["segments"],
            json!([
                {"type":"toolGroup","callIds":["skill-fixture"]},
                {"type":"toolGroup","callIds":["c"]},
            ])
        );
        let start_seq = snapshot["seq"].as_i64().unwrap();
        store
            .append(TurnEvent::Tool {
                tool_call_id: "c".into(),
                name: "file.read".into(),
                result: ToolResult {
                    ok: true,
                    message: "read".into(),
                    data: Some(json!({"value":1})),
                },
            })
            .await
            .unwrap();
        store.append_stream_event(json!({"type":"tool_result","call_id":"c","tool":"file.read","ok":true,"message":"read","data":{"value":1}})).await.unwrap();
        let snapshot = page(&auth, 10, None).await;
        assert_eq!(snapshot["messages"][1]["toolCalls"][1]["status"], "success");
        assert_eq!(
            snapshot["messages"][1]["toolCalls"][1]["data"],
            json!({"value":1})
        );
        assert!(snapshot["seq"].as_i64().unwrap() > start_seq);
        assert_eq!(page(&auth, 10, None).await, snapshot);
        assert_eq!(
            snapshot["messages"][1]["toolCalls"][0]["callId"],
            "skill-fixture"
        );
        auth.shutdown().await.unwrap();
    }

    #[test]
    fn explicit_provisional_identity_distinguishes_pending_prefixed_ids() {
        let mut calls = vec![];
        let mut segments = vec![];
        let mut slots = std::collections::HashMap::new();
        apply_call_delta(
            &mut calls,
            &mut segments,
            &mut slots,
            &json!({"call_id":"pending-0","index":4,"provisional":true,"name_delta":"file_"}),
            1,
        )
        .unwrap();
        apply_call_delta(
            &mut calls,
            &mut segments,
            &mut slots,
            &json!({"call_id":"pending-3","index":4,"provisional":false,"name_delta":"read"}),
            1,
        )
        .unwrap();
        assert_eq!(calls[0]["callId"], "pending-3");
        assert_eq!(calls[0]["provisional"], false);
        assert_eq!(calls[0]["tool"], "file_read");
        assert_eq!(segments[0]["callIds"][0], "pending-3");
        assert!(
            apply_call_delta(
                &mut calls,
                &mut segments,
                &mut slots,
                &json!({"call_id":"pending-3","index":4,"provisional":true}),
                1
            )
            .is_err()
        );
        assert!(
            apply_call_delta(
                &mut calls,
                &mut segments,
                &mut slots,
                &json!({"call_id":"pending-3","index":4,"provisional":"false"}),
                1
            )
            .is_err()
        );
    }
    #[test]
    fn tool_deltas_reject_conflicting_slots_and_invalid_fragments() {
        let mut calls = vec![];
        let mut segments = vec![];
        let mut slots = std::collections::HashMap::new();
        apply_call_delta(
            &mut calls,
            &mut segments,
            &mut slots,
            &json!({"call_id":"pending-0","index":4,"name_delta":"a"}),
            1,
        )
        .unwrap();
        assert_eq!(calls[0]["streamIndex"], 4);
        assert!(
            apply_call_delta(
                &mut calls,
                &mut segments,
                &mut slots,
                &json!({"call_id":"pending-0","index":7}),
                1
            )
            .is_err()
        );
        assert!(
            apply_call_delta(
                &mut calls,
                &mut segments,
                &mut slots,
                &json!({"call_id":"pending-1","index":4}),
                1
            )
            .is_err()
        );
        assert!(
            apply_call_delta(
                &mut calls,
                &mut segments,
                &mut slots,
                &json!({"call_id":"x","index":4,"args_delta":42}),
                1
            )
            .is_err()
        );
        assert!(
            apply_call_delta(
                &mut calls,
                &mut segments,
                &mut slots,
                &json!({"call_id":"x","index":9007199254740992_u64}),
                1
            )
            .is_err()
        );
        apply_call_delta(
            &mut calls,
            &mut segments,
            &mut slots,
            &json!({"call_id":"real","index":4}),
            1,
        )
        .unwrap();
        assert!(
            apply_call_delta(
                &mut calls,
                &mut segments,
                &mut slots,
                &json!({"call_id":"other","index":4}),
                1
            )
            .is_err()
        );
    }

    #[tokio::test]
    async fn interrupted_provisional_calls_survive_later_turn_and_reprojection() {
        let (auth, store) = setup();
        store
            .append(TurnEvent::User {
                content: "first".into(),
            })
            .await
            .unwrap();
        store
            .append_stream_event(json!({"type":"token","content":"partial"}))
            .await
            .unwrap();
        store.append_stream_event(json!({"type":"tool_call_delta","call_id":"pending-0","index":0,"name_delta":"file_","args_delta":"{"})).await.unwrap();
        store.append_stream_event(json!({"type":"tool_call_delta","call_id":"pending-1","index":1,"name_delta":"other"})).await.unwrap();
        store.append_stream_event(json!({"type":"tool_call_delta","call_id":"real-a","index":0,"name_delta":"read","args_delta":"}"})).await.unwrap();
        store
            .append_stream_terminal(
                json!({"type":"error","message":"Chat turn interrupted by gateway restart"}),
            )
            .await
            .unwrap();
        let before = page(&auth, 10, None).await;
        store
            .append(TurnEvent::User {
                content: "second".into(),
            })
            .await
            .unwrap();
        let after = page(&auth, 10, None).await;
        assert_eq!(
            after["messages"][1]["toolCalls"],
            before["messages"][1]["toolCalls"]
        );
        assert_eq!(
            after["messages"][1]["segments"],
            before["messages"][1]["segments"]
        );
        assert_eq!(
            after["messages"][1]["segments"],
            json!([
                {"type":"text","content":"partial"},
                {"type":"toolGroup","callIds":["real-a","pending-1"]},
                {"type":"error","content":"Chat turn interrupted by gateway restart"}
            ])
        );
        assert_eq!(page(&auth, 10, None).await, after);
        auth.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn historical_tool_start_survives_later_turn_and_reprojection() {
        let (auth, store) = setup();
        store
            .append(TurnEvent::User {
                content: "first".into(),
            })
            .await
            .unwrap();
        let call = |id: &str| OpenAiToolCall {
            id: id.into(),
            kind: "function".into(),
            function: OpenAiFunction {
                name: "file_read".into(),
                arguments: format!(r#"{{"path":"{id}"}}"#),
            },
        };
        store
            .append(TurnEvent::Assistant {
                content: String::new(),
                thinking: String::new(),
                tool_calls: vec![call("a"), call("b")],
            })
            .await
            .unwrap();
        store
            .append(TurnEvent::Tool {
                tool_call_id: "a".into(),
                name: "file.read".into(),
                result: ToolResult {
                    ok: true,
                    message: "read".into(),
                    data: Some(json!({"value":1})),
                },
            })
            .await
            .unwrap();
        store.append_stream_event(json!({"type":"tool_result","call_id":"a","tool":"file.read","ok":true,"message":"read","data":{"value":1}})).await.unwrap();
        store
            .append_stream_event(
                json!({"type":"tool_start","call_id":"b","tool":"file.read","args":{"path":"b"}}),
            )
            .await
            .unwrap();
        store
            .append_stream_terminal(
                json!({"type":"error","message":"Chat turn interrupted by gateway restart"}),
            )
            .await
            .unwrap();
        let before = page(&auth, 10, None).await;
        store
            .append(TurnEvent::User {
                content: "second".into(),
            })
            .await
            .unwrap();
        let after = page(&auth, 10, None).await;
        let old = &after["messages"][1];
        assert_eq!(old["toolCalls"], before["messages"][1]["toolCalls"]);
        assert_eq!(old["toolCalls"][0]["status"], "success");
        assert_eq!(old["toolCalls"][0]["data"], json!({"value":1}));
        assert_eq!(old["toolCalls"][1]["status"], "running");
        assert_eq!(old["toolCalls"][1]["tool"], "file.read");
        assert_eq!(old["toolCalls"][1]["args"], json!({"path":"b"}));
        assert_eq!(
            old["segments"],
            json!([{"type":"toolGroup","callIds":["a","b"]},
            {"type":"error","content":"Chat turn interrupted by gateway restart"}])
        );
        assert_eq!(after["messages"][2]["content"], "second");
        assert_eq!(page(&auth, 10, None).await, after);
        auth.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn tool_start_cannot_replace_model_arguments() {
        let (auth, store) = setup();
        store
            .append(TurnEvent::User {
                content: "check".into(),
            })
            .await
            .unwrap();
        store
            .append(TurnEvent::Assistant {
                content: String::new(),
                thinking: String::new(),
                tool_calls: vec![OpenAiToolCall {
                    id: "a".into(),
                    kind: "function".into(),
                    function: OpenAiFunction {
                        name: "file_read".into(),
                        arguments: r#"{"path":"allowed"}"#.into(),
                    },
                }],
            })
            .await
            .unwrap();
        store.append_stream_event(json!({"type":"tool_start","call_id":"a","tool":"file.read","args":{"path":"different"}})).await.unwrap();
        assert!(
            project_messages(auth.clone(), "u".into(), "s".into(), None, None)
                .await
                .is_err()
        );
        assert!(
            store
                .append(TurnEvent::User {
                    content: "next".into()
                })
                .await
                .is_err()
        );
        auth.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn historical_result_must_match_durable_tool_record() {
        let (auth, store) = setup();
        store
            .append(TurnEvent::User {
                content: "first".into(),
            })
            .await
            .unwrap();
        store
            .append(TurnEvent::Assistant {
                content: String::new(),
                thinking: String::new(),
                tool_calls: vec![OpenAiToolCall {
                    id: "a".into(),
                    kind: "function".into(),
                    function: OpenAiFunction {
                        name: "file_read".into(),
                        arguments: "{}".into(),
                    },
                }],
            })
            .await
            .unwrap();
        store
            .append(TurnEvent::Tool {
                tool_call_id: "a".into(),
                name: "file.read".into(),
                result: ToolResult {
                    ok: true,
                    message: "read".into(),
                    data: None,
                },
            })
            .await
            .unwrap();
        store.append_stream_event(json!({"type":"tool_result","call_id":"a","tool":"file.read","ok":false,"message":"wrong"})).await.unwrap();
        assert!(
            store
                .append(TurnEvent::User {
                    content: "second".into()
                })
                .await
                .is_err()
        );
        auth.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn snapshot_rejects_unmatched_tool_frames() {
        let (auth, store) = setup();
        store
            .append(TurnEvent::User {
                content: "check".into(),
            })
            .await
            .unwrap();
        store
            .append_stream_event(
                json!({"type":"tool_start","call_id":"missing","tool":"file.read","args":{}}),
            )
            .await
            .unwrap();
        assert!(
            project_messages(auth.clone(), "u".into(), "s".into(), None, None)
                .await
                .is_err()
        );
        auth.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn owner_and_cursor_checks_precede_projection_effects() {
        let (auth, store) = setup();
        store
            .append(TurnEvent::User {
                content: "private".into(),
            })
            .await
            .unwrap();
        assert!(
            project_messages(auth.clone(), "other".into(), "s".into(), None, None)
                .await
                .is_err()
        );
        assert!(
            project_messages(auth.clone(), "u".into(), "s".into(), Some(0), None)
                .await
                .is_err()
        );
        assert!(
            project_messages(
                auth.clone(),
                "u".into(),
                "s".into(),
                None,
                Some("-1".into())
            )
            .await
            .is_err()
        );
        assert_eq!(page(&auth, 10, None).await["total"], 1);
        auth.shutdown().await.unwrap();
    }
    #[tokio::test]
    async fn foreign_message_byte_and_serialized_escape_limits_are_enforced() {
        let (auth, _) = setup();
        auth.with_database(|db|{db.execute("INSERT INTO messages(id,session_id,role,content,created_at) VALUES('large','s','user',CAST(zeroblob(?) AS TEXT),'2026-10-21T00:00:00Z')",[(MAX_BYTES+1) as i64])?;Ok(())}).await.unwrap();
        assert!(
            project_messages(auth.clone(), "u".into(), "s".into(), None, None)
                .await
                .is_err()
        );
        auth.with_database(|db| {
            db.execute(
                "UPDATE messages SET content=? WHERE id='large'",
                ["\0".repeat(1_500_000)],
            )?;
            Ok(())
        })
        .await
        .unwrap();
        assert!(
            project_messages(auth.clone(), "u".into(), "s".into(), None, None)
                .await
                .is_err()
        );
        auth.shutdown().await.unwrap();
    }
    #[tokio::test]
    async fn summarized_window_ignores_stored_tool_call_bytes_and_plain_window_returns_partial() {
        let (auth, _) = setup();
        let big = "x".repeat(2_000_000);
        auth.with_database(move |db| {
            for i in 0..6 {
                let calls = json!([{
                    "callId": format!("c{i}"),
                    "tool": "execute",
                    "status": "success",
                    "args": {"command": "echo hi"},
                    "ok": true,
                    "message": "ok",
                    "data": {"output": big.clone()},
                }])
                .to_string();
                db.execute(
                    "INSERT INTO messages(id,session_id,role,content,tool_calls,created_at) VALUES(?1,'s','assistant','answer',?2,?)",
                    params![format!("native-{i}"), calls, format!("2026-10-21T00:00:{i:02}Z")],
                )?;
            }
            Ok(())
        })
        .await
        .unwrap();
        let window = |summarize_tools: bool| MessageWindow {
            limit: Some(6),
            before: None,
            start: Some(0),
            summarize_tools,
        };
        // Stored tool-call bytes exceed the page budget several times over, but
        // the summarized projection is small, so the whole window must return.
        let summarized = project_message_window(
            auth.clone(),
            "u".into(),
            "s".into(),
            window(true),
            false,
            None,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(summarized["total"], 6);
        assert_eq!(summarized["end"], 6);
        assert_eq!(summarized["messages"].as_array().unwrap().len(), 6);
        assert_eq!(
            summarized["messages"][0]["toolCalls"][0]["detailsDeferred"],
            true
        );
        // Without summarization the stored bytes are the output bytes: return a
        // partial page whose end is the first index not yet returned, not an error.
        let plain = project_message_window(
            auth.clone(),
            "u".into(),
            "s".into(),
            window(false),
            false,
            None,
        )
        .await
        .unwrap()
        .unwrap();
        let plain_len = plain["messages"].as_array().unwrap().len();
        assert!((1..6).contains(&plain_len), "plain_len={plain_len}");
        assert_eq!(plain["end"], plain_len);
        auth.shutdown().await.unwrap();
    }
    #[tokio::test]
    async fn session_metrics_aggregate_usage_summary_and_zero_for_non_owner() {
        let (auth, _) = setup();
        auth.with_database(|db| {
            db.execute(
                "INSERT INTO messages(id,session_id,role,content,thinking,context_flow,created_at) VALUES('m1','s','assistant','hello','','{\"usageSummary\":{\"promptTokens\":100,\"completionTokens\":50,\"durationMs\":2000}}','2026-10-21T00:00:00Z')",
                [],
            )?;
            db.execute(
                "INSERT INTO messages(id,session_id,role,content,thinking,context_flow,created_at) VALUES('m2','s','assistant','world','thought','{\"rounds\":[{\"metrics\":{\"promptTokens\":10,\"completionTokens\":20,\"durationMs\":1000}}]}','2026-10-21T00:00:01Z')",
                [],
            )?;
            Ok(())
        })
        .await
        .unwrap();
        let owner = project_session_metrics(auth.clone(), "u".into(), "s".into())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(owner["metrics"]["promptTokens"], 110.0);
        assert_eq!(owner["metrics"]["completionTokens"], 70.0);
        assert_eq!(owner["metrics"]["totalDurationMs"], 3000.0);
        assert_eq!(owner["metrics"]["textWritten"], 17);
        assert_eq!(owner["metrics"]["assistantTurns"], 2);
        let per_second = owner["metrics"]["tokensPerSecond"].as_f64().unwrap();
        assert!((per_second - (70.0 / 3.0)).abs() < 1e-9, "{per_second}");
        // A shared reader with no such user has no access; an existing non-owner
        // user would get the zeroed object instead of another user's metrics.
        let missing = project_session_metrics(auth.clone(), "ghost".into(), "s".into())
            .await
            .unwrap();
        assert!(missing.is_none());
        auth.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn repro_chat_reliability_projection_handles_stderr_and_metadata_frames() {
        let (auth, store) = setup();
        store
            .append(TurnEvent::User {
                content: "hello".into(),
            })
            .await
            .unwrap();
        store
            .append_stream_event(json!({"type":"token","content":"partial"}))
            .await
            .unwrap();
        // ACP stderr frames persisted with empty sessionId + side-channel frames.
        for frame in [
            json!({"type":"activity","sessionId":"","kind":"stderr","summary":"muse acp: skipped"}),
            json!({"type":"todo_list","items":[{"id":1,"title":"step","status":"in-progress"}]}),
            json!({"type":"file_changed","path":"src/lib.rs","name":"lib.rs"}),
            json!({"type":"tool.approval-response","sessionId":"s","requestId":"req-1","approved":true}),
            json!({"type":"usage","sessionId":"s","usage":{"inputTokens":10,"outputTokens":5}}),
            json!({"type":"turn.started","sessionId":"s"}),
            json!({"type":"turn.completed","sessionId":"s"}),
            json!({"type":"session.completed","sessionId":"s"}),
            json!({"type":"session.error","sessionId":"s","error":"transient"}),
        ] {
            store.append_stream_event(frame).await.unwrap();
        }
        let snapshot = project_messages_for_reader(
            auth.clone(),
            "u".into(),
            "s".into(),
            Some(10),
            None,
            false,
            None,
        )
        .await
        .expect("projection must not 500 on stderr/metadata stream frames")
        .expect("session snapshot must exist");
        assert_eq!(snapshot["messages"][1]["content"], "partial");
        // Also verify history projection after assistant message is persisted.
        store
            .append(TurnEvent::Assistant {
                content: "partial".into(),
                thinking: String::new(),
                tool_calls: vec![],
            })
            .await
            .unwrap();
        store
            .append_stream_terminal(json!({"type":"done"}))
            .await
            .unwrap();
        let done = project_messages_for_reader(
            auth.clone(),
            "u".into(),
            "s".into(),
            Some(10),
            None,
            false,
            None,
        )
        .await
        .expect("history projection must also tolerate stderr/metadata stream frames")
        .expect("session snapshot must exist");
        assert_eq!(done["messages"][1]["content"], "partial");
        auth.shutdown().await.unwrap();
    }

    #[test]
    fn repro_chat_reliability_steering_segment_preserves_id_and_display_segments() {
        let frame = json!({
            "type": "steering",
            "sessionId": "s",
            "message": "pivot now",
            "queuedMessageId": "steer-99",
            "displaySegments": [
                {"type": "text", "text": "pivot now"},
                {"type": "mention", "label": "@file"}
            ]
        });
        let segment = steering_segment(&frame).expect("valid steering frame");
        assert_eq!(segment["queuedMessageId"], "steer-99");
        assert_eq!(segment["displaySegments"].as_array().map(Vec::len), Some(2));
    }

    #[test]
    fn undelivered_steering_requires_the_exact_persisted_receipt() {
        for frame in [
            json!({"type":"steering.undelivered"}),
            json!({"type":"steering.undelivered","queuedMessageId":"   "}),
            json!({"type":"steering.undelivered","queuedMessageId":42}),
            json!({"type":"steering.undelivered","queuedMessageId":"q","sessionId":"other"}),
            json!({"type":"steering.undelivered","queuedMessageId":"q","content":"unexpected"}),
        ] {
            assert!(!is_non_message_frame(&frame, "s"));
        }
    }

    #[tokio::test]
    async fn repro_chat_reliability_projection_handles_hidden_steering_and_extra_frames() {
        let (auth, store) = setup();
        store
            .append(TurnEvent::User {
                content: "hello".into(),
            })
            .await
            .unwrap();
        store
            .append_stream_event(json!({"type":"token","content":"partial"}))
            .await
            .unwrap();
        for frame in [
            json!({"type":"steering.undelivered","queuedMessageId":"unhandled-ticket"}),
            json!({"type":"steering","hidden":true,"message":"The model rejected the context size. Retrying with a smaller request."}),
            json!({"type":"mode_notice","mode":"ask"}),
            json!({"type":"context_flow","round":1}),
            json!({"type":"session_info","provider":"jait"}),
            json!({"type":"provider_fallback","from":"a","to":"b"}),
            json!({"type":"plan_complete","planId":"p1"}),
            json!({"type":"message","sessionId":"s","role":"assistant","content":"hi"}),
        ] {
            store.append_stream_event(frame).await.unwrap();
        }
        let snapshot = project_messages_for_reader(
            auth.clone(),
            "u".into(),
            "s".into(),
            Some(10),
            None,
            false,
            None,
        )
        .await
        .expect("mid-stream projection must not 500 on hidden steering or side-channel frames")
        .expect("session snapshot must exist");
        assert_eq!(snapshot["messages"][1]["content"], "partial");
        assert!(
            !snapshot["messages"]
                .to_string()
                .contains("unhandled-ticket")
        );
        let mid_segments = snapshot["messages"][1]["segments"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        assert!(
            !mid_segments.iter().any(|seg| seg["type"] == "steering"),
            "hidden steering notice must not render as a visible steering segment: {mid_segments:?}"
        );
        store
            .append(TurnEvent::Assistant {
                content: "partial".into(),
                thinking: String::new(),
                tool_calls: vec![],
            })
            .await
            .unwrap();
        store
            .append_stream_terminal(json!({"type":"done"}))
            .await
            .unwrap();
        let done = project_messages_for_reader(
            auth.clone(),
            "u".into(),
            "s".into(),
            Some(10),
            None,
            false,
            None,
        )
        .await
        .expect("history projection must tolerate hidden steering and extra side-channel frames")
        .expect("session snapshot must exist");
        assert!(!done["messages"].to_string().contains("unhandled-ticket"));
        let done_segments = done["messages"][1]["segments"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        assert!(
            !done_segments.iter().any(|seg| seg["type"] == "steering"),
            "hidden steering notice must not persist as a visible steering segment: {done_segments:?}"
        );
        auth.shutdown().await.unwrap();
    }
}
