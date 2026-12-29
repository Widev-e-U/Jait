//! Scope the native chat memory engine before ranking or choosing a replacement.
use crate::{
    db::worker::DatabaseWorker,
    memory::{
        engine::{MemoryEngine, SaveMemoryInput},
        entries::{MemoryBackend, MemoryEntry, MemoryScope, MemorySource},
        sqlite_backend::{SqliteMemoryBackend, entry},
    },
    services::sessions::SessionRecord,
    tools::core_io::{HostError, HostPort},
};
use rusqlite::{Connection, Transaction, params};
use serde_json::{Value, json};
use std::sync::Arc;

type Error = Box<dyn std::error::Error + Send + Sync>;

#[derive(Clone)]
pub(crate) enum Binding {
    Local {
        project: Option<String>,
        path: Option<String>,
    },
    Paired(crate::providers::paired_mcp::Grant),
}

impl Binding {
    pub(crate) fn local(session: &SessionRecord) -> Self {
        Self::Local {
            project: session.project_id.clone(),
            path: session.project_path.clone(),
        }
    }

    fn current(
        &self,
        db: &Connection,
        session: &SessionRecord,
        owner: &str,
    ) -> rusqlite::Result<bool> {
        match self {
            Self::Local { project, path } => Ok(session.project_id == *project
                && session.project_path == *path
                && session.allows_local_execution(db, owner)?),
            Self::Paired(grant) => Ok(grant.scope.owner == owner
                && grant.scope.chat_session == session.id
                && grant.scope.project == session.project_id
                && !grant.revoked.is_cancelled()
                && super::tools_mount::paired_mcp_scope_is_current(db, &grant.scope)?
                && !grant.revoked.is_cancelled()),
        }
    }
}

pub(crate) fn port(database: DatabaseWorker, binding: Binding) -> HostPort<Value> {
    Arc::new(move |op, args, ctx| {
        let database = database.clone();
        let binding = binding.clone();
        let (op, args, ctx) = (op.to_owned(), args.clone(), ctx.clone());
        Box::pin(async move {
            database
                .run(move |db| {
                    let owner = ctx["userId"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .ok_or("Memory unavailable")?;
                    let id = ctx["sessionId"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .ok_or("Memory unavailable")?;
                    let tx = db.unchecked_transaction()?;
                    let session = crate::services::sessions::SessionService::new(&tx)
                        .get(id, Some(owner))?
                        .filter(|s| s.status.as_deref() == Some("active"))
                        .ok_or("Memory unavailable")?;
                    if !binding.current(&tx, &session, owner)? {
                        return Err("Memory unavailable".into());
                    }
                    let result = execute(
                        &tx,
                        owner,
                        &session,
                        matches!(binding, Binding::Paired(_)),
                        &op,
                        &args,
                    )?;
                    if op == "memory.save" {
                        tx.commit().map_err(|_| "Memory save failed")?;
                    } else {
                        tx.commit()?;
                    }
                    Ok(result)
                })
                .await
                .map_err(|e| HostError::Error(e.to_string()))
        })
    })
}

fn execute(
    tx: &Transaction<'_>,
    owner: &str,
    session: &SessionRecord,
    paired: bool,
    op: &str,
    args: &Value,
) -> Result<Value, Error> {
    let store = ChatStore {
        db: tx,
        owner,
        session: &session.id,
        project: session.project_id.as_deref(),
        path: session.project_path.as_deref(),
        // A paired repository without a registered project may have no session path.
        session_only: paired && session.project_id.is_none(),
        include_shared: op == "memory.search",
    };
    if !store.authorized()? {
        return Err("Memory unavailable".into());
    }
    let engine = MemoryEngine::new(store, None);
    let scope = match args.get("scope") {
        None | Some(Value::Null) => None,
        Some(v) if v == "project" => Some(MemoryScope::Project),
        Some(v) if v == "contact" => Some(MemoryScope::Contact),
        _ => return Err("Invalid memory scope".into()),
    };
    match op {
        "memory.save" => {
            let input = SaveMemoryInput {
                scope: scope.unwrap_or(MemoryScope::Contact),
                content: args["content"].as_str().unwrap_or_default().into(),
                source: MemorySource {
                    kind: "agent".into(),
                    id: session.id.clone(),
                    surface: "chat".into(),
                },
                expires_at: args["expiresAt"].as_str().map(str::to_owned),
            };
            let saved = engine.save(input).map_err(|_| "Memory save failed")?;
            Ok(serde_json::to_value(saved)?)
        }
        "memory.search" => Ok(serde_json::to_value(engine.search(
            args["query"].as_str().unwrap_or_default(),
            args["limit"].as_f64(),
            scope.as_ref(),
        )?)?),
        "memory.forget" => Ok(json!(
            engine.forget(args["id"].as_str().unwrap_or_default())?
        )),
        _ => Err("Unknown memory operation".into()),
    }
}

struct ChatStore<'a> {
    db: &'a Connection,
    owner: &'a str,
    session: &'a str,
    project: Option<&'a str>,
    path: Option<&'a str>,
    session_only: bool,
    include_shared: bool,
}

// Bind the same predicate to every operation. Only a search may admit a
// shared source, never replacement, deletion or even search-time cleanup.
const VISIBLE: &str = "
    source_surface='chat' AND source_type IN ('agent','pre_compaction')
    AND EXISTS (
        SELECT 1 FROM sessions s JOIN users u ON u.id=s.user_id
        WHERE s.id=memories.source_id AND s.id<>'' AND (
          (scope='contact' AND s.user_id=?1)
          OR (scope='project' AND s.project_id IS ?2
              AND (?2 IS NOT NULL OR s.project_path IS ?3)
              AND (?4 IS NULL OR s.id=?4)
              AND (s.user_id=?1 OR (
                ?5 AND ?2 IS NOT NULL AND s.shared_with_project=1 AND s.status='active'
                AND EXISTS (SELECT 1 FROM projects p WHERE p.id=?2 AND p.status='active'
                  AND (p.user_id=s.user_id OR EXISTS (
                    SELECT 1 FROM project_members m WHERE m.project_id=p.id AND m.user_id=s.user_id
                  ))
                )
              )))
        )
    )";

impl ChatStore<'_> {
    fn authorized(&self) -> rusqlite::Result<bool> {
        self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM users WHERE id=?1 AND id<>'' AND (
                ?2 IS NULL OR EXISTS (SELECT 1 FROM projects p WHERE p.id=?2 AND p.id<>''
                AND p.status='active' AND (p.user_id=?1 OR EXISTS (
                    SELECT 1 FROM project_members m WHERE m.project_id=p.id AND m.user_id=?1
                )))
            ))",
            params![self.owner, self.project],
            |r| r.get(0),
        )
    }

    fn session_filter(&self) -> Option<&str> {
        self.session_only.then_some(self.session)
    }

    // A skipped statement can succeed, and an AFTER trigger can change the
    // stored result. Check both before the worker commits or reports success.
    fn verify_write(&self, value: &MemoryEntry) -> rusqlite::Result<()> {
        let persisted: bool = self.db.query_row(
            &format!(
                "SELECT changes()=1 AND EXISTS(
                SELECT 1 FROM memories WHERE id=?6 AND {VISIBLE}
                AND scope=?7 AND content=?8 AND source_type=?9 AND source_id=?10
                AND source_surface=?11 AND created_at=?12 AND updated_at=?13 AND expires_at IS ?14
            )"
            ),
            params![
                self.owner,
                self.project,
                self.path,
                self.session_filter(),
                false,
                value.id,
                value.scope.as_str(),
                value.content,
                value.source.kind,
                value.source.id,
                value.source.surface,
                value.created_at,
                value.updated_at,
                value.expires_at
            ],
            |r| r.get(0),
        )?;
        if !persisted {
            return Err(rusqlite::Error::QueryReturnedNoRows);
        }
        Ok(())
    }

    fn writable(&self, id: &str) -> rusqlite::Result<bool> {
        self.db.query_row(
            &format!("SELECT EXISTS(SELECT 1 FROM memories WHERE id=?6 AND {VISIBLE})"),
            params![
                self.owner,
                self.project,
                self.path,
                self.session_filter(),
                false,
                id
            ],
            |r| r.get(0),
        )
    }
}

impl MemoryBackend for ChatStore<'_> {
    type Error = rusqlite::Error;

    fn save(&self, value: &MemoryEntry) -> rusqlite::Result<()> {
        SqliteMemoryBackend::new(self.db).save(value)?;
        self.verify_write(value)
    }

    fn update(&self, value: &MemoryEntry) -> rusqlite::Result<()> {
        if !self.writable(&value.id)? {
            return Err(rusqlite::Error::QueryReturnedNoRows);
        }
        SqliteMemoryBackend::new(self.db).update(value)?;
        self.verify_write(value)
    }

    fn list(&self, scope: Option<&MemoryScope>) -> rusqlite::Result<Vec<MemoryEntry>> {
        let sql = format!("SELECT id,scope,content,source_type,source_id,source_surface,created_at,updated_at,expires_at
            FROM memories WHERE {VISIBLE} AND (?6 IS NULL OR scope=?6)
            AND (expires_at IS NULL OR expires_at>strftime('%Y-%m-%dT%H:%M:%fZ','now')) ORDER BY created_at");
        self.db
            .prepare(&sql)?
            .query_map(
                params![
                    self.owner,
                    self.project,
                    self.path,
                    self.session_filter(),
                    self.include_shared,
                    scope.map(MemoryScope::as_str)
                ],
                entry,
            )?
            .collect()
    }

    fn forget(&self, id: &str) -> rusqlite::Result<bool> {
        Ok(self.db.execute(
            &format!("DELETE FROM memories WHERE id=?6 AND {VISIBLE}"),
            params![
                self.owner,
                self.project,
                self.path,
                self.session_filter(),
                false,
                id
            ],
        )? == 1)
    }

    fn forget_expired(&self, now: Option<&str>) -> rusqlite::Result<usize> {
        self.db.execute(&format!("DELETE FROM memories WHERE expires_at<=COALESCE(?6,strftime('%Y-%m-%dT%H:%M:%fZ','now')) AND {VISIBLE}"),
            params![self.owner,self.project,self.path,self.session_filter(),false,now])
    }
}

#[cfg(test)]
mod tests;
