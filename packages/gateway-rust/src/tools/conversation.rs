//! Native persisted-conversation tool adapters. Run on the bounded database worker.
//! The caller supplies authenticated context; caller input cannot override it.
use super::list_preview::{ellipsize_text, format_ellipsed_list};
use crate::{
    contracts::bounded_json::Utf16Text,
    db::worker::{DatabaseWorker, OperationError},
    services::{
        chat_traces::{ChatTracesOptions, ChatTracesService},
        projects::ProjectService,
        session_search::{SessionSearchOptions, SessionSearchResult, SessionSearchService},
        sessions::SessionService,
    },
    tools::{core_io::HostError, memory_tools::MemoryToolResult},
};
use rusqlite::{Connection, params};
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

// Detached adapter fixtures exercise ranking and recovery without a live registry.
#[cfg(test)]
pub(crate) enum ConversationScope {
    OwnerHistory { current_chat: Option<String> },
    CurrentChat(String),
}

pub(crate) async fn execute_bound(
    db: &DatabaseWorker,
    name: String,
    mut input: Value,
    owner: String,
    session: String,
    session_only: bool,
    authorize: impl FnOnce(&Connection, &str, &str) -> rusqlite::Result<bool> + Send + 'static,
) -> Result<MemoryToolResult, HostError> {
    if session_only {
        restrict_to_session(&name, &mut input, &session)
            .map_err(|message| HostError::Error(message.into()))?;
    }
    db.run(move |conn| {
        let read = conn.unchecked_transaction()?;
        if !authorize(&read, &owner, &session)? {
            return Err("Invalid history caller".into());
        }
        let restrict_context = !session_only
            && (SessionService::new(&read).isolated_context(&session)?
                || crate::runtime::chat_store::fresh_context_pending(&read, &owner, &session)?);
        if restrict_context {
            restrict_to_session(&name, &mut input, &session)?;
        }
        let session_only = session_only || restrict_context;
        read_snapshot(&read, name, input, owner, session_only, Some(session))
    })
    .await
    .map_err(|_| HostError::Error("Could not read conversation history".into()))
}

#[cfg(test)]
pub(crate) async fn execute_mounted(
    db: &DatabaseWorker,
    name: String,
    mut input: Value,
    owner: String,
    scope: ConversationScope,
) -> Result<MemoryToolResult, HostError> {
    if owner.is_empty() {
        return Err(HostError::Error(
            "Conversation tools require an authenticated owner".into(),
        ));
    }
    let (session_only, current_chat) = match scope {
        ConversationScope::CurrentChat(session) => {
            restrict_to_session(&name, &mut input, &session)
                .map_err(|message| HostError::Error(message.into()))?;
            (true, Some(session))
        }
        ConversationScope::OwnerHistory { current_chat } => (false, current_chat),
    };
    db.run(move |conn| {
        let read = conn.unchecked_transaction()?;
        read_snapshot(&read, name, input, owner, session_only, current_chat)
    })
    .await
    .map_err(|_| HostError::Error("Could not read conversation history".into()))
}

fn read_snapshot(
    read: &rusqlite::Transaction<'_>,
    name: String,
    input: Value,
    owner: String,
    session_only: bool,
    current_chat: Option<String>,
) -> Result<MemoryToolResult, OperationError> {
    let context = ToolContext {
        user_id: Some(owner),
    };
    match name.as_str() {
        "session.search" => {
            let options: SessionSearchOptions = serde_json::from_value(input)?;
            let project = if let Some((session, owner)) =
                current_chat.as_deref().zip(context.user_id.as_deref())
                && options.session_id.is_none()
                && options.thread_id.is_none()
                && let Some(project_id) = SessionService::new(read)
                    .get(session, Some(owner))?
                    .and_then(|chat| chat.project_id)
            {
                ProjectService::new(read).get_accessible(&project_id, owner)?
            } else {
                None
            };
            let mut result = search_with_project(
                read,
                options,
                &context,
                project.as_ref().map(|project| project.id.as_str()),
                current_chat.as_deref(),
            )?;
            // The live registry uses JSON values and needs valid string boundaries.
            for row in &mut result.data.results {
                row.content = Utf16Text::from(String::from_utf16_lossy(&row.content.0));
                row.snippet = Utf16Text::from(String::from_utf16_lossy(&row.snippet.0));
            }
            mounted_result(result)
        }
        "chat.traces" => mounted_result(scoped_traces(
            read,
            serde_json::from_value(input)?,
            &context,
            session_only,
            current_chat.as_deref(),
        )?),
        _ => Err("Unknown conversation tool".into()),
    }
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
    input: SessionSearchOptions,
    context: &ToolContext,
) -> rusqlite::Result<ToolResult<SearchData>> {
    search_with_project(db, input, context, None, None)
}

fn search_with_project(
    db: &Connection,
    mut input: SessionSearchOptions,
    context: &ToolContext,
    project_id: Option<&str>,
    bound_session: Option<&str>,
) -> rusqlite::Result<ToolResult<SearchData>> {
    input.user_id = context.user_id.clone();
    let results =
        SessionSearchService::new(db).search_prefer_project(&input, project_id, bound_session)?;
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
            let date = if input.user_evidence {
                format!("{} ", r.created_at)
            } else {
                String::new()
            };
            let mut line = units(&format!("• {date}[{kind} \"{title}\"] "));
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
    scoped_traces(db, input, context, false, None)
}

fn scoped_traces(
    db: &Connection,
    mut input: ChatTracesOptions,
    context: &ToolContext,
    session_only: bool,
    bound_session: Option<&str>,
) -> rusqlite::Result<ToolResult<Value>> {
    input.user_id = context.user_id.clone();
    let private_source: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sessions s
           WHERE s.isolated_context=1 AND (?2 IS NULL OR s.id<>?2)
             AND (s.id=?1 OR EXISTS(
               SELECT 1 FROM agent_threads t WHERE t.id=?1 AND t.session_id=s.id
             )))",
        params![input.chat_id, bound_session],
        |row| row.get(0),
    )?;
    let result = if private_source {
        json!({"found":false})
    } else {
        ChatTracesService::new(db).scoped_traces(&input, session_only)?
    };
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
    if result["toolCall"].is_object() {
        return Ok(ToolResult {
            ok: true,
            message: units("Recovered the retained tool attempt."),
            data: result,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{db, routes::auth::AuthState};
    use std::path::Path;

    #[tokio::test]
    async fn native_session_search_prefers_only_verified_current_project_matches() {
        let db = db::open_database(Path::new(":memory:")).unwrap();
        db::migrate_database(&db).unwrap();
        db.execute_batch(
            "INSERT INTO users (id,username,password_hash,created_at,updated_at)
             VALUES ('owner','owner','fixture','1','1'),('foreign','foreign','fixture','1','1');
             INSERT INTO projects (id,user_id,title,node_id,created_at,last_active_at,status)
             VALUES ('active-project','owner','Active','gateway','1','1','active'),
                    ('other-project','owner','Other','gateway','1','1','active'),
                    ('private-project','foreign','Private','gateway','1','1','active');
             INSERT INTO sessions(id,user_id,project_id,created_at,last_active_at,status)
             VALUES ('current','owner','active-project','1','1','active'),
                    ('prior','owner','active-project','1','1','active'),
                    ('unrelated','owner','other-project','1','1','active'),
                    ('unverified','owner','private-project','1','1','active'),
                    ('foreign-chat','foreign','active-project','1','1','active');
             INSERT INTO messages(id,session_id,role,content,created_at)
             VALUES ('old-decision','prior','user','migration guide','2025-01-01'),
                    ('recent-1','unrelated','user','migration guide','2026-01-01'),
                    ('recent-2','unrelated','user','migration guide','2026-01-02'),
                    ('recent-3','unrelated','user','migration guide','2026-01-03'),
                    ('unverified-message','unverified','user','migration guide','2024-01-01'),
                    ('foreign-message','foreign-chat','user','migration guide','2026-01-04');
             INSERT INTO agent_threads(id,user_id,session_id,title,provider_id,created_at,updated_at)
             VALUES ('prior-worker','owner','prior','Prior worker','fixture','1','1'),
                    ('other-worker','owner','unrelated','Other worker','fixture','1','1'),
                    ('foreign-worker','foreign','prior','Foreign worker','fixture','1','1');
             INSERT INTO agent_thread_activities(id,thread_id,kind,summary,created_at)
             VALUES ('prior-activity','prior-worker','message','migration guide','2025-01-02'),
                    ('other-activity','other-worker','message','migration guide','2026-01-02'),
                    ('foreign-activity','foreign-worker','message','migration guide','2026-01-04');",
        )
        .unwrap();
        let auth = AuthState::new(db, "fixture-secret".into()).unwrap();
        let worker = auth.worker();
        let search = |scope, input| {
            execute_mounted(
                &worker,
                "session.search".into(),
                input,
                "owner".into(),
                scope,
            )
        };
        let owner_history = |session: &str| ConversationScope::OwnerHistory {
            current_chat: Some(session.to_owned()),
        };
        let ids = |result: MemoryToolResult| {
            result.data.unwrap()["results"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| row["id"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        };

        let selected = search(
            owner_history("current"),
            json!({"query":"migration guide","limit":2,"userId":"foreign","projectId":"other-project"}),
        )
        .await
        .unwrap();
        assert_eq!(ids(selected), ["prior-activity", "old-decision"]);
        let evidence = json!({"query":"migration guide","userEvidence":true,"limit":2,"userId":"foreign","projectId":"other-project"});
        let own = search(owner_history("current"), evidence.clone())
            .await
            .unwrap();
        let first = &own.data.as_ref().unwrap()["results"][0];
        assert_eq!(first["snippet"], "migration guide");
        assert_eq!(first["createdAt"], "2025-01-01");
        assert!(first.get("content").is_none() && first.get("sessionName").is_none());
        assert_eq!(ids(own), ["old-decision", "recent-3"]);
        let bounded = search(ConversationScope::CurrentChat("prior".into()), evidence)
            .await
            .unwrap();
        assert_eq!(ids(bounded), ["old-decision"]);
        let filled = search(
            owner_history("current"),
            json!({"query":"migration guide","limit":10}),
        )
        .await
        .unwrap();
        assert_eq!(
            ids(filled),
            [
                "prior-activity",
                "old-decision",
                "recent-3",
                "other-activity",
                "recent-2",
                "recent-1",
                "unverified-message"
            ]
        );

        for chat in ["unverified", "foreign-chat", "missing"] {
            let legacy = search(
                owner_history(chat),
                json!({"query":"migration guide","limit":2}),
            )
            .await
            .unwrap();
            assert_eq!(ids(legacy), ["recent-3", "other-activity"]);
        }
        let exact_chat = search(
            owner_history("current"),
            json!({"query":"migration guide","sessionId":"unrelated","limit":1}),
        )
        .await
        .unwrap();
        assert_eq!(ids(exact_chat), ["recent-3"]);
        let exact_thread = search(
            owner_history("current"),
            json!({"query":"migration guide","threadId":"other-worker","includeMessages":false,"limit":1}),
        )
        .await
        .unwrap();
        assert_eq!(ids(exact_thread), ["other-activity"]);
        let exact_foreign = search(
            owner_history("current"),
            json!({"query":"migration guide","sessionId":"foreign-chat"}),
        )
        .await
        .unwrap();
        assert!(ids(exact_foreign).is_empty());

        let restricted = search(
            ConversationScope::CurrentChat("prior".into()),
            json!({"query":"migration guide"}),
        )
        .await
        .unwrap();
        assert_eq!(ids(restricted), ["prior-activity", "old-decision"]);
        assert!(
            search(
                ConversationScope::CurrentChat("prior".into()),
                json!({"query":"migration guide","sessionId":"unrelated"}),
            )
            .await
            .is_err()
        );
        auth.shutdown().await.unwrap();
    }
}
