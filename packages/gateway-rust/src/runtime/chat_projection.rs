//! Materialized UI messages for the explicitly enabled native turn log.
//! Rebuilds bounded records atomically with append; never overwrites foreign history.
use super::chat_turn::TurnEvent;
use crate::{
    routes::auth::{AuthState, Error},
    security::consent_manager::ConsentManager,
    services::{history_tool_summary::summarize_tool_call, sessions::LiveSnapshot},
};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

const EVENT_TYPE: &str = "rust.chat.message";
const MAX_EVENTS: usize = 512;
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

pub(crate) fn has_fork_messages(db: &Connection) -> Result<bool, Error> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='rust_chat_fork_messages')",
        [],
        |row| row.get(0),
    )?)
}

fn has_user_segments(db: &Connection) -> Result<bool, Error> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='rust_chat_user_segments')",
        [],
        |row| row.get(0),
    )?)
}

fn has_client_ids(db: &Connection) -> Result<bool, Error> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='rust_chat_client_ids')",
        [],
        |row| row.get(0),
    )?)
}

pub(crate) fn require_native_history(db: &Connection, session: &str) -> Result<(), Error> {
    let prefix = prefix(session);
    // Client-supplied user message IDs are native once recorded for this session.
    let mut sql = String::from(
        "SELECT EXISTS(SELECT 1 FROM messages WHERE session_id=?1 AND substr(id,1,length(?2))<>?2",
    );
    if has_client_ids(db)? {
        sql.push_str(
            " AND id NOT IN (SELECT client_id FROM rust_chat_client_ids WHERE session_id=?1)",
        );
    }
    if has_fork_messages(db)? {
        sql.push_str(
            " AND id NOT IN (SELECT message_id FROM rust_chat_fork_messages WHERE session_id=?1)",
        );
    }
    sql.push(')');
    let foreign: bool = db.query_row(&sql, params![session, prefix], |row| row.get(0))?;
    if foreign {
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
    if content.len() + thinking.len() + text.len() > 128 * 1024 {
        return Err("Partial response exceeds limits".into());
    }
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

/// Caller holds a transaction and has checked owner/active status. No independent commit.
pub(crate) fn project_log(db: &Connection, session: &str) -> Result<(), Error> {
    require_native_history(db, session)?;
    let client_ids = has_client_ids(db)?;
    let user_segments = has_user_segments(db)?;
    let mut projected: Vec<Projected> = vec![];
    let mut assistant: Option<usize> = None;
    let mut user_log: Option<i64> = None;
    let mut bytes = 0;
    let mut last_visible_stamp: Option<i64> = None;
    let mut statement=db.prepare("SELECT log_id,payload,created_at,length(CAST(payload AS BLOB)) FROM session_events WHERE session_id=? AND type=? ORDER BY log_id LIMIT ?")?;
    let mut records = statement.query(params![session, EVENT_TYPE, (MAX_EVENTS + 1) as i64])?;
    let mut count = 0;
    while let Some(record) = records.next()? {
        count += 1;
        let size: i64 = record.get(3)?;
        if !(0..=1024 * 1024).contains(&size) {
            return Err("Turn projection event exceeds limits".into());
        }
        bytes += size as usize;
        if count > MAX_EVENTS || bytes > MAX_BYTES {
            return Err("Turn projection history exceeds limits".into());
        }
        let log: i64 = record.get(0)?;
        let payload: String = record.get(1)?;
        let now: i64 = record.get(2)?;
        let value: Value = serde_json::from_str(&payload)?;
        if value["version"] != 1 {
            return Err("Unsupported turn projection version".into());
        }
        let event: TurnEvent = serde_json::from_value(value["event"].clone())?;
        match event {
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
                    projected.push(row);
                }
            }
            TurnEvent::User { content } => {
                user_log = Some(log);
                assistant = None;
                let mut row = Projected::new(
                    format!("{}{log}:user", prefix(session)),
                    "user",
                    next_stamp(now, &mut last_visible_stamp)?,
                );
                row.content = content;
                if user_segments {
                    let stored: Option<String> = db
                        .query_row(
                            "SELECT segments FROM rust_chat_user_segments WHERE session_id=? AND log_id=?",
                            params![session, log],
                            |r| r.get(0),
                        )
                        .optional()?;
                    if let Some(stored) = stored {
                        row.segments = serde_json::from_str(&stored)?;
                    }
                }
                if client_ids {
                    row.client_id = db
                        .query_row(
                            "SELECT client_id FROM rust_chat_client_ids WHERE session_id=? AND log_id=?",
                            params![session, log],
                            |r| r.get(0),
                        )
                        .optional()?;
                }
                projected.push(row);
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
                    projected.push(Projected::new(
                        format!("{}{turn}:assistant", prefix(session)),
                        "assistant",
                        next_stamp(now, &mut last_visible_stamp)?,
                    ));
                    let index = projected.len() - 1;
                    assistant = Some(index);
                    index
                };
                let row = &mut projected[index];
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
            }
            TurnEvent::Tool {
                tool_call_id,
                name,
                result,
            } => {
                let row = &mut projected[assistant.ok_or("Tool result has no assistant")?];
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
    }
    drop(records);
    drop(statement);
    // A provider-owned tool call remains a stream record even after its model
    // response commits. Project those summaries and preserve the display tail
    // of earlier turns, which stream_tail can no longer reach.
    let session_prefix = prefix(session);
    let users: Vec<i64> = projected
        .iter()
        .filter(|row| row.role == "user")
        .filter_map(|row| {
            row.id
                .strip_prefix(session_prefix.as_str())?
                .strip_suffix(":user")?
                .parse()
                .ok()
        })
        .collect();
    let mut historical = Vec::new();
    let mut stream_count = 0usize;
    let mut stream_bytes = 0usize;
    for (index, &turn) in users.iter().enumerate() {
        let next_user = users.get(index + 1).copied();
        let assistant_id = format!("{}{turn}:assistant", prefix(session));
        let assistant_index = projected.iter().position(|row| row.id == assistant_id);
        let last_model: i64 = db.query_row("SELECT MAX(log_id) FROM session_events WHERE session_id=? AND type=? AND log_id>=? AND log_id<?", params![session, EVENT_TYPE, turn, next_user.unwrap_or(i64::MAX)], |r| r.get(0))?;
        let mut stmt = db.prepare("SELECT payload,length(CAST(payload AS BLOB)),created_at,log_id FROM session_events WHERE session_id=? AND type='rust.chat.stream' AND log_id>? AND log_id<? ORDER BY log_id LIMIT 8193")?;
        let mut rows = stmt.query(params![session, turn, next_user.unwrap_or(last_model)])?;
        let (mut content, mut thinking, mut segments) = (String::new(), String::new(), Vec::new());
        let mut calls = assistant_index
            .map(|index| projected[index].calls.clone())
            .unwrap_or_default();
        let mut calls_changed = false;
        let mut slots = std::collections::HashMap::new();
        let (mut provider_content, mut provider_thinking, mut provider_segments) =
            (String::new(), String::new(), Vec::new());
        let mut provider_calls = Vec::new();
        let (mut skill_calls, mut skill_segments) = (Vec::new(), Vec::new());
        while let Some(row) = rows.next()? {
            let size: i64 = row.get(1)?;
            if !(0..=65536).contains(&size) {
                return Err("Stream frame exceeds limits".into());
            }
            stream_count += 1;
            stream_bytes += size as usize;
            if stream_count > 8192 || stream_bytes > 16 * 1024 * 1024 {
                return Err("Stream history exceeds limits".into());
            }
            let frame: Value = serde_json::from_str(&row.get::<_, String>(0)?)?;
            // Skills are announced before the first provider response, regardless of
            // how many later model records the turn writes.
            if matches!(frame["type"].as_str(), Some("skill.start" | "skill.result"))
                && frame["sessionId"] == session
            {
                apply_display_tool_frame(
                    &mut skill_calls,
                    &mut skill_segments,
                    &frame,
                    row.get(2)?,
                );
                continue;
            }
            if row.get::<_, i64>(3)? < last_model {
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
                Some("tool.start" | "tool.output" | "tool.result")
                    if frame["sessionId"] == session =>
                {
                    calls_changed |= apply_display_tool_frame(
                        &mut provider_calls,
                        &mut segments,
                        &frame,
                        row.get(2)?,
                    );
                }
                Some("request" | "done" | "tool.approval-required") => {}
                Some("activity" | "session.started") if frame["sessionId"] == session => {}
                _ => return Err("Unprojected stream frame".into()),
            }
        }
        if !provider_calls.is_empty() {
            if !calls.is_empty() {
                return Err("Provider and local tool calls share a turn".into());
            }
            if !provider_segments.is_empty() {
                let index = assistant_index.ok_or("Provider tool calls have no assistant")?;
                let assistant = &mut projected[index];
                // The durable model message remains the source of the text. Reuse its
                // streamed segmentation when those frames describe the same response.
                if provider_content != assistant.content || provider_thinking != assistant.thinking
                {
                    provider_segments.retain(|segment| segment["type"] == "toolGroup");
                    provider_segments.append(&mut assistant.segments);
                }
                assistant.segments = provider_segments;
            }
            calls = provider_calls;
            calls_changed = true;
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
            historical.push((turn, content, thinking, segments, calls));
        }
    }
    for (turn, content, thinking, segments, calls) in historical {
        let id = format!("{}{turn}:assistant", prefix(session));
        let index = if let Some(index) = projected.iter().position(|row| row.id == id) {
            index
        } else {
            let user = projected
                .iter()
                .position(|row| row.id == format!("{}{turn}:user", prefix(session)))
                .ok_or("Stream has no user turn")?;
            let created_at = projected[user].created_at.clone();
            projected.insert(user + 1, Projected::new(id, "assistant", created_at));
            user + 1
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
    // Synthetic assistants must sort between their user and the next turn,
    // including when original events share the same millisecond.
    let mut last_stamp = if has_fork_messages(db)? {
        let last: Option<String> = db.query_row(
            "SELECT MAX(m.created_at) FROM rust_chat_fork_messages f
             JOIN messages m ON m.id=f.message_id AND m.session_id=f.session_id
             WHERE f.session_id=?",
            [session],
            |row| row.get(0),
        )?;
        last.map(|stamp| {
            chrono::DateTime::parse_from_rfc3339(&stamp).map(|date| date.timestamp_millis())
        })
        .transpose()?
    } else {
        None
    };
    for row in &mut projected {
        let millis = chrono::DateTime::parse_from_rfc3339(&row.created_at)?.timestamp_millis();
        row.created_at = next_stamp(millis, &mut last_stamp)?;
    }
    let prefix = prefix(session);
    db.execute(
        "DELETE FROM messages WHERE session_id=? AND substr(id,1,length(?))=?",
        params![session, prefix, prefix],
    )?;
    if client_ids {
        db.execute(
            "DELETE FROM messages WHERE session_id=?1 AND id IN (SELECT client_id FROM rust_chat_client_ids WHERE session_id=?1)",
            params![session],
        )?;
    }
    for row in projected {
        let id = row.client_id.clone().unwrap_or_else(|| row.id.clone());
        db.execute("INSERT INTO messages(id,session_id,role,content,tool_calls,segments,thinking,created_at) VALUES(?,?,?,?,?,?,?,?)",params![id,session,row.role,row.content,if row.calls.is_empty(){None}else{Some(serde_json::to_string(&row.calls)?)},if row.segments.is_empty(){None}else{Some(serde_json::to_string(&row.segments)?)},if row.thinking.is_empty(){None}else{Some(row.thinking)},row.created_at])?;
    }
    Ok(())
}

/// Partial content, thinking, display segments and call summaries after the model record.
type StreamTail = (String, String, Vec<Value>, Option<Vec<Value>>);

// Reconstruct displayable frames after the last durable model record. The
// transaction pins both this tail and the returned cursor to the same snapshot.
fn stream_tail(
    db: &Connection,
    session: &str,
    consent: Option<&ConsentManager>,
) -> Result<StreamTail, Error> {
    let last_model: i64 = db.query_row(
        "SELECT COALESCE(MAX(log_id),0) FROM session_events WHERE session_id=? AND type=?",
        params![session, EVENT_TYPE],
        |r| r.get(0),
    )?;
    let mut statement = db.prepare("SELECT payload,length(CAST(payload AS BLOB)) FROM session_events WHERE session_id=? AND type='rust.chat.stream' ORDER BY log_id LIMIT 8193")?;
    let mut rows = statement.query([session])?;
    let mut count = 0usize;
    let mut bytes = 0usize;
    while let Some(row) = rows.next()? {
        count += 1;
        let size: i64 = row.get(1)?;
        if !(0..=65536).contains(&size) {
            return Err("Stream frame exceeds limits".into());
        }
        bytes += size as usize;
        if count > 8192 || bytes > 16 * 1024 * 1024 {
            return Err("Stream history exceeds limits".into());
        }
        let value: Value = serde_json::from_str(&row.get::<_, String>(0)?)?;
        match value["type"].as_str() {
            Some(_) => {}
            None => return Err("Invalid stream frame".into()),
        }
    }
    drop(rows);
    drop(statement);
    let mut statement = db.prepare("SELECT payload,created_at FROM session_events WHERE session_id=? AND type='rust.chat.stream' AND log_id>? ORDER BY log_id")?;
    let mut rows = statement.query(params![session, last_model])?;
    let (mut content, mut thinking, mut segments) = (String::new(), String::new(), Vec::new());
    let raw_calls: Option<String> = db.query_row("SELECT tool_calls FROM messages WHERE session_id=? AND role<>'tool' ORDER BY created_at DESC,id DESC LIMIT 1", [session], |r| r.get(0)).optional()?.flatten();
    let mut calls: Vec<Value> = match raw_calls {
        Some(raw) => serde_json::from_str(&raw)?,
        None => vec![],
    };
    let mut calls_changed = false;
    let mut pending = consent.map(|consent| {
        consent
            .list_pending(Some(session))
            .into_iter()
            .map(|request| request.snapshot().action_id)
            .collect::<std::collections::HashSet<_>>()
    });
    let mut slots = std::collections::HashMap::new();
    let mut skill_calls = Vec::new();
    while let Some(row) = rows.next()? {
        let value: Value = serde_json::from_str(&row.get::<_, String>(0)?)?;
        match value["type"].as_str() {
            Some(kind @ ("token" | "thinking")) => {
                append_display_text(&mut content, &mut thinking, &mut segments, kind, &value)?;
            }
            Some("tool_call_delta") => {
                apply_call_delta(&mut calls, &mut segments, &mut slots, &value, row.get(1)?)?;
                calls_changed = true;
            }
            Some("tool_start" | "tool_result") => {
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
                calls_changed |=
                    apply_display_tool_frame(&mut calls, &mut segments, &value, row.get(1)?);
            }
            Some("skill.start" | "skill.result") if value["sessionId"] == session => {
                calls_changed |=
                    apply_display_tool_frame(&mut skill_calls, &mut segments, &value, row.get(1)?);
            }
            Some("tool.approval-required") => {
                // Display only approvals that are still pending in the consent owner.
                if value["sessionId"] == session
                    && let Some(request) = value["requestId"].as_str()
                    && pending.as_mut().is_some_and(|ids| ids.remove(request))
                {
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
            Some("request" | "done") => {}
            Some("activity" | "session.started") if value["sessionId"] == session => {}
            // Never advance past a frame whose UI effects we cannot reconstruct.
            _ => return Err("Unprojected stream frame".into()),
        }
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
    auth.with_database(move|db|{
        let tx=db.unchecked_transaction()?;
        let access:Option<(String, bool)>=tx.query_row(
            HISTORY_ACCESS,
            params![session,reader,allow_shared], |row| Ok((row.get(0)?,row.get(1)?))
        ).optional()?;
        let Some((active,is_owner))=access else { return Ok(None); };
        repair_materialized_history(&tx, &session)?;
        let may_include_tail = from.is_none();
        let (partial_content, partial_thinking, partial_segments, partial_calls) =
            if may_include_tail {
                stream_tail(&tx, &session, consent.as_ref().filter(|_| is_owner))?
            } else {
                (String::new(), String::new(), Vec::new(), None)
            };
        let has_partial = !partial_segments.is_empty();
        let last_role: Option<String> = tx.query_row(
            "SELECT role FROM messages WHERE session_id=? AND role<>'tool' ORDER BY created_at DESC,id DESC LIMIT 1",
            [&session], |row| row.get(0),
        ).optional()?;
        let synthetic = has_partial && last_role.as_deref() != Some("assistant");
        let db_total: i64 = tx.query_row(
            "SELECT count(*) FROM messages WHERE session_id=? AND role<>'tool'",
            [&session], |row| row.get(0),
        )?;
        let db_total = usize::try_from(db_total).map_err(|_| "Invalid message count")?;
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
        let (order, offset) = if from_tail {
            ("created_at DESC, id DESC", db_total - db_end)
        } else {
            ("created_at, id", db_start)
        };
        let mut statement = tx.prepare(&format!(
            "SELECT role,content,tool_calls,segments,thinking,id,author_user_id,
                  length(CAST(content AS BLOB))+COALESCE(length(CAST(tool_calls AS BLOB)),0)
                    +COALESCE(length(CAST(segments AS BLOB)),0)
                    +COALESCE(length(CAST(thinking AS BLOB)),0)
                    +COALESCE(length(CAST(author_user_id AS BLOB)),0)
              FROM messages WHERE session_id=? AND role<>'tool'
              ORDER BY {order} LIMIT ? OFFSET ?"
        ))?;
        let mut rows = statement.query(params![session, (db_end - db_start) as i64, offset as i64])?;
        let mut messages = Vec::new();
        let mut raw_bytes = 0usize;
        let mut projected_bytes = 2usize;
        while let Some(row) = rows.next()? {
            let size = usize::try_from(row.get::<_, i64>(7)?).map_err(|_| "Invalid stored message length")?;
            raw_bytes = raw_bytes.checked_add(size).ok_or("Message size overflow")?;
            if (from_tail && size > MAX_BYTES) || (!from_tail && raw_bytes > MAX_BYTES) {
                if from_tail && !messages.is_empty() {
                    break;
                }
                return Err("Message page exceeds output limits".into());
            }
            let index = if from_tail { db_end - 1 - messages.len() } else { db_start + messages.len() };
            // A live tool tail replaces this row's persisted calls, so it
            // cannot be advertised as deferred details belonging to the row.
            let overridden = include_tail && index + 1 == total && partial_calls.is_some();
            let message = display_history_row(row, &session, index, summarize && !overridden)?;
            if from_tail {
                let mut encoded_size = JsonBudget(0);
                let measured = serde_json::to_writer(&mut encoded_size, &message);
                if measured.is_err() && messages.is_empty() {
                    return Err("Serialized message page exceeds output limits".into());
                }
                projected_bytes += encoded_size.0 + usize::from(!messages.is_empty());
                if !messages.is_empty() && (measured.is_err() || projected_bytes > SUMMARY_PAGE_BYTES) {
                    break;
                }
            }
            messages.push(message);
            if from_tail && projected_bytes >= SUMMARY_PAGE_BYTES {
                break;
            }
        }
        drop(rows);
        drop(statement);
        let first_retained = if from_tail { db_end - messages.len() } else { start };
        if from_tail {
            messages.reverse();
        }
        if has_partial && include_tail {
            if synthetic { messages.push(json!({"id":format!("{session}-{}",total-1),"role":"assistant","content":""})); }
            if let Some(last)=messages.last_mut() {
                let existing=last["content"].as_str().unwrap_or("").to_owned();
                last["content"]=json!(existing+&partial_content);
                let existing=last["thinking"].as_str().unwrap_or("").to_owned();
                if !existing.is_empty() || !partial_thinking.is_empty() { last["thinking"]=json!(existing+&partial_thinking); }
                if !last["segments"].is_array() { last["segments"]=json!([]); }
                let existing_segments=last["segments"].as_array_mut().unwrap();
                for segment in partial_segments {
                    if segment["type"] != "error" || !existing_segments.contains(&segment) { existing_segments.push(segment); }
                }
            }
        }
        if include_tail && let Some(calls) = partial_calls {
            let last = messages.last_mut().ok_or("Tool start has no assistant message")?;
            if last["role"] != "assistant" { return Err("Tool start has no assistant message".into()); }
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
        let seq:i64=tx.query_row("SELECT COALESCE(MAX(log_id),0) FROM session_events WHERE session_id=?",[&session],|row|row.get(0))?;
        tx.commit()?;
        // Only the runtime route can establish live ownership; persisted frames cannot.
        let mut result=json!({"sessionId":session,"streaming":false,"seq":seq,"lastActiveAt":active,"total":total,"hasMore":first_retained>0,"limit":limit,"messages":messages});
        if from.is_some() {
            result["start"] = json!(start);
            result["end"] = json!(end);
        }
        if serde_json::to_writer(JsonBudget(0),&result).is_err(){return Err("Serialized message page exceeds output limits".into());}
        Ok(Some(result))
    }).await.map_err(|_|"Messages could not be loaded".into())
}

fn repair_materialized_history(db: &Connection, session: &str) -> Result<(), Error> {
    let has_log: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM session_events WHERE session_id=? AND type=?)",
        params![session, EVENT_TYPE],
        |row| row.get(0),
    )?;
    // Repair logs written before materialization existed; all writes are atomic.
    if has_log {
        project_log(db, session)?;
    }
    Ok(())
}

fn display_history_row(
    row: &rusqlite::Row<'_>,
    session: &str,
    index: usize,
    summarize: bool,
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
    for (column, key) in [(2, "toolCalls"), (3, "segments")] {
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
}
