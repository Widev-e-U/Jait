//! Production `/api/team-rooms` mount: the team-chat service on the gateway database.
//!
//! Rooms, messages and deliveries live in `team_rooms`, `team_room_messages` and
//! `team_room_deliveries` as the same JSON blobs the Node gateway writes. Agent personas come from
//! `persona_agents`; delivery fan-out creates idle `agent_threads` rows owned by the caller. The
//! Node delivery dispatcher (which starts those threads) is part of the execution runtime and is
//! not mounted here, so a posted message is recorded and routed but no agent turn runs yet.
use crate::routes::auth::{self, AuthState, response};
use crate::routes::team_chat::{self as handlers, AuthUser as TeamUser};
use crate::services::json_state::SessionStateService;
use crate::services::sessions::{CreateSession, SessionRecord, SessionService};
use crate::services::team_chat::{
    AgentDirectory, NewThread, PersonaAgentProfile, SessionLookup, SessionRef, TeamChatError,
    TeamChatResult, TeamChatService, TeamChatStore, TeamDelivery, TeamRoom, TeamRoomMessage,
    ThreadRef, ThreadWriter,
};
use axum::{
    Router,
    extract::{Path, Request, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde_json::{Value, json};

#[derive(Clone)]
pub struct TeamChatRoutes {
    pub auth: AuthState,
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

struct SqlStore<'a>(&'a Connection);

fn decode<T: serde::de::DeserializeOwned>(data: String) -> Option<T> {
    serde_json::from_str(&data).ok()
}

impl TeamChatStore for SqlStore<'_> {
    fn insert_room(&mut self, user_id: &str, room: &TeamRoom) -> TeamChatResult<()> {
        // Fail closed like DELETE: a swallowed error here reported a room
        // as created (200/201) while nothing was persisted. Node propagates.
        self.0
            .execute(
                "INSERT INTO team_rooms (id, user_id, root_agent_id, data) VALUES (?1,?2,?3,?4)",
                params![
                    room.id,
                    user_id,
                    room.root_agent_id,
                    serde_json::to_string(room).unwrap_or_default()
                ],
            )
            .map_err(|_| TeamChatError::StorageFailed)?;
        Ok(())
    }
    fn update_room(&mut self, room: &TeamRoom) -> TeamChatResult<()> {
        self.0
            .execute(
                "UPDATE team_rooms SET root_agent_id=?2, data=?3 WHERE id=?1",
                params![
                    room.id,
                    room.root_agent_id,
                    serde_json::to_string(room).unwrap_or_default()
                ],
            )
            .map_err(|_| TeamChatError::StorageFailed)?;
        Ok(())
    }
    fn delete_room(&mut self, room_id: &str) -> TeamChatResult<()> {
        // One transaction, mirroring Node's `db.transaction(...)`: if any
        // step fails the whole cascade rolls back and StorageFailed is
        // returned, so the caller can never report a half-delete as 204.
        let tx = self
            .0
            .unchecked_transaction()
            .map_err(|_| TeamChatError::StorageFailed)?;
        tx.execute(
            "DELETE FROM team_room_deliveries WHERE room_id=?1",
            params![room_id],
        )
        .map_err(|_| TeamChatError::StorageFailed)?;
        tx.execute(
            "DELETE FROM team_room_messages WHERE room_id=?1",
            params![room_id],
        )
        .map_err(|_| TeamChatError::StorageFailed)?;
        tx.execute("DELETE FROM team_rooms WHERE id=?1", params![room_id])
            .map_err(|_| TeamChatError::StorageFailed)?;
        tx.commit().map_err(|_| TeamChatError::StorageFailed)
    }
    fn pending_delivery_count(&self, room_id: &str) -> TeamChatResult<usize> {
        // Fail closed: an unknown count is StorageFailed, never 0.
        let count = self
            .0
            .query_row(
                "SELECT COUNT(*) FROM team_room_deliveries WHERE room_id=?1 AND status IN ('queued','running')",
                params![room_id],
                |row| row.get::<_, i64>(0),
            )
            .map_err(|_| TeamChatError::StorageFailed)?;
        Ok(count.max(0) as usize)
    }
    fn delete_room(&mut self, room_id: &str) {
        if let Ok(tx) = self.0.unchecked_transaction() {
            let _ = tx.execute(
                "DELETE FROM team_room_deliveries WHERE room_id=?1",
                params![room_id],
            );
            let _ = tx.execute(
                "DELETE FROM team_room_messages WHERE room_id=?1",
                params![room_id],
            );
            let _ = tx.execute("DELETE FROM team_rooms WHERE id=?1", params![room_id]);
            let _ = tx.commit();
        }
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
    fn insert_message(
        &mut self,
        room_id: &str,
        client_key: &str,
        message: &TeamRoomMessage,
    ) -> TeamChatResult<()> {
        self.0
            .execute(
                "INSERT INTO team_room_messages (id, room_id, client_key, data) VALUES (?1,?2,?3,?4)",
                params![
                    message.id,
                    room_id,
                    client_key,
                    serde_json::to_string(message).unwrap_or_default()
                ],
            )
            .map_err(|_| TeamChatError::StorageFailed)?;
        Ok(())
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
    fn insert_delivery(&mut self, delivery: &TeamDelivery) -> TeamChatResult<()> {
        self.0
            .execute(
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
            )
            .map_err(|_| TeamChatError::StorageFailed)?;
        Ok(())
    }
    fn deliveries(&self, room_id: &str) -> Vec<TeamDelivery> {
        let Ok(mut statement) = self.0.prepare(
            "SELECT id, room_id, message_id, agent_id, session_id, status, error \
             FROM team_room_deliveries WHERE room_id=?1 ORDER BY rowid",
        ) else {
            return Vec::new();
        };
        statement
            .query_map(params![room_id], |row| {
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
    fn latest_delivery_for_session(&self, session_id: &str) -> Option<TeamDelivery> {
        self.0
            .query_row(
                "SELECT id, room_id, message_id, agent_id, session_id, status, error \
                 FROM team_room_deliveries WHERE session_id=?1 ORDER BY rowid DESC LIMIT 1",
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

struct SqlDirectory<'a>(&'a Connection);

impl AgentDirectory for SqlDirectory<'_> {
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
        let _ = self.0.execute(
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
        );
        ThreadRef {
            id,
            status: "idle".into(),
        }
    }
    fn mark_error(&mut self, thread_id: &str, message: &str) {
        let _ = self.0.execute(
            "UPDATE agent_threads SET status='error', error=?2, updated_at=?3 WHERE id=?1",
            params![thread_id, message, chrono_now()],
        );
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

fn profile_chat(
    db: &Connection,
    user_id: &str,
    agent_id: &str,
) -> rusqlite::Result<Option<SessionRecord>> {
    let tx = Transaction::new_unchecked(db, TransactionBehavior::Immediate)?;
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

    let sessions = SessionService::new(&tx);
    if let Some(session_id) = profile["chatSessionId"].as_str()
        && let Some(session) = sessions.get(session_id, Some(user_id))?
        && session.status.as_deref() == Some("active")
    {
        return Ok(Some(session));
    }

    let session = sessions.create(CreateSession {
        user_id: Some(user_id.to_owned()),
        name: Some(format!(
            "Chat with {}",
            profile["name"].as_str().expect("validated profile name")
        )),
        metadata: Some(
            [("chatPersonaAgentId".into(), json!(agent_id))]
                .into_iter()
                .collect(),
        ),
        ..CreateSession::default()
    })?;
    SessionStateService::new(&tx).set(
        &session.id,
        &[("chat.providerRuntimeMode".into(), json!("full-access"))]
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
    tx.commit()?;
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

pub(crate) fn profile_for_session(
    db: &Connection,
    user: &str,
    session: &str,
) -> Option<PersonaAgentProfile> {
    let mut store = SqlStore(db);
    let sessions = SqlSessions(db);
    let directory = SqlDirectory(db);
    let mut writer = SqlDirectory(db);
    TeamChatService::new(&mut store, &sessions, &directory, &mut writer)
        .profile_for_session(user, session)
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
            let mut store = SqlStore(db);
            let sessions = SqlSessions(db);
            let directory = SqlDirectory(db);
            let mut writer = SqlDirectory(db);
            let mut service = TeamChatService::new(&mut store, &sessions, &directory, &mut writer);
            Ok::<_, Box<dyn std::error::Error + Send + Sync>>(run(&mut service, &user, body))
        })
        .await;
    match out {
        Ok(out) if out.status == 204 => StatusCode::NO_CONTENT.into_response(),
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
    serve(state, request, move |service, user, _| {
        handlers::get_room(service, user, &id)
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
    serve(state, request, move |service, user, body| {
        handlers::post_message(service, user, &id, &body)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::security::http_auth::{AuthUser, sign_auth_token};
    use crate::services::users::UserService;

    const SECRET: &str = "a-secret-with-32-characters-minimum";

    fn room(id: &str) -> TeamRoom {
        TeamRoom {
            id: id.into(),
            name: "Team".into(),
            member_ids: Some(vec!["root".into()]),
            root_agent_id: "root".into(),
            project_id: None,
            project_path: None,
            goal: None,
        }
    }

    /// SqlStore cascade is one transaction: when the messages delete fails
    /// (trigger RAISE(ABORT)), the earlier deliveries delete rolls back and
    /// StorageFailed is returned — no half-delete masquerading as success.
    #[test]
    fn sql_delete_room_rolls_back_half_failed_cascade() {
        let db = Connection::open_in_memory().unwrap();
        crate::db::migrate_database(&db).unwrap();
        let mut store = SqlStore(&db);
        store.insert_room("owner", &room("r1")).unwrap();
        db.execute(
            "INSERT INTO team_room_messages (id, room_id, client_key, data) \
             VALUES ('m1', 'r1', 'k1', '{}')",
            [],
        )
        .unwrap();
        db.execute(
            "INSERT INTO team_room_deliveries \
             (id, room_id, message_id, agent_id, session_id, status, error) \
             VALUES ('d1', 'r1', 'm1', 'root', 's1', 'done', NULL)",
            [],
        )
        .unwrap();
        db.execute(
            "CREATE TRIGGER fail_msg_delete BEFORE DELETE ON team_room_messages \
             BEGIN SELECT RAISE(ABORT, 'forced'); END",
            [],
        )
        .unwrap();

        assert_eq!(
            store.delete_room("r1").unwrap_err(),
            TeamChatError::StorageFailed
        );
        // Nothing was deleted: deliveries, messages and room all survive.
        let count = |sql: &str| db.query_row(sql, [], |row| row.get::<_, i64>(0)).unwrap();
        assert_eq!(
            count("SELECT COUNT(*) FROM team_room_deliveries WHERE room_id='r1'"),
            1
        );
        assert_eq!(
            count("SELECT COUNT(*) FROM team_room_messages WHERE room_id='r1'"),
            1
        );
        assert_eq!(count("SELECT COUNT(*) FROM team_rooms WHERE id='r1'"), 1);

        // Without the fault the same cascade completes in one transaction.
        db.execute("DROP TRIGGER fail_msg_delete", []).unwrap();
        store.delete_room("r1").unwrap();
        assert_eq!(count("SELECT COUNT(*) FROM team_rooms WHERE id='r1'"), 0);
        assert_eq!(
            count("SELECT COUNT(*) FROM team_room_messages WHERE room_id='r1'"),
            0
        );
        assert_eq!(
            count("SELECT COUNT(*) FROM team_room_deliveries WHERE room_id='r1'"),
            0
        );
    }

    /// Every SqlStore write fails closed: a dropped table is
    /// StorageFailed, never a swallowed `Ok` that would report a room,
    /// message or delivery as persisted when nothing was written
    /// (the pre-existing `let _ = execute(...)` behaviour).
    #[test]
    fn sql_writes_fail_closed_on_storage_error() {
        use crate::services::team_chat::TeamSender;

        let db = Connection::open_in_memory().unwrap();
        crate::db::migrate_database(&db).unwrap();
        for table in ["team_rooms", "team_room_messages", "team_room_deliveries"] {
            db.execute(&format!("DROP TABLE {table}"), []).unwrap();
        }
        let mut store = SqlStore(&db);
        assert_eq!(
            store.insert_room("owner", &room("r1")).unwrap_err(),
            TeamChatError::StorageFailed
        );
        assert_eq!(
            store.update_room(&room("r1")).unwrap_err(),
            TeamChatError::StorageFailed
        );
        let message = TeamRoomMessage {
            id: "m1".into(),
            room_id: "r1".into(),
            sender: TeamSender {
                kind: "user".into(),
                id: "owner".into(),
                name: "Owner".into(),
                avatar: None,
                source_session_id: None,
                source_thread_id: None,
            },
            kind: "discussion".into(),
            content: "hello".into(),
            attachments: None,
            recipient_ids: vec!["root".into()],
            created_at: "2026-12-11T00:00:00Z".into(),
            depth: 0,
            coordination_event: None,
            routing_decision: None,
            target_session_id: None,
            parent_message_id: None,
            work_session_id: None,
            work_thread_id: None,
        };
        assert_eq!(
            store.insert_message("r1", "k1", &message).unwrap_err(),
            TeamChatError::StorageFailed
        );
        let delivery = TeamDelivery {
            id: "d1".into(),
            room_id: "r1".into(),
            message_id: "m1".into(),
            agent_id: "root".into(),
            session_id: "s1".into(),
            status: "queued".into(),
            error: None,
            thread_id: None,
            thread_status: None,
        };
        assert_eq!(
            store.insert_delivery(&delivery).unwrap_err(),
            TeamChatError::StorageFailed
        );
    }

    /// pending_delivery_count fails closed: a missing table is
    /// StorageFailed, never a silent 0 that would let a delete proceed.
    #[test]
    fn sql_pending_delivery_count_fails_closed() {
        let db = Connection::open_in_memory().unwrap();
        // migrate_database creates the table; drop it to force the failure.
        crate::db::migrate_database(&db).unwrap();
        db.execute("DROP TABLE team_room_deliveries", []).unwrap();
        let store = SqlStore(&db);
        assert_eq!(
            store.pending_delivery_count("r1").unwrap_err(),
            TeamChatError::StorageFailed
        );
    }

    /// Wire level: the mount turns the route-layer 204 into an empty
    /// NO_CONTENT body (not serialized `null`), through the real router.
    #[tokio::test]
    async fn delete_room_wire_returns_empty_204() {
        use axum::body::Body;
        use tower::ServiceExt;

        let db = Connection::open_in_memory().unwrap();
        crate::db::migrate_database(&db).unwrap();
        let owner = UserService::new(&db)
            .create_user_with_hash("mount-owner", "hash")
            .unwrap();
        db.execute(
            "INSERT INTO team_rooms (id, user_id, root_agent_id, data) \
             VALUES ('r1', ?1, 'root', ?2)",
            params![owner.id, serde_json::to_string(&room("r1")).unwrap()],
        )
        .unwrap();
        let token = sign_auth_token(
            &AuthUser {
                id: owner.id.clone(),
                username: owner.username.clone(),
            },
            SECRET,
        )
        .unwrap();
        let auth = AuthState::new(db, SECRET.into()).unwrap();
        let router = TeamChatRoutes { auth: auth.clone() }.router();

        let response = router
            .oneshot(
                axum::http::Request::builder()
                    .method("DELETE")
                    .uri("/api/team-rooms/r1")
                    .header("authorization", format!("Bearer {token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
        let bytes = axum::body::to_bytes(response.into_body(), 1024)
            .await
            .unwrap();
        assert!(bytes.is_empty(), "204 body must be empty, got {bytes:?}");
        auth.shutdown().await.unwrap();
    }
}
