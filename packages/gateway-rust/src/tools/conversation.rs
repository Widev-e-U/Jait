//! Native persisted-conversation tool adapters. Run on the bounded database worker.
//! The caller supplies authenticated context; caller input cannot override it.
use super::list_preview::{ellipsize_text, format_ellipsed_list};
use crate::{
    contracts::bounded_json::Utf16Text,
    db::worker::{DatabaseWorker, OperationError},
    services::{
        chat_traces::{ChatTracesOptions, ChatTracesService},
        session_search::{SessionSearchOptions, SessionSearchResult, SessionSearchService},
    },
    tools::{core_io::HostError, memory_tools::MemoryToolResult},
};
use rusqlite::Connection;
use serde::Serialize;
use serde_json::{Value, json};
use std::sync::LazyLock;
#[derive(Default)]
pub struct ToolContext {
    pub user_id: Option<String>,
}
#[derive(Serialize)]
pub struct ToolResult<T> {
    pub ok: bool,
    pub message: Utf16Text,
    pub data: T,
}
#[derive(Serialize)]
pub struct SearchData {
    pub results: Vec<SessionSearchResult>,
}
pub fn metadata() -> &'static Value {
    static DEFINITIONS: LazyLock<Value> = LazyLock::new(|| {
        serde_json::from_str(include_str!("conversation-metadata.json"))
            .expect("embedded tool definitions")
    });
    &DEFINITIONS
}
pub(crate) fn definitions() -> [&'static Value; 2] {
    let definitions = metadata();
    [&definitions["search"], &definitions["traces"]]
}

/// A project worker may inspect the conversation it was attached to.
pub(crate) fn restrict_to_session(
    name: &str,
    input: &mut Value,
    session: &str,
) -> Result<(), &'static str> {
    let field = match name {
        "session.search" => "sessionId",
        "chat.traces" => "chatId",
        _ => return Err("Unknown conversation tool"),
    };
    let args = input
        .as_object_mut()
        .ok_or("Expected conversation tool arguments")?;
    if args
        .get(field)
        .is_some_and(|target| target.as_str() != Some(session))
    {
        return Err("This worker can only inspect its current conversation");
    }
    args.insert(field.into(), Value::String(session.into()));
    Ok(())
}

pub(crate) async fn execute_mounted(
    db: &DatabaseWorker,
    name: String,
    mut input: Value,
    owner: String,
    restricted_session: Option<String>,
) -> Result<MemoryToolResult, HostError> {
    if owner.is_empty() {
        return Err(HostError::Error(
            "Conversation tools require an authenticated owner".into(),
        ));
    }
    let session_only = restricted_session.is_some();
    if let Some(session) = restricted_session {
        restrict_to_session(&name, &mut input, &session)
            .map_err(|message| HostError::Error(message.into()))?;
    }
    db.run(move |conn| {
        let context = ToolContext {
            user_id: Some(owner),
        };
        match name.as_str() {
            "session.search" => {
                let mut result = session_search(conn, serde_json::from_value(input)?, &context)?;
                // The live registry uses JSON values and needs valid string boundaries.
                for row in &mut result.data.results {
                    row.content = Utf16Text::from(String::from_utf16_lossy(&row.content.0));
                    row.snippet = Utf16Text::from(String::from_utf16_lossy(&row.snippet.0));
                }
                mounted_result(result)
            }
            "chat.traces" => mounted_result(scoped_traces(
                conn,
                serde_json::from_value(input)?,
                &context,
                session_only,
            )?),
            _ => Err("Unknown conversation tool".into()),
        }
    })
    .await
    .map_err(|_| HostError::Error("Could not read conversation history".into()))
}

fn mounted_result<T: Serialize>(result: ToolResult<T>) -> Result<MemoryToolResult, OperationError> {
    Ok(MemoryToolResult {
        ok: json!(result.ok),
        message: Utf16Text::from(String::from_utf16_lossy(&result.message.0)),
        data: Some(serde_json::to_value(result.data)?),
        change_fields: None,
    })
}

fn units(value: &str) -> Utf16Text {
    Utf16Text(value.encode_utf16().collect())
}
fn text(value: &Value) -> String {
    value
        .as_str()
        .map(String::from)
        .unwrap_or_else(|| value.to_string())
}
fn nullish(value: Option<&Value>) -> Option<&Value> {
    value.filter(|v| !v.is_null())
}
pub fn session_search(
    db: &Connection,
    mut input: SessionSearchOptions,
    context: &ToolContext,
) -> rusqlite::Result<ToolResult<SearchData>> {
    input.user_id = context.user_id.clone();
    let results = SessionSearchService::new(db).search(&input)?;
    let lines = results
        .iter()
        .map(|r| {
            let (kind, title) = if r.source == "thread_activity" {
                (
                    "thread",
                    nullish(r.thread_title.as_ref())
                        .map(text)
                        .or_else(|| r.thread_id.clone())
                        .unwrap_or("?".into()),
                )
            } else {
                (
                    "chat",
                    nullish(r.session_name.as_ref())
                        .or_else(|| nullish(Some(&r.session_id)))
                        .map(text)
                        .unwrap_or("?".into()),
                )
            };
            let mut line = units(&format!("• [{kind} \"{title}\"] "));
            line.0.extend(ellipsize_text(&r.snippet.0, Some(120.0)).0);
            line
        })
        .collect::<Vec<_>>();
    let mut message = units(&format!(
        "Found {} prior conversation result(s)",
        results.len()
    ));
    if lines.is_empty() {
        message.0.push(46);
    } else {
        message.0.extend([58, 10]);
        message.0.extend(format_ellipsed_list(&lines, None).0);
    }
    Ok(ToolResult {
        ok: true,
        message,
        data: SearchData { results },
    })
}
pub fn chat_traces(
    db: &Connection,
    input: ChatTracesOptions,
    context: &ToolContext,
) -> rusqlite::Result<ToolResult<Value>> {
    scoped_traces(db, input, context, false)
}

fn scoped_traces(
    db: &Connection,
    mut input: ChatTracesOptions,
    context: &ToolContext,
    session_only: bool,
) -> rusqlite::Result<ToolResult<Value>> {
    input.user_id = context.user_id.clone();
    let result = ChatTracesService::new(db).scoped_traces(&input, session_only)?;
    if result["found"] != true {
        let suffix = if context.user_id.as_deref().is_some_and(|s| !s.is_empty()) {
            " accessible to this user"
        } else {
            ""
        };
        return Ok(ToolResult {
            ok: false,
            message: result["notFoundHint"]
                .as_str()
                .map(units)
                .unwrap_or_else(|| {
                    units(&format!(
                        "No chat or thread found for id '{}'{}.",
                        input.chat_id, suffix
                    ))
                }),
            data: json!({"chatId":input.chat_id,"found":false}),
        });
    }
    let lines = result["threads"]
        .as_array()
        .into_iter()
        .flatten()
        .take(6)
        .map(|t| {
            let model = t["model"]
                .as_str()
                .filter(|v| !v.is_empty())
                .map(|v| format!(" · {v}"))
                .unwrap_or_default();
            units(&format!(
                "• [{}] {}{model} — {}",
                text(&t["status"]),
                text(&t["kind"]),
                text(&t["title"])
            ))
        })
        .collect::<Vec<_>>();
    let counts = &result["counts"];
    let mut message = if result["session"].is_null() && counts["threads"] == 1 {
        units(&format!(
            "Thread {}: {} thread activit(ies).",
            input.chat_id, counts["threadActivities"]
        ))
    } else {
        units(&format!(
            "Chat {}: {} message(s), {} thread(s), {} thread activit(ies).",
            input.chat_id, counts["messages"], counts["threads"], counts["threadActivities"]
        ))
    };
    if !lines.is_empty() {
        message.0.extend("\nThreads:\n".encode_utf16());
        message.0.extend(format_ellipsed_list(&lines, None).0);
    }
    Ok(ToolResult {
        ok: true,
        message,
        data: result,
    })
}
