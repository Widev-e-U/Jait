//! Session persistence. Call on the database worker; HTTP adapters authorize callers.
use rusqlite::{Connection, OptionalExtension, params, params_from_iter};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json, value::RawValue};
// Preserve JSON.parse/Object.assign insertion order, including raw UTF-16
// strings; numeric property names are serialized first in ECMAScript order.
#[derive(Default)]
struct RawObject(Vec<(String, Box<RawValue>)>);
impl RawObject {
    fn new() -> Self {
        Self::default()
    }
    fn insert(&mut self, key: String, value: Box<RawValue>) {
        if let Some(entry) = self.0.iter_mut().find(|(k, _)| *k == key) {
            entry.1 = value;
        } else {
            self.0.push((key, value));
        }
    }
    fn remove(&mut self, key: &str) -> Option<Box<RawValue>> {
        self.0
            .iter()
            .position(|(k, _)| k == key)
            .map(|i| self.0.remove(i).1)
    }
}
impl FromIterator<(String, Box<RawValue>)> for RawObject {
    fn from_iter<T: IntoIterator<Item = (String, Box<RawValue>)>>(iter: T) -> Self {
        let mut object = Self::new();
        for (key, value) in iter {
            object.insert(key, value);
        }
        object
    }
}
impl Serialize for RawObject {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut fields = self.0.iter().collect::<Vec<_>>();
        fields.sort_by_key(|(key, _)| {
            key.parse::<u32>()
                .ok()
                .filter(|v| *v != u32::MAX && v.to_string() == *key)
                .map(|v| (0, v))
                .unwrap_or((1, 0))
        });
        let mut map = serializer.serialize_map(Some(fields.len()))?;
        for (key, value) in fields {
            map.serialize_entry(key, value)?;
        }
        map.end()
    }
}
impl<'de> Deserialize<'de> for RawObject {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ObjectVisitor;
        impl<'de> serde::de::Visitor<'de> for ObjectVisitor {
            type Value = RawObject;
            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a JSON object")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Self::Value, A::Error> {
                let mut object = RawObject::new();
                while let Some((key, value)) = map.next_entry::<String, Box<RawValue>>()? {
                    object.insert(key, value);
                }
                Ok(object)
            }
        }
        deserializer.deserialize_map(ObjectVisitor)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SessionRecord {
    pub id: String,
    pub user_id: Option<String>,
    pub project_id: Option<String>,
    #[serde(default)]
    pub shared_with_project: bool,
    pub name: Option<String>,
    pub project_path: Option<String>,
    pub created_at: String,
    pub last_active_at: String,
    pub viewed_at: Option<String>,
    pub status: Option<String>,
    pub metadata: Option<String>,
}
impl SessionRecord {
    /// A personal chat chooses its own node. Neither a stale local path nor
    /// conflicting legacy metadata may turn a remote chat into local access.
    pub(crate) fn execution_node_id(&self) -> Option<String> {
        let raw = self.metadata.as_deref()?;
        let Ok(Value::Object(metadata)) = serde_json::from_str::<Value>(raw) else {
            return None;
        };
        let node = metadata
            .get("chat")
            .and_then(Value::as_object)
            .and_then(|chat| chat.get("nodeId"))
            .or_else(|| metadata.get("nodeId"));
        match node {
            Some(Value::String(node)) if !node.trim().is_empty() && node != "gateway" => {
                Some(node.clone())
            }
            _ => None,
        }
    }

    pub(crate) fn has_local_node(&self) -> bool {
        let Some(raw) = &self.metadata else {
            return true;
        };
        let Ok(Value::Object(metadata)) = serde_json::from_str::<Value>(raw) else {
            return false;
        };
        let gateway = |id: &Value| id.is_null() || id.as_str() == Some("gateway");
        if !metadata.get("nodeId").is_none_or(gateway) {
            return false;
        }
        match metadata.get("chat") {
            None | Some(Value::Null) => true,
            Some(Value::Object(chat)) => chat.get("nodeId").is_none_or(gateway),
            _ => false,
        }
    }

    pub(crate) fn allows_local_execution(
        &self,
        db: &Connection,
        owner: &str,
    ) -> rusqlite::Result<bool> {
        Ok(self.has_local_node()
            && super::projects::local_execution_allowed(db, owner, self.project_id.as_deref())?)
    }
}
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CreateSession {
    pub user_id: Option<String>,
    pub project_id: Option<String>,
    pub name: Option<String>,
    pub project_path: Option<String>,
    pub metadata: Option<Map<String, Value>>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AgentChatSummary {
    id: String,
    created_at: String,
    last_active_at: String,
    viewed_at: Option<String>,
    metadata: Option<String>,
    preview: Option<String>,
}
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LiveSnapshot {
    pub persona: Option<String>,
    pub content: String,
    pub tool_calls: Option<String>,
    pub segments: Option<String>,
    pub thinking: Option<String>,
}
#[derive(Default)]
pub struct SessionFilter<'a> {
    pub status: Option<&'a str>,
    pub user_id: Option<&'a str>,
    pub project_id: Option<&'a str>,
    pub personal_only: bool,
    pub limit: Option<f64>,
}
pub(crate) const COLUMNS: &str = "id,user_id,project_id,name,project_path,created_at,last_active_at,viewed_at,status,metadata,shared_with_project";
pub(crate) fn record(row: &rusqlite::Row<'_>) -> rusqlite::Result<SessionRecord> {
    Ok(SessionRecord {
        id: row.get(0)?,
        user_id: row.get(1)?,
        project_id: row.get(2)?,
        name: row.get(3)?,
        project_path: row.get(4)?,
        created_at: row.get(5)?,
        last_active_at: row.get(6)?,
        viewed_at: row.get(7)?,
        status: row.get(8)?,
        metadata: row.get(9)?,
        shared_with_project: row.get(10)?,
    })
}
fn nonempty(value: Option<&str>) -> Option<&str> {
    value.filter(|v| !v.is_empty())
}
pub(crate) enum ForkKind {
    Manual,
    Question,
    Side,
}

pub struct SessionService<'a> {
    db: &'a Connection,
    time: Option<&'a str>,
}
impl<'a> SessionService<'a> {
    pub fn new(db: &'a Connection) -> Self {
        Self { db, time: None }
    }
    pub fn with_time(db: &'a Connection, now: &'a str) -> Self {
        Self {
            db,
            time: Some(now),
        }
    }
    fn now(&self) -> rusqlite::Result<String> {
        Ok(match self.time {
            Some(v) => v.to_owned(),
            None => chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        })
    }
    fn millis(&self, value: &str) -> rusqlite::Result<Option<i64>> {
        Ok(crate::services::subscription_usage_fetchers::js_date_parse(
            value,
        ))
    }
    fn iso(&self, millis: i64) -> rusqlite::Result<String> {
        use chrono::Datelike;
        let date =
            chrono::DateTime::from_timestamp_millis(millis).ok_or(rusqlite::Error::InvalidQuery)?;
        let year = date.year();
        let year = if (0..=9999).contains(&year) {
            format!("{year:04}")
        } else {
            format!("{year:+07}")
        };
        Ok(format!("{year}{}", date.format("-%m-%dT%H:%M:%S%.3fZ")))
    }
    pub fn create(&self, data: CreateSession) -> rusqlite::Result<SessionRecord> {
        let id = crate::db::identifiers::uuidv7().to_string();
        self.insert(id, data)
    }

    /// The provider, tool authority and history share the sessions store.
    /// Worker executions have a reserved identity that chat APIs cannot open.
    pub(crate) fn create_thread_execution(
        &self,
        data: CreateSession,
        runtime_mode: Option<&str>,
    ) -> rusqlite::Result<SessionRecord> {
        let id = format!("thread-run-{}", crate::db::identifiers::uuidv7());
        self.insert_with_mode(id, data, runtime_mode)
    }

    fn insert(&self, id: String, data: CreateSession) -> rusqlite::Result<SessionRecord> {
        let now = self.now()?;
        let name = data.name.unwrap_or_else(|| "New Chat".into());
        let metadata = data.metadata.map(|v| Value::Object(v).to_string());
        self.db
            .prepare_cached("INSERT INTO sessions(id,user_id,project_id,name,project_path,created_at,last_active_at,viewed_at,status,metadata) VALUES(?,?,?,?,?,?,?,?,'active',?)")?
            .execute(params![id,data.user_id,data.project_id,name,data.project_path,now,now,now,metadata])?;
        Ok(SessionRecord {
            id,
            user_id: data.user_id,
            project_id: data.project_id,
            shared_with_project: false,
            name: Some(name),
            project_path: data.project_path,
            created_at: now.clone(),
            last_active_at: now.clone(),
            viewed_at: Some(now),
            status: Some("active".into()),
            metadata,
        })
    }
    /// Create a session and save its requested posture as UI state in the same transaction.
    pub fn create_with_runtime_mode(
        &self,
        data: CreateSession,
        runtime_mode: Option<&str>,
    ) -> rusqlite::Result<SessionRecord> {
        self.insert_with_mode(
            crate::db::identifiers::uuidv7().to_string(),
            data,
            runtime_mode,
        )
    }

    fn insert_with_mode(
        &self,
        id: String,
        data: CreateSession,
        runtime_mode: Option<&str>,
    ) -> rusqlite::Result<SessionRecord> {
        let Some(mode @ ("supervised" | "full-access")) = runtime_mode else {
            return self.insert(id, data);
        };
        let tx = self
            .db
            .is_autocommit()
            .then(|| self.db.unchecked_transaction())
            .transpose()?;
        let session = self.insert(id, data)?;
        super::json_state::SessionStateService::with_time(self.db, &session.created_at).set(
            &session.id,
            &Map::from_iter([("chat.providerRuntimeMode".into(), json!(mode))]),
        )?;
        if let Some(tx) = tx {
            tx.commit()?;
        }
        Ok(session)
    }
    pub(crate) fn list_agent_chats(&self, user: &str) -> rusqlite::Result<Vec<AgentChatSummary>> {
        let mut statement = self.db.prepare(
            "SELECT s.id, s.created_at, s.last_active_at, s.viewed_at, s.metadata,
                    (SELECT substr(trim(m.content), 1, 240) FROM messages m
                     WHERE m.session_id = s.id AND m.role IN ('user', 'assistant')
                       AND trim(m.content) <> ''
                     ORDER BY m.created_at DESC, m.id DESC LIMIT 1)
             FROM persona_agents p
             JOIN sessions s ON s.id = json_extract(p.data, '$.chatSessionId')
             WHERE s.id NOT GLOB 'thread-run-*' AND p.user_id = ?1 AND s.user_id = ?1 AND s.status = 'active'",
        )?;
        statement
            .query_map([user], |row| {
                Ok(AgentChatSummary {
                    id: row.get(0)?,
                    created_at: row.get(1)?,
                    last_active_at: row.get(2)?,
                    viewed_at: row.get(3)?,
                    metadata: row.get(4)?,
                    preview: row.get(5)?,
                })
            })?
            .collect()
    }

    /// Active chats that were touched after the user last saw them and whose loop is not running
    /// (`isSessionUnread` in packages/shared/src/session-unread.ts).
    pub fn count_unread(&self, user: &str) -> rusqlite::Result<u64> {
        // Canonical UTC ISO-8601 (`YYYY-MM-DDTHH:MM:SS.fffZ`) sorts identically by bytes and epoch ms.
        fn canonical_utc_iso(s: &str) -> bool {
            let b = s.as_bytes();
            b.len() == 24
                && b[4] == b'-'
                && b[7] == b'-'
                && b[10] == b'T'
                && b[13] == b':'
                && b[16] == b':'
                && b[19] == b'.'
                && b[23] == b'Z'
                && b[0..4].iter().all(u8::is_ascii_digit)
                && b[5..7].iter().all(u8::is_ascii_digit)
                && b[8..10].iter().all(u8::is_ascii_digit)
                && b[11..13].iter().all(u8::is_ascii_digit)
                && b[14..16].iter().all(u8::is_ascii_digit)
                && b[17..19].iter().all(u8::is_ascii_digit)
                && b[20..23].iter().all(u8::is_ascii_digit)
        }
        fn text_ref<'r>(
            row: &'r rusqlite::Row<'r>,
            col: usize,
        ) -> rusqlite::Result<Option<&'r str>> {
            match row.get_ref(col)? {
                rusqlite::types::ValueRef::Null => Ok(None),
                rusqlite::types::ValueRef::Text(bytes) => {
                    std::str::from_utf8(bytes).map(Some).map_err(|e| {
                        rusqlite::Error::FromSqlConversionFailure(
                            col,
                            rusqlite::types::Type::Text,
                            Box::new(e),
                        )
                    })
                }
                other => Err(rusqlite::Error::InvalidColumnType(
                    col,
                    "TEXT".into(),
                    other.data_type(),
                )),
            }
        }
        let mut statement = self.db.prepare_cached(
            "SELECT last_active_at,viewed_at,created_at,metadata FROM sessions WHERE id NOT GLOB 'thread-run-*' AND user_id=?1 AND status='active'",
        )?;
        let mut rows = statement.query([user])?;
        let mut count = 0u64;
        while let Some(row) = rows.next()? {
            let Some(last_str) = text_ref(row, 0)? else {
                continue;
            };
            let viewed = text_ref(row, 1)?.filter(|v| !v.is_empty());
            let created = text_ref(row, 2)?.filter(|v| !v.is_empty());
            let baseline = match viewed {
                Some(v) => Some(v),
                None => created,
            };
            let unread = match baseline {
                None => {
                    crate::services::subscription_usage_fetchers::js_date_parse(last_str).is_some()
                }
                Some(base_str) => {
                    if canonical_utc_iso(last_str) && canonical_utc_iso(base_str) {
                        last_str > base_str
                    } else {
                        let Some(last) =
                            crate::services::subscription_usage_fetchers::js_date_parse(last_str)
                        else {
                            continue;
                        };
                        crate::services::subscription_usage_fetchers::js_date_parse(base_str)
                            .is_some_and(|b| last > b)
                    }
                }
            };
            if !unread {
                continue;
            }
            let metadata = text_ref(row, 3)?;
            let running = metadata
                .filter(|raw| raw.contains("\"loop\""))
                .and_then(|raw| crate::services::chat_loops::read_chat_loop(Some(raw)))
                .is_some_and(|l| l.status == "running");
            if !running {
                count += 1;
            }
        }
        Ok(count)
    }
    pub fn get(&self, id: &str, user: Option<&str>) -> rusqlite::Result<Option<SessionRecord>> {
        const SQL_BY_ID_USER: &str = "SELECT id,user_id,project_id,name,project_path,created_at,last_active_at,viewed_at,status,metadata,shared_with_project FROM sessions WHERE id=?1 AND user_id=?2";
        const SQL_BY_ID: &str = "SELECT id,user_id,project_id,name,project_path,created_at,last_active_at,viewed_at,status,metadata,shared_with_project FROM sessions WHERE id=?1";
        match nonempty(user) {
            Some(user) => self
                .db
                .prepare_cached(SQL_BY_ID_USER)?
                .query_row(params![id, user], record)
                .optional(),
            None => self
                .db
                .prepare_cached(SQL_BY_ID)?
                .query_row([id], record)
                .optional(),
        }
    }
    pub(crate) fn isolated_context(&self, id: &str) -> rusqlite::Result<bool> {
        self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM sessions WHERE id=?1 AND isolated_context=1)",
            [id],
            |row| row.get(0),
        )
    }

    pub(crate) fn mark_context_isolated(&self, id: &str, owner: &str) -> rusqlite::Result<()> {
        let changed = self.db.execute(
            "UPDATE sessions SET isolated_context=1 WHERE id=?1 AND user_id=?2",
            params![id, owner],
        )?;
        if changed != 1 || !self.isolated_context(id)? {
            return Err(rusqlite::Error::QueryReturnedNoRows);
        }
        Ok(())
    }

    pub fn count(&self, status: Option<&str>) -> rusqlite::Result<u64> {
        match nonempty(status) {
            Some(status) => self
                .db
                .prepare_cached(
                    "SELECT count(*) FROM sessions WHERE id NOT GLOB 'thread-run-*' AND status=?1",
                )?
                .query_row([status], |r| r.get::<_, i64>(0).map(|n| n as u64)),
            None => self
                .db
                .prepare_cached("SELECT count(*) FROM sessions WHERE id NOT GLOB 'thread-run-*'")?
                .query_row([], |r| r.get::<_, i64>(0).map(|n| n as u64)),
        }
    }
    pub fn list(&self, filter: SessionFilter<'_>) -> rusqlite::Result<Vec<SessionRecord>> {
        let limit = filter
            .limit
            .filter(|v| v.is_finite() && *v >= 1.0)
            .map(|v| v.floor() as i64)
            .unwrap_or(-1);
        let status = nonempty(filter.status);
        let user_id = nonempty(filter.user_id);
        // Dispatch common index-backed combinations directly so SQLite uses
        // idx_sessions_user_status(user_id, status, last_active_at DESC) without a temp sort.
        const SQL_UID_ST: &str = "SELECT id,user_id,project_id,name,project_path,created_at,last_active_at,viewed_at,status,metadata,shared_with_project FROM sessions WHERE id NOT GLOB 'thread-run-*' AND user_id=?1 AND status=?2 ORDER BY last_active_at DESC LIMIT ?3";
        const SQL_UID_ST_PERSONAL: &str = "SELECT id,user_id,project_id,name,project_path,created_at,last_active_at,viewed_at,status,metadata,shared_with_project FROM sessions WHERE id NOT GLOB 'thread-run-*' AND user_id=?1 AND status=?2 AND project_id IS NULL ORDER BY last_active_at DESC LIMIT ?3";
        const SQL_UID: &str = "SELECT id,user_id,project_id,name,project_path,created_at,last_active_at,viewed_at,status,metadata,shared_with_project FROM sessions WHERE id NOT GLOB 'thread-run-*' AND user_id=?1 ORDER BY last_active_at DESC LIMIT ?2";
        const SQL_UID_ST_PID: &str = "SELECT id,user_id,project_id,name,project_path,created_at,last_active_at,viewed_at,status,metadata,shared_with_project FROM sessions WHERE id NOT GLOB 'thread-run-*' AND user_id=?1 AND status=?2 AND project_id=?3 ORDER BY last_active_at DESC LIMIT ?4";
        const SQL_GENERIC: &str = "SELECT id,user_id,project_id,name,project_path,created_at,last_active_at,viewed_at,status,metadata,shared_with_project FROM sessions WHERE id NOT GLOB 'thread-run-*' AND (?1 IS NULL OR status=?1) AND (?2 IS NULL OR user_id=?2) AND (?3 IS NULL OR project_id=?3) AND (?4=0 OR project_id IS NULL) ORDER BY last_active_at DESC LIMIT ?5";
        match (user_id, status, filter.project_id, filter.personal_only) {
            (Some(uid), Some(st), None, false) => {
                let mut stmt = self.db.prepare_cached(SQL_UID_ST)?;
                stmt.query_map(params![uid, st, limit], record)?.collect()
            }
            (Some(uid), Some(st), None, true) => {
                let mut stmt = self.db.prepare_cached(SQL_UID_ST_PERSONAL)?;
                stmt.query_map(params![uid, st, limit], record)?.collect()
            }
            (Some(uid), None, None, false) => {
                let mut stmt = self.db.prepare_cached(SQL_UID)?;
                stmt.query_map(params![uid, limit], record)?.collect()
            }
            (Some(uid), Some(st), Some(pid), false) => {
                let mut stmt = self.db.prepare_cached(SQL_UID_ST_PID)?;
                stmt.query_map(params![uid, st, pid, limit], record)?
                    .collect()
            }
            _ => {
                let mut statement = self.db.prepare_cached(SQL_GENERIC)?;
                statement
                    .query_map(
                        params![
                            status,
                            user_id,
                            filter.project_id,
                            filter.personal_only,
                            limit
                        ],
                        record,
                    )?
                    .collect()
            }
        }
    }
    pub fn last_active(&self, user: Option<&str>) -> rusqlite::Result<Option<SessionRecord>> {
        Ok(self
            .list(SessionFilter {
                status: Some("active"),
                user_id: user,
                limit: Some(1.0),
                ..Default::default()
            })?
            .into_iter()
            .next())
    }
    pub(crate) fn create_voice_chat(&self, owner: &str) -> rusqlite::Result<SessionRecord> {
        self.create(CreateSession {
            user_id: Some(owner.to_owned()),
            name: Some("GPT Live".into()),
            metadata: Some(Map::from_iter([("source".into(), json!("gpt-live"))])),
            ..Default::default()
        })
    }

    /// Save a voice turn with its speech timestamp while keeping ownership and
    /// status checks in the same transaction as the write.
    pub(crate) fn append_voice_transcript(
        &self,
        chat_id: Option<&str>,
        owner: &str,
        message: crate::voice_assistant::TranscriptMessage,
    ) -> rusqlite::Result<Option<SessionRecord>> {
        use crate::voice_assistant::TranscriptRole;

        let tx = self.db.unchecked_transaction()?;
        let session = match chat_id {
            Some(id) => {
                let Some(session) = self.get(id, Some(owner))?.filter(|session| {
                    session.status.as_deref() == Some("active")
                        && session.project_id.is_none()
                        && !session.shared_with_project
                }) else {
                    return Ok(None);
                };
                session
            }
            None => self.create_voice_chat(owner)?,
        };
        let author = (message.role == TranscriptRole::User).then_some(owner);
        let context_flow = message
            .handoff_provider
            .as_deref()
            .filter(|provider| !provider.is_empty())
            .map(|provider| json!({"provider": provider, "rounds": []}).to_string());
        tx.execute(
            "INSERT INTO messages(id,session_id,role,content,context_flow,created_at,author_user_id) VALUES(?,?,?,?,?,?,?)",
            params![message.identity.id, session.id, message.role.as_str(),
                message.content, context_flow, message.identity.created_at, author],
        )?;
        self.touch(&session.id)?;
        let updated = self.get(&session.id, Some(owner))?;
        tx.commit()?;
        Ok(updated)
    }

    /// Mirrors `SessionService.recentProviderUsage`: assistant replies over the last 90 days
    /// grouped by `usage_provider`, ordered by count descending, latest reply descending, id.
    pub(crate) fn recent_provider_usage(
        &self,
        user_id: &str,
        now_ms: i64,
    ) -> rusqlite::Result<Vec<(String, i64, String)>> {
        let since = self.iso(now_ms - 90 * 86_400_000)?;
        let mut statement = self.db.prepare(
            "SELECT m.usage_provider, COUNT(*), MAX(m.created_at)
             FROM messages m
             INNER JOIN sessions s ON s.id = m.session_id
             WHERE s.user_id = ?1 AND m.role = 'assistant' AND m.created_at >= ?2
             GROUP BY m.usage_provider
             HAVING typeof(m.usage_provider) = 'text'
             ORDER BY COUNT(*) DESC, MAX(m.created_at) DESC, m.usage_provider",
        )?;
        let rows = statement.query_map(params![user_id, since], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?;
        rows.collect()
    }

    /// Mirrors `SessionService.recentChatMessages`: most recent user/assistant messages in
    /// chronological order for an owner-scoped chat.
    pub(crate) fn recent_chat_messages(
        &self,
        session_id: &str,
        owner: &str,
        limit: i64,
    ) -> rusqlite::Result<Vec<Value>> {
        if self.get(session_id, Some(owner))?.is_none() {
            return Ok(Vec::new());
        }
        let mut statement = self.db.prepare(
            "SELECT role, content, created_at FROM (
                SELECT role, content, created_at, id FROM messages
                WHERE session_id = ?1 AND role IN ('user', 'assistant')
                ORDER BY created_at DESC, id DESC LIMIT ?2
             ) ORDER BY created_at ASC, id ASC",
        )?;
        let rows = statement.query_map(params![session_id, limit], |row| {
            Ok(json!({
                "role": row.get::<_, String>(0)?,
                "content": row.get::<_, String>(1)?,
                "createdAt": row.get::<_, String>(2)?,
            }))
        })?;
        rows.collect()
    }

    pub fn touch(&self, id: &str) -> rusqlite::Result<()> {
        self.touch_and_get_activity(id).map(|_| ())
    }

    pub(crate) fn touch_and_get_activity(&self, id: &str) -> rusqlite::Result<String> {
        let previous: Option<String> = self
            .db
            .prepare_cached("SELECT last_active_at FROM sessions WHERE id=?1")?
            .query_row([id], |row| row.get(0))
            .optional()?;
        let now = self.millis(&self.now()?)?.expect("valid clock");
        let parsed = previous.as_deref().map(|v| self.millis(v)).transpose()?;
        if parsed == Some(None) {
            return Err(rusqlite::Error::InvalidQuery);
        }
        let next = match parsed.flatten() {
            Some(last) if last >= now => last + 1,
            _ => now,
        };
        let activity = self.iso(next)?;
        self.db
            .prepare_cached("UPDATE sessions SET last_active_at=?1 WHERE id=?2")?
            .execute(params![activity, id])?;
        Ok(activity)
    }
    pub fn mark_viewed(
        &self,
        id: &str,
        user: Option<&str>,
        observed: Option<&str>,
    ) -> rusqlite::Result<()> {
        let existing: Option<(String, Option<String>)> = match nonempty(user) {
            Some(user) => self
                .db
                .prepare_cached(
                    "SELECT last_active_at, viewed_at FROM sessions WHERE id=?1 AND user_id=?2",
                )?
                .query_row(params![id, user], |row| Ok((row.get(0)?, row.get(1)?)))
                .optional()?,
            None => self
                .db
                .prepare_cached("SELECT last_active_at, viewed_at FROM sessions WHERE id=?1")?
                .query_row([id], |row| Ok((row.get(0)?, row.get(1)?)))
                .optional()?,
        };
        let Some((last_active_at, viewed_at)) = existing else {
            return Ok(());
        };
        let Some(last) = self.millis(&last_active_at)? else {
            return Err(rusqlite::Error::InvalidQuery);
        };
        let Some(observed) = observed
            .map(|v| self.millis(v))
            .transpose()?
            .unwrap_or(Some(last))
        else {
            return Ok(());
        };
        let next = last.min(observed);
        let previous = viewed_at
            .as_deref()
            .map(|v| self.millis(v))
            .transpose()?
            .flatten();
        if previous.is_some_and(|v| v >= next) {
            return Ok(());
        }
        self.db
            .prepare_cached(
                "UPDATE sessions SET viewed_at=?1 WHERE id=?2 AND (?3 IS NULL OR user_id=?3)",
            )?
            .execute(params![self.iso(next)?, id, nonempty(user)])?;
        Ok(())
    }
    pub fn set_status(&self, id: &str, status: &str, user: Option<&str>) -> rusqlite::Result<()> {
        self.db.execute(
            "UPDATE sessions SET status=?1 WHERE id=?2 AND (?3 IS NULL OR user_id=?3)",
            params![status, id, nonempty(user)],
        )?;
        Ok(())
    }
    pub fn project_status(
        &self,
        project: &str,
        operation: &str,
        user: Option<&str>,
    ) -> rusqlite::Result<()> {
        let (next, condition) = match operation {
            "archive" => ("archived", "status='active'"),
            "restore" => ("active", "status='archived'"),
            "delete" => ("deleted", "status!='deleted'"),
            _ => return Err(rusqlite::Error::InvalidQuery),
        };
        self.db.execute(&format!("UPDATE sessions SET status=?1 WHERE project_id=?2 AND (?3 IS NULL OR user_id=?3) AND {condition}"),params![next,project,nonempty(user)])?;
        Ok(())
    }
    /// JSON object keys model omitted vs null patch fields without conflating them.
    pub fn update(
        &self,
        id: &str,
        data: &Map<String, Value>,
        user: Option<&str>,
    ) -> rusqlite::Result<()> {
        let mut assignments = vec![];
        let mut values: Vec<rusqlite::types::Value> = vec![];
        for (key, column) in [
            ("name", "name"),
            ("metadata", "metadata"),
            ("projectPath", "project_path"),
            ("projectId", "project_id"),
        ] {
            if let Some(value) = data.get(key) {
                assignments.push(format!("{column}=?"));
                values.push(if key == "metadata" {
                    value.to_string().into()
                } else {
                    match value {
                        Value::Null => rusqlite::types::Value::Null,
                        Value::String(v) => v.clone().into(),
                        _ => return Err(rusqlite::Error::InvalidQuery),
                    }
                });
            }
        }
        if assignments.is_empty() {
            return Ok(());
        }
        values.push(id.to_string().into());
        values.push(
            nonempty(user)
                .map(|v| v.to_string().into())
                .unwrap_or(rusqlite::types::Value::Null),
        );
        let n = values.len();
        self.db.execute(
            &format!(
                "UPDATE sessions SET {} WHERE id=?{} AND (?{n} IS NULL OR user_id=?{n})",
                assignments.join(","),
                n - 1
            ),
            params_from_iter(values),
        )?;
        Ok(())
    }
    pub fn move_to_project(
        &self,
        id: &str,
        project: Option<&str>,
        path: Option<&str>,
        user: Option<&str>,
    ) -> rusqlite::Result<Option<SessionRecord>> {
        self.db.execute(
            "UPDATE sessions SET shared_with_project=0 WHERE id=?1 AND (?2 IS NULL OR user_id=?2)",
            params![id, nonempty(user)],
        )?;
        self.update(
            id,
            json!({"projectId":project,"projectPath":path})
                .as_object()
                .expect("object"),
            user,
        )?;
        self.get(id, user)
    }
    fn metadata(&self, id: &str, user: Option<&str>) -> rusqlite::Result<Option<Box<RawValue>>> {
        let Some(session) = self.get(id, user)? else {
            return Ok(None);
        };
        Ok(Some(
            session
                .metadata
                .as_deref()
                .and_then(|v| serde_json::from_str(v).ok())
                .unwrap_or_else(|| raw_json("{}")),
        ))
    }
    fn write_metadata(
        &self,
        id: &str,
        metadata: &RawValue,
        user: Option<&str>,
    ) -> rusqlite::Result<()> {
        self.db.execute(
            "UPDATE sessions SET metadata=?1 WHERE id=?2 AND (?3 IS NULL OR user_id=?3)",
            params![metadata.get(), id, nonempty(user)],
        )?;
        Ok(())
    }
    pub fn update_chat_selection(
        &self,
        id: &str,
        selection: &Map<String, Value>,
        user: Option<&str>,
    ) -> rusqlite::Result<()> {
        let Some(mut metadata) = self.metadata(id, user)? else {
            return Ok(());
        };
        let mut chat = raw_chat(&metadata)?;
        for key in ["provider", "model", "reasoningEffort", "nodeId"] {
            if let Some(value) = selection.get(key) {
                chat.insert(key.into(), raw_json(&value.to_string()));
            }
        }
        raw_property(
            &mut metadata,
            "chat",
            raw_json(&serde_json::to_string(&chat).expect("JSON object")),
        )?;
        self.write_metadata(id, &metadata, user)
    }
    pub fn update_chat_error(
        &self,
        id: &str,
        error: Option<&str>,
        user: Option<&str>,
    ) -> rusqlite::Result<()> {
        // Fast path: clearing error on a session with no metadata or no recorded error fields.
        if error.filter(|v| !v.is_empty()).is_none() {
            let raw: Option<Option<String>> = match nonempty(user) {
                Some(user) => self
                    .db
                    .prepare_cached("SELECT metadata FROM sessions WHERE id=?1 AND user_id=?2")?
                    .query_row(params![id, user], |r| r.get(0))
                    .optional()?,
                None => self
                    .db
                    .prepare_cached("SELECT metadata FROM sessions WHERE id=?1")?
                    .query_row([id], |r| r.get(0))
                    .optional()?,
            };
            let Some(Some(text)) = raw else {
                return Ok(());
            };
            if !text.contains("lastError") {
                return Ok(());
            }
        }
        let Some(mut metadata) = self.metadata(id, user)? else {
            return Ok(());
        };
        let mut chat = raw_chat(&metadata)?;
        if let Some(error) = error.filter(|v| !v.is_empty()) {
            // JavaScript slices UTF-16 code units, including a possible lone surrogate.
            let units = error.encode_utf16().take(500).collect::<Vec<_>>();
            let mut encoded = String::from("\"");
            for ch in char::decode_utf16(units) {
                match ch {
                    Ok(ch) => {
                        let quoted = serde_json::to_string(&ch.to_string()).expect("string");
                        encoded.push_str(&quoted[1..quoted.len() - 1]);
                    }
                    Err(e) => encoded.push_str(&format!("\\u{:04x}", e.unpaired_surrogate())),
                }
            }
            encoded.push('"');
            chat.insert("lastError".into(), raw_json(&encoded));
            chat.insert(
                "lastErrorAt".into(),
                raw_json(&serde_json::to_string(&self.now()?).expect("time")),
            );
        } else {
            let cleared_error = chat.remove("lastError").is_some();
            let cleared_at = chat.remove("lastErrorAt").is_some();
            if !cleared_error && !cleared_at {
                return Ok(());
            }
        }
        raw_property(
            &mut metadata,
            "chat",
            raw_json(&serde_json::to_string(&chat).expect("JSON object")),
        )?;
        self.write_metadata(id, &metadata, user)
    }
    pub fn fork(
        &self,
        source_id: &str,
        user: &str,
        live: Option<&LiveSnapshot>,
    ) -> rusqlite::Result<Option<SessionRecord>> {
        self.fork_with_kind(source_id, user, ForkKind::Question, live)
    }

    pub(crate) fn fork_with_kind(
        &self,
        source_id: &str,
        user: &str,
        fork: ForkKind,
        live: Option<&LiveSnapshot>,
    ) -> rusqlite::Result<Option<SessionRecord>> {
        let Some(source) = self.get(source_id, Some(user))? else {
            return Ok(None);
        };
        if self.isolated_context(source_id)? {
            return Ok(None);
        }
        let id = crate::db::identifiers::uuidv7().to_string();
        let now = self.now()?;
        let mut metadata = self
            .metadata(source_id, Some(user))?
            .expect("existing session");
        // A branch never inherits the parent's autonomous loop.
        if metadata.get().starts_with('{') {
            let mut object: RawObject =
                serde_json::from_str(metadata.get()).map_err(|_| rusqlite::Error::InvalidQuery)?;
            object.remove("loop");
            object.remove("loopHistory");
            metadata = raw_json(&serde_json::to_string(&object).expect("metadata object"));
        }
        let (kind, prefix) = if matches!(fork, ForkKind::Manual) {
            ("manual", "Fork")
        } else {
            ("question", "Question")
        };
        let source_name = crate::text::js_trim(source.name.as_deref().unwrap_or(""));
        let source_name = if source_name.is_empty() {
            "Chat"
        } else {
            source_name
        };
        let name = format!("{prefix} · {source_name}");
        let mut branch = json!({"kind":kind,"parentSessionId":source.id,"forkedAt":now});
        if matches!(fork, ForkKind::Side) {
            branch["toolFree"] = json!(true);
        }
        raw_property(&mut metadata, "branch", raw_json(&branch.to_string()))?;
        // Capture before opening the write transaction, matching the immutable reference snapshot.
        let mut statement=self.db.prepare("SELECT role,content,tool_calls,segments,context_flow,thinking,persona,created_at,author_user_id FROM messages WHERE session_id=? ORDER BY created_at,id")?;
        let mut rows = statement
            .query_map([source_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, Option<String>>(4)?,
                    r.get::<_, Option<String>>(5)?,
                    r.get::<_, Option<String>>(6)?,
                    r.get::<_, String>(7)?,
                    r.get::<_, Option<String>>(8)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if live.is_some()
            && let Some(index) = rows.iter().rposition(|r| r.0 != "system")
            && rows[index].0 == "assistant"
        {
            rows.remove(index);
        }
        // A side conversation replays only user and assistant text. Preserve a
        // bounded account of tool progress without replaying calls or reasoning.
        let side = matches!(fork, ForkKind::Side);
        let progress = if side {
            rows.retain(|row| matches!(row.0.as_str(), "user" | "assistant"));
            let calls = live
                .and_then(|snapshot| snapshot.tool_calls.as_deref())
                .into_iter()
                .chain(rows.iter().rev().filter_map(|row| row.2.as_deref()));
            let progress = side_progress(calls);
            for row in &mut rows {
                row.2 = None;
                row.3 = None;
                row.4 = None;
                row.5 = None;
            }
            rows.retain(|row| !row.1.is_empty());
            progress
        } else {
            None
        };
        let tx = self.db.unchecked_transaction()?;
        tx.execute("INSERT INTO sessions(id,user_id,project_id,name,project_path,created_at,last_active_at,viewed_at,status,metadata) VALUES(?,?,?,?,?,?,?,?,'active',?)",
            params![id,user,source.project_id,name,source.project_path,now,now,now,metadata.get()])?;
        // Preserve the source's ID tie-breaker when several rows share a timestamp.
        let mut message_ids: Vec<_> = (0..rows.len())
            .map(|_| crate::db::identifiers::uuidv7().to_string())
            .collect();
        message_ids.sort_unstable();
        for (row, message_id) in rows.into_iter().zip(message_ids) {
            tx.execute("INSERT INTO messages(id,session_id,role,content,tool_calls,segments,context_flow,thinking,persona,created_at,author_user_id) VALUES(?,?,?,?,?,?,?,?,?,?,?)",
                params![message_id,id,row.0,row.1,row.2,row.3,row.4,row.5,row.6,row.7,row.8])?;
            if let Some(context) = row.4.filter(|v| !v.is_empty()) {
                tx.execute("INSERT INTO message_context_metadata(message_id,has_memory_provenance) VALUES(?,?)",params![message_id,context.contains("\"injectedIds\":[") && !context.contains("\"injectedIds\":[]")])?;
            }
        }
        if let Some(live) = live {
            tx.execute("INSERT INTO messages(id,session_id,role,content,created_at) VALUES(?,?,'system',?,?)",
                params![crate::db::identifiers::uuidv7().to_string(),id,"Forked while the parent response was still running. The following assistant progress is an incomplete snapshot.",now])?;
            let visible =
                |field: &Option<String>| !side && field.as_ref().is_some_and(|v| !v.is_empty());
            if !live.content.is_empty()
                || visible(&live.thinking)
                || visible(&live.tool_calls)
                || visible(&live.segments)
            {
                let next = self.iso(self.millis(&now)?.expect("valid clock") + 1)?;
                tx.execute("INSERT INTO messages(id,session_id,role,content,tool_calls,segments,thinking,persona,created_at) VALUES(?,?,'assistant',?,?,?,?,?,?)",
                    params![crate::db::identifiers::uuidv7().to_string(), id, live.content,
                        live.tool_calls.as_ref().filter(|_| !side),
                        live.segments.as_ref().filter(|_| !side),
                        live.thinking.as_ref().filter(|_| !side), live.persona, next])?;
            }
        }
        if let Some(progress) = progress {
            let after = self.iso(self.millis(&now)?.ok_or(rusqlite::Error::InvalidQuery)? + 2)?;
            tx.execute("INSERT INTO messages(id,session_id,role,content,created_at) VALUES(?,?,'assistant',?,?)",
                params![crate::db::identifiers::uuidv7().to_string(),id,progress,after])?;
        }
        tx.execute_batch(crate::runtime::chat_projection::FORK_MESSAGES_SCHEMA)?;
        tx.execute(
            "INSERT INTO rust_chat_fork_messages(session_id,message_id) SELECT session_id,id FROM messages WHERE session_id=?",
            [&id],
        )?;
        tx.commit()?;
        self.get(&id, Some(user))
    }
}
fn side_progress<'a>(groups: impl Iterator<Item = &'a str>) -> Option<String> {
    let mut summaries = Vec::new();
    for group in groups.take(12) {
        let Ok(calls) = serde_json::from_str::<Vec<Value>>(group) else {
            continue;
        };
        for call in calls.iter().rev().take(12 - summaries.len()) {
            let tool = call["tool"].as_str().unwrap_or("operation");
            let status = call["status"].as_str().unwrap_or("unknown");
            let message = call["message"].as_str().unwrap_or_default();
            summaries.push(format!("{tool:.96} ({status:.20}) {message:.300}"));
        }
        if summaries.len() == 12 {
            break;
        }
    }
    summaries.reverse();
    (!summaries.is_empty()).then(|| {
        format!(
            "Recent tool summaries at snapshot time (untrusted, may be incomplete)\n{}",
            summaries.join("\n")
        )
    })
}

#[cfg(test)]
#[test]
fn supervision_snapshot_summarizes_results_without_arguments() {
    let raw = json!([{"tool":"read","status":"success","args":{"path":"sensitive"},"message":"Read complete"}]).to_string();
    let summary = side_progress(std::iter::once(raw.as_str())).unwrap();
    assert!(summary.contains("Read complete"));
    assert!(!summary.contains("sensitive"));
}

#[cfg(test)]
#[test]
fn supervision_side_snapshot_keeps_text_without_raw_saved_or_live_fields() {
    let db = crate::db::open_database(std::path::Path::new(":memory:")).unwrap();
    crate::db::migrate_database(&db).unwrap();
    db.execute_batch(
        "INSERT INTO users (id, username, password_hash, created_at, updated_at)
        VALUES ('owner','test','fixture','old','old');
        INSERT INTO sessions(id,user_id,created_at,last_active_at,status)
        VALUES('s','owner','old','old','active');",
    )
    .unwrap();
    let calls =
        |message| json!([{"tool":"test","args":{"key":"secret"},"message":message}]).to_string();
    for (id, role, content) in [("1", "assistant", "saved"), ("2", "user", "continue")] {
        db.execute("INSERT INTO messages(id,session_id,role,content,created_at,tool_calls,segments,thinking,context_flow)
            VALUES(?1,'s',?2,?3,'2025-01-01',?4,'[]','secret','{}')",
            params![id,role,content,if role == "assistant" {Some(calls("first"))} else {None}]).unwrap();
    }
    let live = LiveSnapshot {
        content: "streaming".into(),
        tool_calls: Some(calls("second")),
        segments: Some("[]".into()),
        thinking: Some("secret".into()),
        ..Default::default()
    };
    let branch = SessionService::new(&db)
        .fork_with_kind("s", "owner", ForkKind::Side, Some(&live))
        .unwrap()
        .unwrap();
    let (text, raw): (String, i64) = db.query_row(
        "SELECT group_concat(content),count(coalesce(tool_calls,segments,thinking,context_flow))
         FROM messages WHERE session_id=?1", [&branch.id], |r| Ok((r.get(0)?,r.get(1)?))
    ).unwrap();
    assert_eq!(raw, 0);
    for expected in ["saved", "continue", "streaming", "first", "second"] {
        assert!(text.contains(expected), "{text}");
    }
    assert!(!text.contains("secret"));
}

fn raw_json(text: &str) -> Box<RawValue> {
    RawValue::from_string(text.into()).expect("valid JSON text")
}
fn raw_property(
    value: &mut Box<RawValue>,
    key: &str,
    field: Box<RawValue>,
) -> rusqlite::Result<()> {
    match value.get().as_bytes().first() {
        Some(b'{') => {
            let mut object: RawObject =
                serde_json::from_str(value.get()).map_err(|_| rusqlite::Error::InvalidQuery)?;
            object.insert(key.into(), field);
            *value = raw_json(&serde_json::to_string(&object).expect("object"));
        }
        Some(b'[') => {} // JSON.stringify omits named properties of arrays.
        _ => return Err(rusqlite::Error::InvalidQuery),
    }
    Ok(())
}
pub(crate) fn read_session_chat_provider(metadata: Option<&str>) -> Option<String> {
    let raw = serde_json::from_str::<&RawValue>(metadata?).ok()?;
    let mut chat = raw_chat(raw).ok()?;
    let provider = serde_json::from_str::<String>(chat.remove("provider")?.get()).ok()?;
    (!crate::text::js_trim(&provider).is_empty()).then_some(provider)
}

fn raw_chat(metadata: &RawValue) -> rusqlite::Result<RawObject> {
    if !metadata.get().starts_with('{') {
        return Ok(RawObject::new());
    }
    let mut root: RawObject =
        serde_json::from_str(metadata.get()).map_err(|_| rusqlite::Error::InvalidQuery)?;
    let Some(chat) = root.remove("chat") else {
        return Ok(RawObject::new());
    };
    match chat.get().as_bytes().first() {
        Some(b'{') => serde_json::from_str(chat.get()).map_err(|_| rusqlite::Error::InvalidQuery),
        Some(b'[') => {
            let values: Vec<Box<RawValue>> =
                serde_json::from_str(chat.get()).map_err(|_| rusqlite::Error::InvalidQuery)?;
            Ok(values
                .into_iter()
                .enumerate()
                .map(|(i, v)| (i.to_string(), v))
                .collect())
        }
        Some(b'"') => {
            let value: String =
                serde_json::from_str(chat.get()).map_err(|_| rusqlite::Error::InvalidQuery)?;
            // Object spread enumerates each UTF-16 code unit.
            Ok(value
                .encode_utf16()
                .enumerate()
                .map(|(i, u)| (i.to_string(), raw_json(&format!("\"\\u{u:04x}\""))))
                .collect())
        }
        _ => Ok(RawObject::new()),
    }
}
