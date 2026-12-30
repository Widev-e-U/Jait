//! Queued chat messages. A send that arrives while a chat turn runs waits in the session's
//! `queued_messages` state, and the next turn start picks it up. The consumed-id record keeps a
//! stale client snapshot from bringing back an entry that already ran. The reference is the
//! queue code in `packages/gateway/src/routes/chat.ts` (`parseQueuedChatMessages`, consumed ids).
use super::chat::TurnSelection;
use crate::{
    services::json_state::{CONSUMED_QUEUE_IDS_KEY, SessionStateService},
    text::js_trim,
};
use serde_json::{Map, Value, json};
use std::collections::HashSet;

/// Session-state key of the queue. Clients read and write it through the session state routes.
pub(crate) const QUEUE_KEY: &str = "queued_messages";
/// Node keeps this many consumed ids per session.
const MAX_CONSUMED_IDS: usize = 100;

/// The entries Node keeps: objects whose `content` is a string that is not blank, unless the entry
/// carries attachments. The first string-content entry reserves its nonempty id, even if blank.
/// Entries are kept as written.
pub(crate) fn parse(raw: Option<&Value>) -> Vec<Value> {
    let Some(entries) = raw.and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    entries
        .iter()
        .filter(|entry| {
            let Some(content) = entry.get("content").and_then(Value::as_str) else {
                return false;
            };
            if id_of(entry).is_some_and(|id| !seen.insert(id.to_owned())) {
                return false;
            }
            !js_trim(content).is_empty() || has_attachments(entry)
        })
        .cloned()
        .collect()
}

pub(crate) fn has_attachments(entry: &Value) -> bool {
    entry
        .get("attachments")
        .and_then(Value::as_array)
        .is_some_and(|items| !items.is_empty())
        || entry["displaySegments"].as_array().is_some_and(|rows| {
            rows.iter().any(|r| {
                matches!(r["type"].as_str(), Some("attachment" | "image")) && r["data"].is_string()
            })
        })
}

pub(crate) fn id_of(entry: &Value) -> Option<&str> {
    entry
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
}

pub(crate) fn is_parked_steer(entry: &Value) -> bool {
    entry.get("pendingSteer") == Some(&Value::Bool(true))
}

/// Rejoining a send also requires the same originals, in the same order.
pub(crate) fn same_send(
    entry: &Value,
    content: &str,
    uploads: &crate::runtime::chat_attachments::Uploads,
    persona: Option<&str>,
) -> bool {
    // The reference queue parser omits non-string persona IDs. This only
    // compares stored entries. A new send still validates explicit selections.
    if entry["personaAgentId"].as_str() != persona {
        return false;
    }
    if persona.is_none() && uploads.is_empty() {
        return same_text(entry, content);
    }
    entry["content"]
        .as_str()
        .is_some_and(|text| js_trim(text) == js_trim(content))
        && crate::runtime::chat_attachments::Uploads::parse(entry).as_ref() == Some(uploads)
}

/// A plain send matches trimmed text only when the entry has no uploads or persona.
pub(crate) fn same_text(entry: &Value, content: &str) -> bool {
    !has_attachments(entry)
        && entry
            .get("personaAgentId")
            .and_then(Value::as_str)
            .is_none()
        && entry
            .get("content")
            .and_then(Value::as_str)
            .is_some_and(|text| js_trim(text) == js_trim(content))
}

/// Drops entries whose ids were already consumed. A stale client snapshot can re-introduce them.
pub(crate) fn without_consumed(queue: Vec<Value>, consumed: &[String]) -> Vec<Value> {
    queue
        .into_iter()
        .filter(|entry| id_of(entry).is_none_or(|id| !consumed.iter().any(|known| known == id)))
        .collect()
}

/// The consumed ids in arrival order; the oldest fall off past the limit.
pub(crate) fn consumed_ids(raw: Option<&Value>) -> Vec<String> {
    let mut ids: Vec<String> = raw
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let excess = ids.len().saturating_sub(MAX_CONSUMED_IDS);
    ids.drain(..excess);
    ids
}

pub(crate) fn remember(consumed: &mut Vec<String>, id: &str) {
    forget(consumed, id);
    consumed.push(id.to_owned());
    let excess = consumed.len().saturating_sub(MAX_CONSUMED_IDS);
    consumed.drain(..excess);
}

pub(crate) fn forget(consumed: &mut Vec<String>, id: &str) {
    consumed.retain(|known| known != id);
}

/// A new queue entry. It keeps the id the client named, if any, so a later send or drain can
/// recognize it, and otherwise gets a gateway id. The choices the send carried are stored with it,
/// so the drain replays the turn the user asked for.
pub(crate) fn new_entry(
    id: Option<&str>,
    content: &str,
    selection: &TurnSelection,
    display_segments: Option<&Value>,
) -> Value {
    let queued_at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as u64);
    let mut entry = Map::new();
    entry.insert(
        "id".into(),
        json!(id.map_or_else(|| format!("q-{}", uuid::Uuid::new_v4()), str::to_owned)),
    );
    entry.insert("content".into(), json!(content));
    entry.insert("queuedAt".into(), json!(queued_at));
    entry.insert("personaAgentId".into(), json!(selection.persona.id()));
    if let Some(provider) = &selection.provider {
        entry.insert("provider".into(), json!(provider));
    }
    if let Some(model) = &selection.model {
        entry.insert("model".into(), json!(model));
    }
    if let Some(effort) = &selection.reasoning_effort {
        entry.insert("reasoningEffort".into(), json!(effort));
    }
    if let Some(style) = &selection.response_style {
        entry.insert("responseStyle".into(), json!(style));
    }
    if selection.ask_mode {
        entry.insert("mode".into(), json!("ask"));
    }
    if let Some(runtime_mode) = selection.runtime_mode {
        entry.insert(
            "runtimeMode".into(),
            serde_json::to_value(runtime_mode).unwrap_or(Value::Null),
        );
    }
    if let Some(segments) = display_segments {
        entry.insert("displaySegments".into(), segments.clone());
    }
    Value::Object(entry)
}

/// Keep the active owner check and the queue operation in one SQLite snapshot.
/// A cached turn controller or a surviving user account alone is insufficient.
pub(super) fn owned_transaction<'a>(
    db: &'a rusqlite::Connection,
    owner: &str,
    session: &str,
) -> rusqlite::Result<Option<rusqlite::Transaction<'a>>> {
    if owner.is_empty() {
        return Ok(None);
    }
    let tx = db.unchecked_transaction()?;
    let active: bool = tx
        .prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM sessions WHERE id=?1 AND user_id=?2 AND status='active')",
        )?
        .query_row([session, owner], |row| row.get(0))?;
    Ok(active.then_some(tx))
}

/// A queued send may have awaited persona selection since loading the project.
pub(super) fn same_project(
    tx: &rusqlite::Transaction<'_>,
    session: &str,
    project_id: Option<&str>,
    project_path: Option<&str>,
) -> rusqlite::Result<bool> {
    tx.query_row(
        "SELECT project_id IS ?2 AND project_path IS ?3 FROM sessions WHERE id=?1",
        rusqlite::params![session, project_id, project_path],
        |row| row.get(0),
    )
}

/// Return success only after queue and consumed IDs are both durable.
pub(super) fn commit(
    tx: rusqlite::Transaction<'_>,
    session: &str,
    queue: &[Value],
    consumed: &[String],
) -> rusqlite::Result<()> {
    write(&tx, session, queue, consumed)?;
    tx.commit()
}

/// The consumed ids of a session, read on the database worker.
pub(crate) fn consumed(db: &rusqlite::Connection, session: &str) -> rusqlite::Result<Vec<String>> {
    let state =
        SessionStateService::new(db).get(session, Some(&[CONSUMED_QUEUE_IDS_KEY.to_owned()]))?;
    Ok(consumed_ids(state.get(CONSUMED_QUEUE_IDS_KEY)))
}

/// The validated queue and the consumed ids of a session, read on the database worker.
pub(crate) fn read(
    db: &rusqlite::Connection,
    session: &str,
) -> rusqlite::Result<(Vec<Value>, Vec<String>)> {
    let state = SessionStateService::new(db).get(
        session,
        Some(&[QUEUE_KEY.to_owned(), CONSUMED_QUEUE_IDS_KEY.to_owned()]),
    )?;
    Ok((
        parse(state.get(QUEUE_KEY)),
        consumed_ids(state.get(CONSUMED_QUEUE_IDS_KEY)),
    ))
}

/// Writes the queue (cleared when empty) and the consumed ids in one state update.
pub(crate) fn store(
    db: &rusqlite::Connection,
    session: &str,
    queue: &[Value],
    consumed: &[String],
) -> rusqlite::Result<()> {
    commit(db.unchecked_transaction()?, session, queue, consumed)
}

pub(crate) fn write(
    tx: &rusqlite::Transaction<'_>,
    session: &str,
    queue: &[Value],
    consumed: &[String],
) -> rusqlite::Result<()> {
    let mut entries = Map::new();
    entries.insert(
        QUEUE_KEY.to_owned(),
        if queue.is_empty() {
            Value::Null
        } else {
            Value::Array(queue.to_vec())
        },
    );
    entries.insert(CONSUMED_QUEUE_IDS_KEY.to_owned(), json!(consumed));
    SessionStateService::new(tx)
        .set(session, &entries)
        .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_authority_matches_active_owner_and_exact_project() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        crate::db::migrate_database(&db).unwrap();
        db.execute_batch(
            "INSERT INTO sessions(id,user_id,created_at,last_active_at,status,project_path)
            VALUES('chat','owner','now','now','active','/project'),
            ('blank','','now','now','active',NULL);",
        )
        .unwrap();
        for (owner, session) in [("", "blank"), ("other", "chat"), ("owner", "missing")] {
            assert!(owned_transaction(&db, owner, session).unwrap().is_none());
        }
        let tx = owned_transaction(&db, "owner", "chat").unwrap().unwrap();
        assert!(same_project(&tx, "chat", None, Some("/project")).unwrap());
        assert!(!same_project(&tx, "chat", None, Some("/moved")).unwrap());
        assert!(!same_project(&tx, "chat", Some("old"), Some("/project")).unwrap());
        assert!(!same_project(&tx, "chat", None, None).unwrap());
        commit(
            tx,
            "chat",
            &[json!({"id":"first","content":"one"})],
            &["done".into()],
        )
        .unwrap();
        db.execute("UPDATE sessions SET status='archived' WHERE id='chat'", [])
            .unwrap();
        assert!(owned_transaction(&db, "owner", "chat").unwrap().is_none());
        assert_eq!(
            read(&db, "chat").unwrap(),
            (
                vec![json!({"id":"first","content":"one"})],
                vec!["done".to_owned()]
            )
        );
    }

    #[test]
    fn parse_keeps_node_entries_and_drops_blank_or_repeated_ones() {
        let raw = json!([
            {"id": "a", "content": "first"},
            {"id": "a", "content": "repeat"},
            {"id": "b", "content": "   "},
            "not an object",
            {"id": "d", "content": "with upload", "attachments": [{"name": "x"}]},
            {"content": "no id"},
        ]);
        let parsed = parse(Some(&raw));
        let contents: Vec<&str> = parsed
            .iter()
            .filter_map(|entry| entry["content"].as_str())
            .collect();
        assert_eq!(contents, ["first", "with upload", "no id"]);
    }

    #[test]
    fn parse_reserves_nonempty_ids_before_dropping_blank_content() {
        let raw = json!([
            {"id":"blank-first","content":"  "},
            {"id":"blank-first","content":"replacement"},
            {"id":"invalid-first","content":42},
            {"id":"invalid-first","content":"first string"},
            {"id":"","content":"empty id one"},
            {"id":"","content":"empty id two"},
        ]);
        assert_eq!(
            parse(Some(&raw)),
            vec![
                json!({"id":"invalid-first","content":"first string"}),
                json!({"id":"","content":"empty id one"}),
                json!({"id":"","content":"empty id two"}),
            ]
        );
    }

    #[test]
    fn a_send_matches_an_entry_by_trimmed_text_and_never_one_with_uploads() {
        let plain = json!({"id": "a", "content": " follow up "});
        let upload = json!({"id": "b", "content": "follow up", "attachments": [{"name": "x"}]});
        assert!(same_text(&plain, "follow up"));
        assert!(!same_text(&upload, "follow up"));
        for persona in [json!("saved-agent"), json!("")] {
            let entry = json!({"content":"follow up","personaAgentId":persona});
            assert!(!same_text(&entry, "follow up"));
        }
        for persona in [Value::Null, json!(42)] {
            let entry = json!({"content":"follow up","personaAgentId":persona});
            assert!(same_text(&entry, "follow up"));
            assert!(same_send(&entry, "follow up", &Default::default(), None));
            assert!(!same_send(
                &entry,
                "follow up",
                &Default::default(),
                Some("agent")
            ));
        }
    }

    #[test]
    fn consumed_entries_are_filtered_out_of_a_stale_snapshot() {
        let queue = vec![
            json!({"id": "a", "content": "x"}),
            json!({"content": "no id"}),
        ];
        let kept = without_consumed(queue, &["a".to_owned()]);
        assert_eq!(kept, vec![json!({"content": "no id"})]);
    }

    #[test]
    fn consumed_ids_keep_the_newest_hundred_in_order() {
        let raw = json!((0..150).map(|i| i.to_string()).collect::<Vec<_>>());
        let ids = consumed_ids(Some(&raw));
        assert_eq!(ids.len(), 100);
        assert_eq!(ids.first().map(String::as_str), Some("50"));
        assert_eq!(ids.last().map(String::as_str), Some("149"));
        let mut consumed = ids;
        remember(&mut consumed, "50");
        assert_eq!(consumed.last().map(String::as_str), Some("50"));
        assert_eq!(consumed.len(), 100);
    }

    #[test]
    fn a_new_entry_keeps_the_client_id_and_the_choices_it_was_sent_with() {
        let selection = TurnSelection {
            temporary_context: None,
            provider: None,
            model: Some("configured-model".into()),
            reasoning_effort: Some("medium".into()),
            response_style: Some("caveman".into()),
            ask_mode: true,
            swarm_mode: false,
            plan_mode: false,
            operator_acp: false,
            terminal_node: None,
            routed_backend: None,
            routed_label: None,
            persona: Default::default(),
            handoff: None,
            assigned_check: None,
            thread_execution: false,
            runtime_mode: None,
        };
        let segments = json!([{"type": "text", "text": "again"}]);
        let entry = new_entry(Some("q-client"), "again", &selection, Some(&segments));
        assert_eq!(entry["id"], "q-client");
        assert_eq!(entry["model"], "configured-model");
        assert_eq!(entry["reasoningEffort"], "medium");
        assert_eq!(entry["mode"], "ask");
        assert_eq!(entry["responseStyle"], "caveman");
        assert_eq!(entry["displaySegments"], segments);
        assert!(entry.get("provider").is_none());
        let generated = new_entry(None, "again", &TurnSelection::default(), None);
        assert!(id_of(&generated).is_some_and(|id| id.starts_with("q-")));
        assert!(generated.get("model").is_none());
        assert!(generated.get("displaySegments").is_none());
    }
}
