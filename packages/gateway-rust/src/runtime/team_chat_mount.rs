//! Production `/api/team-rooms` mount: the team-chat service on the gateway database.
//!
//! Rooms, messages and deliveries live in `team_rooms`, `team_room_messages` and
//! `team_room_deliveries` as the same JSON blobs the Node gateway writes. Agent personas come from
//! `persona_agents`; delivery fan-out creates idle `agent_threads` rows owned by the caller. The
//! delivery worker admits those threads through the same provider and consent path as chat.
#[path = "team_chat_tool.rs"]
mod tool;
use crate::routes::auth::{self, AuthState, response};
use crate::routes::team_chat::{self as handlers, AuthUser as TeamUser};
use crate::services::json_state::SessionStateService;
use crate::services::sessions::{CreateSession, SessionRecord, SessionService};
use crate::services::team_chat::{
    AgentDirectory, NewThread, PersonaAgentProfile, SessionLookup, SessionRef, TeamChatService,
    TeamChatStore, TeamDelivery, TeamRoom, TeamRoomMessage, TeamSender, ThreadRef, ThreadWriter,
};
use axum::{
    Router,
    extract::{Path, Request, State},
    response::Response,
    routing::{get, post},
};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde_json::{Value, json};
pub(crate) use tool::notify::definition as notify_definition;
pub(crate) use tool::{Scope as TeamScope, TeamTools, direct::DirectRelay};

#[derive(Clone)]
pub struct TeamChatRoutes {
    pub auth: AuthState,
    pub(crate) wake: Option<std::sync::Arc<tokio::sync::Notify>>,
}

/// A pending thread restart owns its next turn. Settle the interrupted delivery
/// before the worker can consume the pending flag, so it cannot be dispatched twice.
pub(crate) fn recover_deliveries(db: &mut Connection) -> rusqlite::Result<()> {
    let tx = db.transaction()?;
    crate::routes::chat::team_execution::withdraw_obsolete_follow_ups(&tx)?;
    tx.execute(
        "UPDATE team_room_deliveries AS d SET status = 'delivered', error = NULL
         WHERE d.status = 'running' AND EXISTS (
            SELECT 1 FROM agent_threads t
            JOIN team_rooms r ON r.id = d.room_id AND r.user_id = t.user_id
            LEFT JOIN thread_recovery q ON q.thread_id = t.id
            WHERE t.id = d.session_id AND (t.status = 'running'
              OR (t.status = 'interrupted' AND q.pending = 1)))",
        [],
    )?;
    tx.execute(
        "UPDATE team_room_deliveries SET status = 'interrupted',
         error = 'Gateway restarted. Review the work chat before retrying.'
         WHERE status = 'running'",
        [],
    )?;
    tx.commit()
}

/// Persist passive room history before the stop transaction cancels the deliveries.
pub(crate) fn record_thread_stop(
    tx: &Transaction<'_>,
    owner: &str,
    thread: &str,
    content: &str,
    now: &str,
) -> rusqlite::Result<()> {
    let mut statement = tx.prepare(
        "SELECT d.room_id, d.message_id, d.agent_id, m.data
         FROM team_room_deliveries d
         JOIN team_rooms r ON r.id=d.room_id AND r.user_id=?1
         JOIN agent_threads t ON t.id=d.session_id AND t.user_id=r.user_id AND t.persona_agent_id=d.agent_id
         JOIN team_room_messages m ON m.id=d.message_id AND m.room_id=r.id
         WHERE t.id=?2 AND t.kind='delivery' AND d.status IN ('running','queued')
         ORDER BY d.room_id, (d.status='running') DESC, d.rowid DESC",
    )?;
    let mut rows = statement.query(params![owner, thread])?;
    let mut recorded_room = String::new();
    while let Some(row) = rows.next()? {
        let room: String = row.get(0)?;
        if room == recorded_room {
            continue;
        }
        let parent: String = row.get(1)?;
        let agent: String = row.get(2)?;
        let Ok(raw) = row.get_ref(3)?.as_str() else {
            continue;
        };
        let Ok(source) = serde_json::from_str::<TeamRoomMessage>(raw) else {
            continue;
        };
        if source.id != parent
            || source.room_id != room
            || !source.recipient_ids.contains(&agent)
            || (source.sender.kind == "user" && source.sender.id != owner)
        {
            continue;
        }
        record_thread_intervention(tx, &room, &parent, content, now)?;
        recorded_room = room;
    }
    Ok(())
}

/// A gateway-only room entry with no recipient fan-out.
pub(crate) fn record_thread_intervention(
    tx: &Transaction<'_>,
    room: &str,
    parent: &str,
    content: &str,
    now: &str,
) -> rusqlite::Result<()> {
    let id = crate::db::identifiers::uuidv7().to_string();
    let notice = TeamRoomMessage {
        id: id.clone(),
        room_id: room.into(),
        sender: TeamSender {
            kind: "system".into(),
            id: "gateway".into(),
            name: "Jait".into(),
            avatar: None,
            source_session_id: None,
            source_thread_id: None,
        },
        kind: "discussion".into(),
        content: content.into(),
        created_at: now.into(),
        parent_message_id: Some(parent.into()),
        depth: 0,
        recipient_ids: Vec::new(),
        attachments: None,
        coordination_event: None,
        routing_decision: None,
        target_session_id: None,
        work_session_id: None,
        work_thread_id: None,
    };
    let errors = WriteErrors::default();
    SqlStore(tx, &errors).insert_message(room, &format!("thread-intervention:{id}"), &notice);
    errors.0.take().map_or(Ok(()), Err)
}

impl TeamChatRoutes {
    pub fn router(self) -> Router {
        Router::new()
            .route("/api/persona-agents/{id}/chat", post(open_profile_chat))
            .route("/api/team-rooms", get(list).post(create))
            .route("/api/team-rooms/{id}", get(get_room).delete(delete_room))
            .route("/api/team-rooms/{id}/messages", post(post_message))
            .with_state(self)
    }
}

// The shared service has infallible writer traits. Return the first SQLite
// failure to the enclosing transaction instead of acknowledging a partial post.
#[derive(Default)]
struct WriteErrors(std::cell::Cell<Option<rusqlite::Error>>);

impl WriteErrors {
    fn record(&self, result: rusqlite::Result<usize>) {
        if let Err(error) = result {
            let prior = self.0.take();
            self.0.set(Some(prior.unwrap_or(error)));
        }
    }

    fn one(&self, result: rusqlite::Result<usize>) {
        self.record(match result {
            Ok(1) => Ok(1),
            Ok(count) => Err(rusqlite::Error::StatementChangedRows(count)),
            Err(error) => Err(error),
        });
    }
}

struct SqlStore<'a>(&'a Connection, &'a WriteErrors);

impl SqlStore<'_> {
    fn load_deliveries(&self, room_id: &str, message_ids: Option<&str>) -> Vec<TeamDelivery> {
        let Ok(mut statement) = self.0.prepare(
            "SELECT id, room_id, message_id, agent_id, session_id, status, error \
             FROM team_room_deliveries WHERE room_id=?1 AND (
                 ?2 IS NULL OR status='running' OR message_id IN (SELECT value FROM json_each(?2))
             ) ORDER BY rowid",
        ) else {
            return Vec::new();
        };
        statement
            .query_map(params![room_id, message_ids], |row| {
                Ok(TeamDelivery {
                    id: row.get(0)?,
                    room_id: row.get(1)?,
                    message_id: row.get(2)?,
                    agent_id: row.get(3)?,
                    session_id: row.get(4)?,
                    status: row.get(5)?,
                    error: row.get(6)?,
                    thread_id: None,
                    thread_status: None,
                })
            })
            .map(|rows| rows.flatten().collect())
            .unwrap_or_default()
    }
}

fn decode<T: serde::de::DeserializeOwned>(data: String) -> Option<T> {
    serde_json::from_str(&data).ok()
}

impl TeamChatStore for SqlStore<'_> {
    fn insert_room(&mut self, user_id: &str, room: &TeamRoom) {
        self.1.one(self.0.execute(
            "INSERT INTO team_rooms (id, user_id, root_agent_id, data) VALUES (?1,?2,?3,?4)",
            params![
                room.id,
                user_id,
                room.root_agent_id,
                serde_json::to_string(room).unwrap_or_default()
            ],
        ));
    }
    fn update_room(&mut self, room: &TeamRoom) {
        self.1.one((|| {
            let (user, raw): (String, String) = self.0.query_row(
                "SELECT user_id,data FROM team_rooms WHERE id=?1",
                [&room.id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            let changed = self.0.execute(
                "UPDATE team_rooms SET root_agent_id=?2, data=?3 WHERE id=?1",
                params![
                    room.id,
                    room.root_agent_id,
                    serde_json::to_string(room).unwrap_or_default()
                ],
            )?;
            if let Some(previous) = decode::<TeamRoom>(raw) {
                crate::services::persona_self_check::milestones_changed(
                    self.0, &user, &previous, room,
                )?;
            }
            Ok(changed)
        })());
    }
    fn delete_room(&mut self, room_id: &str) {
        for sql in [
            "DELETE FROM team_room_deliveries WHERE room_id=?1",
            "DELETE FROM team_room_messages WHERE room_id=?1",
        ] {
            self.1.record(self.0.execute(sql, params![room_id]));
        }
        self.1.one(
            self.0
                .execute("DELETE FROM team_rooms WHERE id=?1", params![room_id]),
        );
    }
    fn rooms_for_user(&self, user_id: &str) -> Vec<TeamRoom> {
        let Ok(mut statement) = self
            .0
            .prepare("SELECT data FROM team_rooms WHERE user_id=?1 ORDER BY rowid")
        else {
            return Vec::new();
        };
        statement
            .query_map(params![user_id], |row| row.get::<_, String>(0))
            .map(|rows| rows.flatten().filter_map(decode).collect())
            .unwrap_or_default()
    }
    fn room_by_id(&self, room_id: &str) -> Option<TeamRoom> {
        self.0
            .query_row(
                "SELECT data FROM team_rooms WHERE id=?1",
                params![room_id],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .ok()
            .flatten()
            .and_then(decode)
    }
    fn room_owner(&self, room_id: &str) -> Option<String> {
        self.0
            .query_row(
                "SELECT user_id FROM team_rooms WHERE id=?1",
                params![room_id],
                |row| row.get(0),
            )
            .optional()
            .ok()
            .flatten()
    }
    fn find_room(&self, user_id: &str, room_id: &str) -> Option<TeamRoom> {
        self.0
            .query_row(
                "SELECT data FROM team_rooms WHERE id=?1 AND user_id=?2",
                params![room_id, user_id],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .ok()
            .flatten()
            .and_then(decode)
    }
    fn insert_message(&mut self, room_id: &str, client_key: &str, message: &TeamRoomMessage) {
        self.1.one(self.0.execute(
            "INSERT INTO team_room_messages (id, room_id, client_key, data) VALUES (?1,?2,?3,?4)",
            params![
                message.id,
                room_id,
                client_key,
                serde_json::to_string(message).unwrap_or_default()
            ],
        ));
    }
    fn message_by_client_key(&self, room_id: &str, client_key: &str) -> Option<TeamRoomMessage> {
        self.0
            .query_row(
                "SELECT data FROM team_room_messages WHERE room_id=?1 AND client_key=?2",
                params![room_id, client_key],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .ok()
            .flatten()
            .and_then(decode)
    }
    fn messages(&self, room_id: &str) -> Vec<TeamRoomMessage> {
        let Ok(mut statement) = self
            .0
            .prepare("SELECT data FROM team_room_messages WHERE room_id=?1 ORDER BY rowid")
        else {
            return Vec::new();
        };
        statement
            .query_map(params![room_id], |row| row.get::<_, String>(0))
            .map(|rows| rows.flatten().filter_map(decode).collect())
            .unwrap_or_default()
    }
    fn newest_messages(
        &self,
        room_id: &str,
        before: Option<&str>,
        count: usize,
    ) -> Vec<TeamRoomMessage> {
        let Ok(mut statement) = self.0.prepare(
            "SELECT data FROM team_room_messages WHERE room_id=?1 AND (
                 ?2 IS NULL OR rowid < (SELECT rowid FROM team_room_messages WHERE room_id=?1 AND id=?2)
             ) ORDER BY rowid DESC LIMIT ?3",
        ) else {
            return Vec::new();
        };
        statement
            .query_map(params![room_id, before, count as i64], |row| {
                row.get::<_, String>(0)
            })
            .map(|rows| rows.flatten().filter_map(decode).collect())
            .unwrap_or_default()
    }
    fn insert_delivery(&mut self, delivery: &TeamDelivery) {
        self.1.one(self.0.execute(
            "INSERT OR REPLACE INTO team_room_deliveries (id, room_id, message_id, agent_id, session_id, status, error) \
             VALUES (?1,?2,?3,?4,?5,?6,?7)",
            params![
                delivery.id,
                delivery.room_id,
                delivery.message_id,
                delivery.agent_id,
                delivery.session_id,
                delivery.status,
                delivery.error
            ],
        ));
    }
    fn deliveries(&self, room_id: &str) -> Vec<TeamDelivery> {
        self.load_deliveries(room_id, None)
    }
    fn reusable_room_thread(
        &self,
        user_id: &str,
        room_id: &str,
        agent: &PersonaAgentProfile,
        source_session_id: Option<&str>,
        running_only: bool,
    ) -> Option<String> {
        use crate::services::team_handoff_authority::{
            StoredRuntimeMode, for_thread, profile_tools,
        };
        // TS gates provider/model equality on `sourceAuthority.selfCheck`, which is only set for
        // system senders. System senders never take the reuse path, so agent reuse matches TS
        // without comparing provider or model.
        let (earlier, source_mode) = match source_session_id {
            Some(source) => {
                let thread_mode: Option<Option<String>> = self
                    .0
                    .query_row(
                        "SELECT runtime_mode FROM agent_threads WHERE id=?1 AND user_id=?2",
                        params![source, user_id],
                        |row| row.get(0),
                    )
                    .optional()
                    .ok()
                    .flatten();
                let earlier = for_thread(self.0, user_id, source).ok().flatten();
                if earlier
                    .as_ref()
                    .is_some_and(|grant| grant.requires_supervision())
                {
                    return None;
                }
                let mode = match thread_mode {
                    Some(mode) => mode.unwrap_or_else(|| "supervised".to_string()),
                    None => earlier.as_ref().map_or_else(
                        || "supervised".to_string(),
                        |grant| match grant.runtime_mode() {
                            StoredRuntimeMode::FullAccess => "full-access".to_string(),
                            StoredRuntimeMode::Supervised => "supervised".to_string(),
                        },
                    ),
                };
                (earlier, mode)
            }
            None => (None, "full-access".to_string()),
        };
        if source_mode != "full-access" {
            return None;
        }
        let profile: Value = self
            .0
            .query_row(
                "SELECT data FROM persona_agents WHERE id=?1 AND user_id=?2",
                params![agent.id, user_id],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .ok()
            .flatten()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or(Value::Null);
        let profile_scope = profile_tools(&profile);
        let restricted = match (earlier.and_then(|grant| grant.allowed_tools), profile_scope) {
            (Some(mut prior), Some(profile)) => {
                prior.retain(|tool| profile.contains(tool));
                Some(prior)
            }
            (Some(prior), None) => Some(prior),
            (None, profile) => profile,
        };
        let mut seen = std::collections::HashSet::new();
        let mut candidates = Vec::new();
        for delivery in self.load_deliveries(room_id, None).into_iter().rev() {
            if delivery.agent_id != agent.id || !seen.insert(delivery.session_id.clone()) {
                continue;
            }
            let Some((provider, _, status, pending)): Option<(String, Option<String>, String, Option<i64>)> = self
                .0
                .query_row(
                    "SELECT t.provider_id, t.model, t.status, q.pending FROM agent_threads t \
                     LEFT JOIN thread_recovery q ON q.thread_id=t.id WHERE t.id=?1 AND t.user_id=?2",
                    params![delivery.session_id, user_id],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                )
                .optional()
                .ok()
                .flatten()
            else {
                continue;
            };
            if status == "interrupted" && pending.unwrap_or(0) != 1 {
                continue;
            }
            if restricted.is_some() && provider != "jait" {
                continue;
            }
            candidates.push((delivery.session_id, status));
        }
        if let Some((thread, _)) = candidates.iter().find(|(_, status)| status == "running") {
            return Some(thread.to_string());
        }
        if running_only {
            return None;
        }
        candidates
            .iter()
            .find(|(_, status)| status != "error")
            .or_else(|| candidates.first())
            .map(|(thread, _)| thread.to_string())
    }
    fn page_deliveries(&self, room_id: &str, messages: &[&str]) -> Vec<TeamDelivery> {
        let ids = json!(messages).to_string();
        self.load_deliveries(room_id, Some(&ids))
    }

    fn latest_delivery_for_session(&self, session_id: &str) -> Option<TeamDelivery> {
        self.0
            .query_row(
                "SELECT id, room_id, message_id, agent_id, session_id, status, error \
                 FROM team_room_deliveries WHERE session_id=?1 ORDER BY (status='running') DESC, rowid DESC LIMIT 1",
                params![session_id],
                |row| {
                    Ok(TeamDelivery {
                        id: row.get(0)?,
                        room_id: row.get(1)?,
                        message_id: row.get(2)?,
                        agent_id: row.get(3)?,
                        session_id: row.get(4)?,
                        status: row.get(5)?,
                        error: row.get(6)?,
                        thread_id: None,
                        thread_status: None,
                    })
                },
            )
            .optional()
            .ok()
            .flatten()
    }
}

struct SqlDirectory<'a>(&'a Connection, &'a WriteErrors);

impl SqlDirectory<'_> {
    fn profile_field(&self, user: &str, agent: &str, field: &str) -> Option<String> {
        let raw: String = self
            .0
            .query_row(
                "SELECT data FROM persona_agents WHERE id=?1 AND user_id=?2",
                params![agent, user],
                |r| r.get(0),
            )
            .ok()?;
        let profile: Value = serde_json::from_str(&raw).ok()?;
        profile.get(field)?.as_str().map(str::to_owned)
    }
}

impl AgentDirectory for SqlDirectory<'_> {
    fn persona_text(&self, user: &str, agent: &str) -> Option<String> {
        self.profile_field(user, agent, "persona")
    }

    fn agent_chat_session(&self, user: &str, agent: &str) -> Option<String> {
        let id = self.profile_field(user, agent, "chatSessionId")?;
        SessionService::new(self.0)
            .get(&id, Some(user))
            .ok()??
            .status
            .filter(|status| status == "active")
            .map(|_| id)
    }

    fn list_persona_agents(&self, user_id: &str) -> Vec<PersonaAgentProfile> {
        let Ok(mut statement) = self
            .0
            .prepare("SELECT id, data FROM persona_agents WHERE user_id=?1 ORDER BY rowid")
        else {
            return Vec::new();
        };
        let rows = statement
            .query_map(params![user_id], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map(|rows| rows.flatten().collect::<Vec<_>>())
            .unwrap_or_default();
        rows.into_iter()
            .filter_map(|(id, data)| {
                let mut value: Value = serde_json::from_str(&data).ok()?;
                value
                    .as_object_mut()?
                    .insert("id".into(), Value::String(id));
                serde_json::from_value(value).ok()
            })
            .collect()
    }
    fn thread_by_id(&self, thread_id: &str) -> Option<ThreadRef> {
        self.0
            .query_row(
                "SELECT id, status FROM agent_threads WHERE id=?1",
                params![thread_id],
                |row| {
                    Ok(ThreadRef {
                        id: row.get(0)?,
                        status: row.get(1)?,
                    })
                },
            )
            .optional()
            .ok()
            .flatten()
    }
    fn thread_owner(&self, thread_id: &str) -> Option<String> {
        self.0
            .query_row(
                "SELECT user_id FROM agent_threads WHERE id=?1",
                params![thread_id],
                |row| row.get(0),
            )
            .optional()
            .ok()
            .flatten()
            .flatten()
    }
    fn thread_persona(&self, user_id: &str, thread_id: &str) -> Option<String> {
        self.0
            .query_row(
                "SELECT persona_agent_id FROM agent_threads WHERE id=?1 AND user_id=?2",
                params![thread_id, user_id],
                |row| row.get(0),
            )
            .optional()
            .ok()
            .flatten()
            .flatten()
    }
}

impl ThreadWriter for SqlDirectory<'_> {
    fn create(&mut self, thread: NewThread) -> ThreadRef {
        let id = crate::db::identifiers::uuidv7().to_string();
        let now = chrono_now();
        let skills = thread
            .skill_ids
            .as_ref()
            .and_then(|ids| serde_json::to_string(ids).ok());
        self.1.one(self.0.execute(
            "INSERT INTO agent_threads (id, user_id, persona_agent_id, title, provider_id, model, \
             runtime_mode, kind, skill_ids, working_directory, status, created_at, updated_at) \
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,'idle',?11,?11)",
            params![
                id,
                thread.user_id,
                thread.persona_agent_id,
                thread.title,
                thread.provider_id,
                thread.model,
                thread.runtime_mode,
                thread.kind,
                skills,
                thread.working_directory,
                now
            ],
        ));
        if thread.working_directory.is_none() && crate::services::agent_work::enabled() {
            self.1.one(self.0.execute(
                "INSERT INTO session_state VALUES(?1,'thread.generalWork','team',?2)",
                params![id, now],
            ));
        }
        ThreadRef {
            id,
            status: "idle".into(),
        }
    }
    fn mark_error(&mut self, thread_id: &str, message: &str) {
        self.1.one(self.0.execute(
            "UPDATE agent_threads SET status='error', error=?2, updated_at=?3 WHERE id=?1",
            params![thread_id, message, chrono_now()],
        ));
    }
}

fn chrono_now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

struct SqlSessions<'a>(&'a Connection);

impl SessionLookup for SqlSessions<'_> {
    fn get_by_id(&self, user_id: &str, session_id: &str) -> Option<SessionRef> {
        crate::services::sessions::SessionService::new(self.0)
            .get(session_id, Some(user_id))
            .ok()
            .flatten()
            .map(|s| SessionRef {
                id: s.id,
                name: s.name,
                project_id: s.project_id,
                project_path: s.project_path,
            })
    }
    fn metadata(&self, user_id: &str, session_id: &str) -> Option<String> {
        crate::services::sessions::SessionService::new(self.0)
            .get(session_id, Some(user_id))
            .ok()
            .flatten()
            .and_then(|s| s.metadata)
    }
}

// Automated delivery can reuse a direct conversation the owner opened,
// but it has no authority to create or restore one.
fn existing_profile_chat(
    db: &Connection,
    owner: &str,
    agent: &str,
) -> rusqlite::Result<Option<SessionRecord>> {
    let id: Option<String> = db.query_row(
        "SELECT json_extract(data,'$.chatSessionId') FROM persona_agents WHERE id=?1 AND user_id=?2",
        params![agent, owner], |r| r.get(0),
    ).optional()?.flatten();
    let Some(id) = id.filter(|id| !id.starts_with("thread-run-")) else {
        return Ok(None);
    };
    Ok(SessionService::new(db)
        .get(&id, Some(owner))?
        .filter(|s| s.status.as_deref() == Some("active")))
}

fn profile_chat(
    db: &Connection,
    user_id: &str,
    agent_id: &str,
) -> rusqlite::Result<Option<SessionRecord>> {
    let tx = Transaction::new_unchecked(db, TransactionBehavior::Immediate)?;
    let session = profile_chat_in_transaction(&tx, user_id, agent_id, None)?;
    tx.commit()?;
    Ok(session)
}

fn profile_chat_in_transaction(
    tx: &Connection,
    user_id: &str,
    agent_id: &str,
    source: Option<&SessionRecord>,
) -> rusqlite::Result<Option<SessionRecord>> {
    let data: Option<String> = tx
        .query_row(
            "SELECT data FROM persona_agents WHERE id=?1 AND user_id=?2",
            params![agent_id, user_id],
            |row| row.get(0),
        )
        .optional()?;
    let Some(mut profile) = data
        .and_then(decode)
        .and_then(|value| crate::tools::persona_agents::parse_profile(&value).ok())
        .filter(|profile| profile["id"].as_str() == Some(agent_id))
    else {
        return Ok(None);
    };

    let sessions = SessionService::new(tx);
    if let Some(session_id) = profile["chatSessionId"]
        .as_str()
        .filter(|id| !id.starts_with("thread-run-"))
        && let Some(session) = sessions.get(session_id, Some(user_id))?
        && session.status.as_deref() == Some("active")
    {
        return Ok(Some(session));
    }

    let session = sessions.create(CreateSession {
        user_id: Some(user_id.to_owned()),
        project_id: source.and_then(|s| s.project_id.clone()),
        project_path: source.and_then(|s| s.project_path.clone()),
        name: Some(format!(
            "Chat with {}",
            profile["name"].as_str().expect("validated profile name")
        )),
        metadata: Some(
            [("chatPersonaAgentId".into(), json!(agent_id))]
                .into_iter()
                .collect(),
        ),
    })?;
    SessionStateService::new(tx).set(
        &session.id,
        &[(
            "chat.providerRuntimeMode".into(),
            json!(if source.is_some() {
                "supervised"
            } else {
                "full-access"
            }),
        )]
        .into_iter()
        .collect(),
    )?;

    let mut legacy_threads: Vec<_> = profile["legacyChatThreadIds"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if let Some(thread) = profile["chatThreadId"].as_str()
        && !legacy_threads.contains(&thread)
    {
        legacy_threads.push(thread);
    }
    profile["legacyChatThreadIds"] = json!(legacy_threads);
    profile["chatSessionId"] = json!(session.id);
    let now = chrono_now();
    profile["updatedAt"] = json!(now);
    let fields = profile.as_object_mut().expect("validated profile object");
    fields.remove("activeTasks");
    fields.remove("liveState");
    tx.execute(
        "UPDATE persona_agents SET data=?3, updated_at=?4 WHERE id=?1 AND user_id=?2",
        params![agent_id, user_id, profile.to_string(), now],
    )?;
    Ok(Some(session))
}

async fn open_profile_chat(
    Path(id): Path<String>,
    State(state): State<TeamChatRoutes>,
    request: Request,
) -> Response {
    let user = match auth::require_user(&state.auth, request.headers()).await {
        Ok(user) => user,
        Err(error) => return *error,
    };
    match state
        .auth
        .with_database(move |db| Ok(profile_chat(db, &user.id, &id)?))
        .await
    {
        Ok(Some(session)) => response(
            200,
            json!({"sessionId": session.id, "projectId": session.project_id}),
        ),
        Ok(None) => response(404, json!({"error": "Agent profile not found"})),
        Err(_) => response(500, json!({"error": "Database operation failed"})),
    }
}

/// Fallible counterpart of work_for_session for an already owner-checked chat.
/// The general team directory maps read failures to absence. Notification
/// eligibility must distinguish a failed lookup from an unassigned chat.
pub(super) fn has_team_delivery(
    db: &Connection,
    owner: &str,
    session: &str,
) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS(
            SELECT 1 FROM agent_threads t JOIN team_rooms r ON r.user_id=t.user_id
            WHERE t.id=?1 AND t.user_id=?2 AND r.id=(
                SELECT room_id FROM team_room_deliveries WHERE session_id=t.id
                ORDER BY (status='running') DESC, rowid DESC LIMIT 1
            )
        )",
        params![session, owner],
        |row| row.get(0),
    )
}

/// Keep the dispatcher's membership and context checks on the same connection
/// and in the same transaction as the queue claim.
pub(crate) fn with_service<T>(
    db: &Connection,
    f: impl FnOnce(&mut TeamChatService<'_>) -> T,
) -> rusqlite::Result<T> {
    let errors = WriteErrors::default();
    let mut store = SqlStore(db, &errors);
    let sessions = SqlSessions(db);
    let directory = SqlDirectory(db, &errors);
    let mut writer = SqlDirectory(db, &errors);
    let value = f(&mut TeamChatService::new(
        &mut store,
        &sessions,
        &directory,
        &mut writer,
    ));
    errors.0.take().map_or(Ok(value), Err)
}

pub(crate) fn profile_for_session(
    db: &Connection,
    user: &str,
    session: &str,
) -> Option<PersonaAgentProfile> {
    with_service(db, |service| service.profile_for_session(user, session))
        .ok()
        .flatten()
}

async fn serve(
    state: TeamChatRoutes,
    request: Request,
    run: impl FnOnce(&mut TeamChatService<'_>, &TeamUser, Value) -> handlers::RouteResponse
    + Send
    + 'static,
) -> Response {
    let headers = request.headers().clone();
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(error) => return *error,
    };
    let body = match auth::parse_body(request.into_body(), &headers).await {
        Ok(body) => body,
        Err(error) => return *error,
    };
    let user = TeamUser {
        id: user.id,
        username: user.username,
    };
    let out = state
        .auth
        .with_database(move |db| {
            let tx = Transaction::new_unchecked(db, TransactionBehavior::Deferred)?;
            let out = with_service(&tx, |service| run(service, &user, body))?;
            if (200..300).contains(&out.status) {
                tx.commit()?;
            }
            Ok::<_, Box<dyn std::error::Error + Send + Sync>>(out)
        })
        .await;
    match out {
        Ok(out) => response(out.status, out.body),
        Err(_) => response(
            500,
            serde_json::json!({"error": "Database operation failed"}),
        ),
    }
}

async fn list(State(state): State<TeamChatRoutes>, request: Request) -> Response {
    serve(state, request, |service, user, _| {
        handlers::list_rooms(service, user)
    })
    .await
}

async fn create(State(state): State<TeamChatRoutes>, request: Request) -> Response {
    serve(state, request, |service, user, body| {
        handlers::create_room(service, user, &body)
    })
    .await
}

async fn get_room(
    State(state): State<TeamChatRoutes>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    let mut limits =
        url::form_urlencoded::parse(request.uri().query().unwrap_or_default().as_bytes())
            .filter_map(|(key, value)| (key == "limit").then_some(value));
    let limit = limits
        .next()
        .map(|value| crate::text::parse_js_number_string(&value).floor());
    let limit = limit.filter(|limit| *limit > 0.0 && limits.next().is_none());
    let page = limit.map(|limit| {
        let before =
            url::form_urlencoded::parse(request.uri().query().unwrap_or_default().as_bytes())
                .find_map(|(key, value)| {
                    (key == "before" && !value.is_empty()).then(|| value.into_owned())
                });
        (limit.min(100.0) as usize, before)
    });
    serve(state, request, move |service, user, _| {
        handlers::room_detail(
            service,
            user,
            &id,
            page.as_ref()
                .map(|(limit, before)| (*limit, before.as_deref())),
        )
    })
    .await
}

async fn delete_room(
    State(state): State<TeamChatRoutes>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    serve(state, request, move |service, user, _| {
        handlers::delete_room(service, user, &id)
    })
    .await
}

async fn post_message(
    State(state): State<TeamChatRoutes>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    let wake = state.wake.clone();
    let result = serve(state, request, move |service, user, body| {
        handlers::post_message(service, user, &id, &body)
    })
    .await;
    if result.status().is_success()
        && let Some(wake) = wake
    {
        wake.notify_one();
    }
    result
}
