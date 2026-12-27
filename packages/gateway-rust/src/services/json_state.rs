//! SQLite UI state. Ownership is enforced by the calling API, as in the reference.
//! Execute on the bounded database worker. Batch writes deliberately retain the
//! reference's per-entry persistence and partial-failure behavior.
use super::storage::{Storage, json_text};
use rusqlite::{Connection, OptionalExtension, params, params_from_iter, types::Value as SqlValue};
use serde_json::{Map, Value, json};

/// Server-owned queue history stored alongside session state for durable deduplication.
pub(crate) const CONSUMED_QUEUE_IDS_KEY: &str = "chat.consumedQueueIds";

#[derive(Clone, Copy)]
enum Scope {
    Session,
    Project,
}
impl Scope {
    fn table(self) -> &'static str {
        match self {
            Self::Session => "session_state",
            Self::Project => "project_state",
        }
    }
    fn column(self) -> &'static str {
        match self {
            Self::Session => "session_id",
            Self::Project => "project_id",
        }
    }
}
struct StateStore<'a> {
    storage: Storage<'a>,
    scope: Scope,
}
#[derive(Clone, Default)]
struct StateRows {
    own: Map<String, Value>,
    inherited: Map<String, Value>,
}
impl StateRows {
    fn insert(&mut self, key: String, value: Value) {
        if key == "__proto__" && !self.own.contains_key(&key) && !self.inherited.contains_key(&key)
        {
            match value {
                Value::Object(map) => self.inherited = map,
                Value::Null | Value::Array(_) => self.inherited.clear(),
                _ => {}
            }
        } else {
            self.own.insert(key, value);
        }
    }
    fn get(&self, key: &str) -> Option<&Value> {
        self.own.get(key).or_else(|| self.inherited.get(key))
    }
    fn contains_key(&self, key: &str) -> bool {
        self.get(key).is_some()
    }
}
fn parse(raw: Option<String>) -> Value {
    match raw {
        Some(s) if !s.is_empty() => serde_json::from_str(&s).unwrap_or(Value::String(s)),
        _ => Value::Null,
    }
}
fn index(key: &str) -> Option<u32> {
    key.parse::<u32>()
        .ok()
        .filter(|v| *v != u32::MAX && v.to_string() == key)
}
fn ordered(entries: &Map<String, Value>) -> Vec<(&String, &Value)> {
    let mut entries: Vec<_> = entries.iter().collect();
    entries.sort_by_key(|(key, _)| index(key).map(|v| (0, v)).unwrap_or((1, 0)));
    entries
}
impl StateStore<'_> {
    fn rows(&self, id: &str, keys: Option<&[String]>) -> rusqlite::Result<StateRows> {
        let mut sql = format!(
            "SELECT key,value FROM {} WHERE {}=?",
            self.scope.table(),
            self.scope.column()
        );
        let mut values = vec![SqlValue::Text(id.into())];
        if let Some(keys) = keys.filter(|k| !k.is_empty()) {
            sql.push_str(&format!(
                " AND key IN ({})",
                vec!["?"; keys.len()].join(",")
            ));
            values.extend(keys.iter().cloned().map(SqlValue::Text));
        }
        let mut query = self.storage.db.prepare(&sql)?;
        let rows = query.query_map(params_from_iter(values), |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
        })?;
        let mut result = StateRows::default();
        for row in rows {
            let (key, raw) = row?;
            // Model ordinary-object own/prototype data without constructing
            // executable prototypes. Legacy project migration consults both.
            result.insert(key, parse(raw));
        }
        Ok(result)
    }
    fn delete(&self, id: &str, key: &str) -> rusqlite::Result<()> {
        self.storage.db.execute(
            &format!(
                "DELETE FROM {} WHERE {}=? AND key=?",
                self.scope.table(),
                self.scope.column()
            ),
            params![id, key],
        )?;
        Ok(())
    }
    fn set(&self, id: &str, entries: &Map<String, Value>) -> rusqlite::Result<()> {
        let now = self.storage.now()?;
        for (key, value) in ordered(entries) {
            if value.is_null() {
                self.delete(id, key)?;
                continue;
            }
            let exists = self
                .storage
                .db
                .query_row(
                    &format!(
                        "SELECT 1 FROM {} WHERE {}=? AND key=? LIMIT 1",
                        self.scope.table(),
                        self.scope.column()
                    ),
                    params![id, key],
                    |_| Ok(()),
                )
                .optional()?
                .is_some();
            let raw = json_text(value);
            if exists {
                self.storage.db.execute(
                    &format!(
                        "UPDATE {} SET value=?,updated_at=? WHERE {}=? AND key=?",
                        self.scope.table(),
                        self.scope.column()
                    ),
                    params![raw, now, id, key],
                )?;
            } else {
                self.storage.db.execute(
                    &format!(
                        "INSERT INTO {}({},key,value,updated_at) VALUES(?,?,?,?)",
                        self.scope.table(),
                        self.scope.column()
                    ),
                    params![id, key, raw, now],
                )?;
            }
        }
        Ok(())
    }
}
/// Read one subscription snapshot, bounding the stored rows before decoding them.
pub(crate) fn browser_state_snapshot(
    db: &Connection,
    owner: &str,
    session_id: &str,
    budget: usize,
) -> rusqlite::Result<Option<Value>> {
    if owner.is_empty() {
        return Ok(None);
    }
    let tx = db.unchecked_transaction()?;
    let Some(session) = super::sessions::SessionService::new(&tx).get(session_id, Some(owner))?
    else {
        return Ok(None);
    };
    let project = match session.project_id {
        Some(id)
            if super::projects::ProjectService::new(&tx)
                .get(&id, Some(owner))?
                .is_some() =>
        {
            Some(id)
        }
        _ => None,
    };
    let budget = i64::try_from(budget).unwrap_or(i64::MAX);
    let stored_bytes = |scope: Scope, id: &str| -> rusqlite::Result<i64> {
        tx.query_row(
            &format!(
                "SELECT COALESCE(SUM(length(CAST(key AS BLOB)) +
                    COALESCE(length(CAST(value AS BLOB)), 0) + 32), 0)
                 FROM {} WHERE {} = ?",
                scope.table(),
                scope.column()
            ),
            [id],
            |row| row.get(0),
        )
    };
    let session_bytes = stored_bytes(Scope::Session, session_id)?;
    let project_bytes = match project.as_deref() {
        Some(id) => stored_bytes(Scope::Project, id)?,
        None => 0,
    };
    if session_bytes.saturating_add(project_bytes) > budget {
        return Ok(None);
    }

    let mut snapshot = SessionStateService::new(&tx).get(session_id, None)?;
    snapshot.remove("_project");
    snapshot.remove(CONSUMED_QUEUE_IDS_KEY);
    if let Some(id) = project {
        let state = ProjectStateService::new(&tx).get(&id, None)?;
        snapshot.insert("_project".into(), json!({"id": id, "state": state}));
    }
    tx.commit()?;
    Ok(Some(Value::Object(snapshot)))
}

/// Apply one browser update within the session owner's scope. A project mirror
/// uses the same ownership rule as the project-state HTTP endpoint.
pub(crate) fn set_browser_state(
    db: &Connection,
    owner: &str,
    session_id: &str,
    key: String,
    value: Value,
) -> rusqlite::Result<bool> {
    if owner.is_empty() || key == CONSUMED_QUEUE_IDS_KEY {
        return Ok(false);
    }
    let tx = db.unchecked_transaction()?;
    let Some(session) = super::sessions::SessionService::new(&tx).get(session_id, Some(owner))?
    else {
        return Ok(false);
    };
    if let Some(project_id) = session.project_id
        && matches!(key.as_str(), "project.layout" | "project.panel")
        && super::projects::ProjectService::new(&tx)
            .get(&project_id, Some(owner))?
            .is_some()
    {
        let state = ProjectStateService::new(&tx);
        let existing = state.get(&project_id, Some(&["project.ui".to_owned()]))?;
        let prior = &existing["project.ui"];
        let mut layout = prior["layout"].clone();
        let mut panel = prior["panel"].clone();
        if key == "project.panel" {
            panel = value.clone();
        } else if value.is_null() {
            layout = Value::Null;
        } else if let Some(update) = value.as_object() {
            let mut merged = layout.as_object().cloned().unwrap_or_default();
            merged.extend(update.clone());
            layout = Value::Object(merged);
        }
        state.set(
            &project_id,
            &Map::from_iter([(
                "project.ui".into(),
                json!({
                    "panel": panel,
                    "layout": layout,
                    "tabs": prior["tabs"],
                    "terminal": prior["terminal"],
                    "preview": prior["preview"],
                }),
            )]),
        )?;
    }
    SessionStateService::new(&tx).set(session_id, &Map::from_iter([(key, value)]))?;
    tx.commit()?;
    Ok(true)
}

pub struct SessionStateService<'a>(StateStore<'a>);
impl<'a> SessionStateService<'a> {
    pub fn new(db: &'a Connection) -> Self {
        Self(StateStore {
            storage: Storage { db, time: None },
            scope: Scope::Session,
        })
    }
    pub fn with_time(db: &'a Connection, now: &'a str) -> Self {
        Self(StateStore {
            storage: Storage {
                db,
                time: Some(now),
            },
            scope: Scope::Session,
        })
    }
    pub fn get(&self, id: &str, keys: Option<&[String]>) -> rusqlite::Result<Map<String, Value>> {
        let mut state = self.0.rows(id, keys)?.own;
        self.remove_delivered(id, &mut state)?;
        Ok(state)
    }
    pub fn get_by_key(&self, key: &str) -> rusqlite::Result<Vec<Value>> {
        self.0
            .storage
            .db
            .prepare("SELECT session_id,value,updated_at FROM session_state WHERE key=?")?
            .query_map([key], |r| {
                Ok(json!({"sessionId":r.get::<_,String>(0)?,"value":parse(r.get(1)?),"updatedAt":r.get::<_,String>(2)?}))
            })?
            .collect()
    }
    pub fn set(&self, id: &str, entries: &Map<String, Value>) -> rusqlite::Result<()> {
        if entries.contains_key(CONSUMED_QUEUE_IDS_KEY) || !entries.contains_key("queued_messages")
        {
            return self.0.set(id, entries);
        }
        let mut filtered = entries.clone();
        self.remove_delivered(id, &mut filtered)?;
        self.0.set(id, &filtered)
    }

    fn remove_delivered(&self, id: &str, state: &mut Map<String, Value>) -> rusqlite::Result<()> {
        use crate::routes::chat_queue::{QUEUE_KEY, consumed, id_of};
        let Some(queue) = state.get_mut(QUEUE_KEY).and_then(Value::as_array_mut) else {
            return Ok(());
        };
        if queue.is_empty() {
            return Ok(());
        }
        let db = self.0.storage.db;
        let mut delivered: std::collections::HashSet<String> =
            consumed(db, id)?.into_iter().collect();
        let unresolved: Vec<_> = queue
            .iter()
            .filter_map(|item| item.get("steerQueuedMessageId")?.as_str())
            .map(crate::text::js_trim)
            .filter(|key| !key.is_empty() && !delivered.contains(*key))
            .collect();
        // Pre-upgrade sessions can have receipts but no consumed-ID record.
        if !unresolved.is_empty() {
            let mut rows = db.prepare_cached(
                "SELECT DISTINCT json_extract(payload,'$.queuedMessageId') FROM session_events
                 WHERE session_id=? AND type IN ('rust.chat.stream','steering')
                 AND CASE WHEN json_valid(payload) THEN
                    (type='steering' OR json_extract(payload,'$.type')='steering')
                    AND json_extract(payload,'$.queuedMessageId') IN (SELECT value FROM json_each(?))
                 ELSE 0 END")?;
            for result in rows.query_map(params![id, json!(unresolved).to_string()], |row| {
                row.get::<_, String>(0)
            })? {
                let key = result?;
                delivered.insert(format!("steer-{key}"));
                delivered.insert(key);
            }
        }
        queue.retain(|entry| {
            let alias = entry.get("steerQueuedMessageId").and_then(Value::as_str);
            !id_of(entry)
                .into_iter()
                .chain(alias)
                .any(|key| delivered.contains(crate::text::js_trim(key)))
        });
        if queue.is_empty() {
            state.insert(QUEUE_KEY.into(), Value::Null);
        }
        Ok(())
    }
    pub fn delete_all(&self, id: &str) -> rusqlite::Result<()> {
        self.0
            .storage
            .db
            .execute("DELETE FROM session_state WHERE session_id=?", [id])?;
        Ok(())
    }
}
pub struct ProjectStateService<'a>(StateStore<'a>);
fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|n| n != 0.0),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}
impl<'a> ProjectStateService<'a> {
    pub fn new(db: &'a Connection) -> Self {
        Self(StateStore {
            storage: Storage { db, time: None },
            scope: Scope::Project,
        })
    }
    pub fn with_time(db: &'a Connection, now: &'a str) -> Self {
        Self(StateStore {
            storage: Storage {
                db,
                time: Some(now),
            },
            scope: Scope::Project,
        })
    }
    pub fn set(&self, id: &str, entries: &Map<String, Value>) -> rusqlite::Result<()> {
        self.0.set(id, entries)
    }
    pub fn get(&self, id: &str, keys: Option<&[String]>) -> rusqlite::Result<Map<String, Value>> {
        let mut result = self.0.rows(id, keys)?;
        if !result.get("project.ui").is_some_and(truthy)
            && keys.is_none_or(|k| k.iter().any(|k| k == "project.ui"))
        {
            let all = if keys.is_some_and(|k| !k.is_empty()) {
                self.0.rows(id, None)?
            } else {
                result.clone()
            };
            let legacy = [
                "project.panel",
                "project.tabs",
                "project.layout",
                "project.layout.mobile",
                "terminal.panel",
                "dev-preview.panel",
            ];
            if legacy.iter().any(|k| all.contains_key(k)) {
                let value = |k: &str| all.get(k).cloned().unwrap_or(Value::Null);
                let mut layout = value("project.layout");
                if layout.is_null() {
                    layout = value("project.layout.mobile");
                }
                let ui = json!({"panel":value("project.panel"),"tabs":value("project.tabs"),"layout":layout,"terminal":value("terminal.panel"),"preview":value("dev-preview.panel")});
                self.set(id, &Map::from_iter([("project.ui".into(), ui.clone())]))?;
                for key in legacy {
                    if all.contains_key(key) {
                        self.0.delete(id, key)?;
                    }
                }
                result.insert("project.ui".into(), ui);
            }
        }
        Ok(result.own)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repro_chat_reliability_session_state_prunes_delivered_steers() {
        let db = crate::db::open_database(std::path::Path::new(":memory:")).unwrap();
        crate::db::migrate_database(&db).unwrap();
        db.execute_batch(
            "INSERT INTO users(id,username,password_hash,created_at,updated_at) VALUES('u','u','pw','now','now');
             INSERT INTO sessions(id,user_id,created_at,last_active_at,status) VALUES('s','u','now','now','active');
             INSERT INTO session_events(session_id,log_id,type,payload,created_at)
             VALUES('s',1,'rust.chat.stream','{\"type\":\"steering\",\"queuedMessageId\":\"steer-event-2\",\"message\":\"hi\"}',0);",
        )
        .unwrap();
        let svc = SessionStateService::new(&db);
        svc.set(
            "s",
            &Map::from_iter([(
                CONSUMED_QUEUE_IDS_KEY.to_owned(),
                json!(["steer-consumed-1"]),
            )]),
        )
        .unwrap();
        svc.set(
            "s",
            &Map::from_iter([(
                "queued_messages".to_owned(),
                json!([
                    {"id":"steer-consumed-1","content":"already consumed"},
                    {"id":"q-2","content":"already delivered by receipt","pendingSteer":true,"steerQueuedMessageId":"steer-event-2"},
                    {"id":"q-keep","content":"still queued"}
                ]),
            )]),
        )
        .unwrap();
        let state = svc.get("s", Some(&["queued_messages".to_owned()])).unwrap();
        let items = state["queued_messages"]
            .as_array()
            .expect("remaining queue array");
        assert_eq!(items.len(), 1, "delivered steers must be pruned: {items:?}");
        assert_eq!(items[0]["id"], "q-keep");
    }
}
