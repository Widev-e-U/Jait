//! Read-only persisted chat traces. Run on the bounded database worker.
//! Optional fields retain the reference's omission semantics for invalid JSON.
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Deserializer};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ChatTracesOptions {
    pub chat_id: String,
    pub user_id: Option<String>,
    #[serde(deserialize_with = "trace_selector")]
    pub message_id: Option<String>,
    #[serde(deserialize_with = "trace_selector")]
    pub call_id: Option<String>,
    pub include_messages: Option<bool>,
    pub include_threads: Option<bool>,
    pub include_tool_calls: Option<bool>,
    pub include_context_flow: Option<bool>,
    pub include_thinking: Option<bool>,
    pub message_limit: Option<f64>,
    pub activity_limit: Option<f64>,
}
fn trace_selector<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<String>, D::Error> {
    String::deserialize(deserializer).map(Some)
}

pub(crate) fn limit(value: Option<f64>, default: u32, max: u32) -> u32 {
    value
        .filter(|v| v.is_finite() && *v > 0.0)
        .map(|v| v.floor().min(max as f64) as u32)
        .unwrap_or(default)
}
pub(crate) fn rows(
    db: &Connection,
    sql: &str,
    params: impl rusqlite::Params,
) -> rusqlite::Result<Vec<Value>> {
    let mut statement = db.prepare(sql)?;
    let names: Vec<String> = statement.column_names().map(String::from).collect();
    statement
        .query_map(params, |row| {
            let mut value = serde_json::Map::new();
            for (index, name) in names.iter().enumerate() {
                let cell = match row.get_ref(index)? {
                    rusqlite::types::ValueRef::Null => Value::Null,
                    rusqlite::types::ValueRef::Text(v) => {
                        json!(std::str::from_utf8(v).map_err(|_| rusqlite::Error::InvalidQuery)?)
                    }
                    rusqlite::types::ValueRef::Integer(v) => json!(v),
                    rusqlite::types::ValueRef::Real(v) => json!(v),
                    _ => return Err(rusqlite::Error::InvalidQuery),
                };
                value.insert(name.clone(), cell);
            }
            Ok(Value::Object(value))
        })?
        .collect()
}
fn parse_field(value: &mut Value, key: &str, include: bool) {
    let raw = value.as_object_mut().expect("row object").remove(key);
    if include
        && let Some(parsed) = raw.and_then(|v| {
            v.as_str()
                .and_then(|v| serde_json::from_str::<Value>(v).ok())
        })
    {
        value[key] = parsed;
    }
}
pub struct ChatTracesService<'a> {
    db: &'a Connection,
}
impl<'a> ChatTracesService<'a> {
    pub fn new(db: &'a Connection) -> Self {
        Self { db }
    }
    /// Export only structural events from a single owned chat in an accessible
    /// project. No prompt, output, tool payload or arbitrary label is selected.
    pub fn export_trajectory(
        &self,
        user: &str,
        project: &str,
        chat: &str,
    ) -> rusqlite::Result<Option<String>> {
        let Ok(run) = uuid::Uuid::parse_str(chat) else {
            return Ok(None);
        };
        let snapshot = self.db.unchecked_transaction()?;
        if super::projects::ProjectService::new(&snapshot)
            .get_accessible(project, user)?
            .is_none()
        {
            return Ok(None);
        }
        let found: bool = snapshot.query_row(
            "SELECT EXISTS(SELECT 1 FROM sessions WHERE id=?1 AND user_id=?2 AND project_id=?3 AND status IS NOT 'deleted')",
            params![chat, user, project],
            |row| row.get(0),
        )?;
        if !found {
            return Ok(None);
        }
        const LIMIT: usize = 5_000;
        let mut statement = snapshot.prepare(
            "WITH owned_threads AS (
                SELECT id, status, created_at, updated_at, completed_at FROM agent_threads
                WHERE session_id=?1 AND user_id=?2
            ), first_messages AS (
                SELECT created_at, id, role FROM messages WHERE session_id=?1
                ORDER BY created_at, id LIMIT ?3
            ), ordered_events AS (
                SELECT created_at AS at, 0 AS source, id AS ordering,
                    CASE role WHEN 'user' THEN 'user_message' WHEN 'assistant' THEN 'assistant_message'
                        WHEN 'tool' THEN 'tool_message' ELSE 'other_message' END AS event
                FROM first_messages
                UNION ALL
                SELECT created_at, 1, id, 'thread_created' FROM owned_threads
                UNION ALL
                SELECT a.created_at, 2, a.id,
                    CASE a.kind WHEN 'tool.start' THEN 'tool_call' WHEN 'tool.approval' THEN 'approval_required'
                        WHEN 'tool.result' THEN 'tool_result' WHEN 'tool.error' THEN 'tool_error'
                        WHEN 'error' THEN 'thread_error' WHEN 'message' THEN 'thread_message'
                        ELSE 'other_activity' END
                FROM agent_thread_activities a JOIN owned_threads t ON t.id=a.thread_id
                UNION ALL
                SELECT coalesce(completed_at, updated_at), 3, id,
                    CASE status WHEN 'completed' THEN 'thread_completed' WHEN 'error' THEN 'thread_failed'
                        WHEN 'blocked' THEN 'thread_blocked' ELSE 'thread_interrupted' END
                FROM owned_threads WHERE status IN ('completed','error','blocked','interrupted')
            ) SELECT event FROM ordered_events ORDER BY at, source, ordering LIMIT ?3",
        )?;
        let events: Vec<String> = statement
            .query_map(params![chat, user, (LIMIT + 1) as i64], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let mut pseudonym = Sha256::new();
        pseudonym.update(b"jait-chat-trajectory-v1:");
        pseudonym.update(run.as_bytes());
        let run_id = hex::encode(pseudonym.finalize());
        let header =
            json!({"version":1,"type":"trajectory","runId":run_id,"truncated":events.len()>LIMIT});
        use std::fmt::Write as _;
        let mut output = String::new();
        writeln!(output, "{header}").expect("string write");
        for (number, event) in events.into_iter().take(LIMIT).enumerate() {
            let line = json!({"sequence":number+1,"type":event});
            writeln!(output, "{line}").expect("string write");
        }
        Ok(Some(output))
    }

    pub fn traces(&self, options: &ChatTracesOptions) -> rusqlite::Result<Value> {
        self.scoped_traces(options, false)
    }

    pub(crate) fn scoped_traces(
        &self,
        options: &ChatTracesOptions,
        session_only: bool,
    ) -> rusqlite::Result<Value> {
        if options.message_id.is_some() || options.call_id.is_some() {
            return self.tool_attempt(options);
        }
        let session = rows(self.db, "SELECT id,user_id AS userId,project_id AS projectId,name,project_path AS projectPath,status,created_at AS createdAt,last_active_at AS lastActiveAt FROM sessions WHERE id=?1 AND (?2 IS NULL OR user_id=?2) LIMIT 1", params![options.chat_id,options.user_id])?.into_iter().next();
        let mut messages = vec![];
        let mut threads = vec![];
        if session.is_some() && options.include_messages != Some(false) {
            messages = rows(
                self.db,
                "SELECT id,role,content,tool_calls AS toolCalls,segments,context_flow AS contextFlow,thinking,created_at AS createdAt FROM messages WHERE session_id=?1 ORDER BY created_at DESC LIMIT ?2",
                params![options.chat_id, limit(options.message_limit, 200, 1000)],
            )?;
            messages.reverse();
            for message in &mut messages {
                parse_field(
                    message,
                    "toolCalls",
                    options.include_tool_calls != Some(false),
                );
                parse_field(
                    message,
                    "segments",
                    options.include_tool_calls != Some(false),
                );
                parse_field(
                    message,
                    "contextFlow",
                    options.include_context_flow == Some(true),
                );
                if options.include_thinking != Some(true) {
                    message.as_object_mut().expect("row").remove("thinking");
                }
            }
        }
        let mut found = session.is_some();
        if (found && options.include_threads != Some(false)) || (!found && !session_only) {
            let lookup = if found { "session_id" } else { "id" };
            threads = rows(
                self.db,
                &format!(
                    "SELECT id,title,provider_id AS providerId,model,runtime_mode AS runtimeMode,kind,status,error,working_directory AS workingDirectory,branch,pr_url AS prUrl,pr_state AS prState,execution_node_name AS executionNodeName,created_at AS createdAt,updated_at AS updatedAt,completed_at AS completedAt FROM agent_threads WHERE {lookup}=?1 AND (?2 IS NULL OR user_id=?2) ORDER BY created_at ASC"
                ),
                params![options.chat_id, options.user_id],
            )?;
            found |= !threads.is_empty();
            if options.include_threads == Some(false) {
                threads.clear();
            }
            for thread in &mut threads {
                let mut activities = rows(
                    self.db,
                    "SELECT id,kind,summary,payload,created_at AS createdAt FROM agent_thread_activities WHERE thread_id=?1 ORDER BY created_at DESC LIMIT ?2",
                    params![
                        thread["id"].as_str(),
                        limit(options.activity_limit, 200, 2000)
                    ],
                )?;
                activities.reverse();
                for activity in &mut activities {
                    parse_field(activity, "payload", true);
                }
                thread["activities"] = json!(activities);
            }
        }
        let activities: usize = threads
            .iter()
            .map(|t| t["activities"].as_array().expect("activities").len())
            .sum();
        let mut result = json!({"chatId":options.chat_id,"found":found,"session":session,"counts":{"messages":messages.len(),"threads":threads.len(),"threadActivities":activities},"messages":messages,"threads":threads});
        if !session_only && !found && self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM team_rooms WHERE id=?1 AND (?2 IS NULL OR user_id=?2))",
            params![options.chat_id, options.user_id], |row| row.get::<_,bool>(0)
        ).unwrap_or(false) {
            result["notFoundHint"] = json!(format!(r#"'{}' is a team room, not a chat session. Use team.chat with action="get" and roomId="{}" (with optional limit/beforeId) to read team room messages."#, options.chat_id, options.chat_id));
        }
        Ok(result)
    }

    fn tool_attempt(&self, options: &ChatTracesOptions) -> rusqlite::Result<Value> {
        let unavailable = || {
            json!({
                "chatId":options.chat_id,
                "found":false,
                "notFoundHint":"The recorded tool attempt is unavailable in this chat."
            })
        };
        let (Some(owner), Some(message), Some(call)) = (
            options.user_id.as_deref(),
            options.message_id.as_deref(),
            options.call_id.as_deref(),
        ) else {
            return Ok(unavailable());
        };
        if options.include_messages == Some(false) || options.include_tool_calls == Some(false) {
            return Ok(unavailable());
        }
        let Some((attempt, created_at)) =
            self.retained_tool_attempt(&options.chat_id, owner, message, call)?
        else {
            return Ok(unavailable());
        };
        Ok(json!({
            "chatId":options.chat_id,
            "found":true,
            "messageId":message,
            "messageCreatedAt":created_at,
            "toolCall":attempt
        }))
    }

    pub(crate) fn retained_tool_attempt(
        &self,
        chat: &str,
        owner: &str,
        message: &str,
        call: &str,
    ) -> rusqlite::Result<Option<(Value, String)>> {
        if owner.is_empty()
            || message.is_empty()
            || message.len() > 512
            || call.is_empty()
            || call.len() > 512
        {
            return Ok(None);
        }
        let row: Option<(Option<String>, String)> = self
            .db
            .prepare_cached(
                "SELECT m.tool_calls, m.created_at
                 FROM messages m JOIN sessions s ON s.id=m.session_id
                 WHERE s.id=? AND s.user_id=? AND m.id=? AND s.status IS NOT 'deleted'",
            )?
            .query_row(params![chat, owner, message], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .optional()?;
        let Some((Some(recorded), created_at)) = row else {
            return Ok(None);
        };
        let Ok(Value::Array(calls)) = serde_json::from_str::<Value>(&recorded) else {
            return Ok(None);
        };
        let mut matches = calls
            .into_iter()
            .filter(|item| item["callId"].as_str() == Some(call));
        Ok(match (matches.next(), matches.next()) {
            (Some(attempt), None) => Some((attempt, created_at)),
            _ => None,
        })
    }
}
