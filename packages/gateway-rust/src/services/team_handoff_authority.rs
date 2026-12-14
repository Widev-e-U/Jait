//! Stored team handoff permissions used by thread admission and settings.
use rusqlite::{Connection, OptionalExtension, params};
use serde::Deserialize;
use serde_json::Value;

pub(crate) const SELF_CHECK_SCOPE: &str = "thread.personaSelfCheck";

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
enum RuntimeMode {
    Supervised,
    FullAccess,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ThreadHandoff {
    runtime_mode: RuntimeMode,
    pub(crate) allowed_tools: Option<Vec<String>>,
    pub(crate) consent_session_id: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StoredRuntimeMode {
    Supervised,
    FullAccess,
}

impl ThreadHandoff {
    pub(crate) fn requires_supervision(&self) -> bool {
        matches!(self.runtime_mode, RuntimeMode::Supervised)
    }

    pub(crate) fn runtime_mode(&self) -> StoredRuntimeMode {
        match self.runtime_mode {
            RuntimeMode::Supervised => StoredRuntimeMode::Supervised,
            RuntimeMode::FullAccess => StoredRuntimeMode::FullAccess,
        }
    }

    /// The executor runtime mode for this stored grant.
    pub(crate) fn executor_runtime_mode(&self) -> crate::security::consent_executor::RuntimeMode {
        match self.runtime_mode {
            RuntimeMode::Supervised => crate::security::consent_executor::RuntimeMode::Supervised,
            RuntimeMode::FullAccess => crate::security::consent_executor::RuntimeMode::FullAccess,
        }
    }

    fn restrict_with(&mut self, older: Self) {
        if older.requires_supervision() {
            self.runtime_mode = RuntimeMode::Supervised;
        }
        if let Some(older_tools) = older.allowed_tools {
            match &mut self.allowed_tools {
                Some(tools) => tools.retain(|tool| older_tools.contains(tool)),
                None => self.allowed_tools = Some(older_tools),
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PersonaBinding {
    pub agent: String,
    pub delivery: String,
    pub thread: bool,
}

impl PersonaBinding {
    /// A consent response cannot authorize a different grant, profile or thread.
    pub(crate) fn current(
        &self,
        db: &Connection,
        owner: &str,
        session: &str,
        admitted: Option<&ThreadHandoff>,
    ) -> rusqlite::Result<bool> {
        if crate::services::agent_control::AgentControlService::new(db, &String::new)
            .is_halted(owner)?
        {
            return Ok(false);
        }
        if self.thread {
            if !db.query_row("SELECT EXISTS(SELECT 1 FROM agent_threads WHERE user_id=?1 AND id=?2 AND session_id=?3 AND persona_agent_id=?4)",params![owner,self.delivery,session,self.agent],|r|r.get::<_,bool>(0))? { return Ok(false); }
        } else if self.delivery != session {
            return Ok(false);
        }
        let raw: Option<String> = db
            .query_row(
                "SELECT data FROM persona_agents WHERE user_id=?1 AND id=?2",
                params![owner, self.agent],
                |r| r.get(0),
            )
            .optional()?;
        let Some(raw) = raw else { return Ok(false) };
        if serde_json::from_str::<Value>(&raw).map_err(invalid_message)?["paused"] == true {
            return Ok(false);
        }
        let grant = for_thread(db, owner, &self.delivery)?;
        Ok(restrict_profile(db, owner, &self.agent, session, grant)?.as_ref() == admitted)
    }
}

pub(crate) fn profile_tools(profile: &Value) -> Option<Vec<String>> {
    let list = profile["allowedTools"]
        .as_array()
        .filter(|v| !v.is_empty())?;
    let mut tools = Vec::new();
    for name in list.iter().filter_map(Value::as_str).chain([
        "team.chat",
        "todo",
        "tools.search",
        "jait.catalog",
    ]) {
        if !tools.iter().any(|tool| tool == name) {
            tools.push(name.to_owned());
        }
    }
    Some(tools)
}

/// Combine a saved profile's current ceiling with prior grants. Never replace the
/// originating consent session. A missing bound profile cannot grant any tools.
pub(crate) fn restrict_profile(
    db: &Connection,
    owner: &str,
    agent: &str,
    session: &str,
    mut grant: Option<ThreadHandoff>,
) -> rusqlite::Result<Option<ThreadHandoff>> {
    let raw: Option<String> = db
        .query_row(
            "SELECT data FROM persona_agents WHERE user_id=?1 AND id=?2",
            params![owner, agent],
            |row| row.get(0),
        )
        .optional()?;
    let tools = match raw {
        Some(raw) => profile_tools(&serde_json::from_str(&raw).map_err(invalid_message)?),
        None => Some(Vec::new()),
    };
    if let Some(tools) = tools {
        let limit = ThreadHandoff {
            runtime_mode: RuntimeMode::Supervised,
            allowed_tools: Some(tools),
            consent_session_id: session.to_owned(),
        };
        if let Some(current) = &mut grant {
            current.restrict_with(limit)
        } else {
            grant = Some(limit)
        }
    }
    Ok(grant)
}

/// Loads permissions for the owning room only. Across grants, any restriction stays in force.
/// Self-check threads retain their own consent session. Otherwise the newest grant
/// supplies it. Only running legacy deliveries without a recorded grant imply supervision.
pub(crate) fn for_thread(
    db: &Connection,
    owner: &str,
    thread_id: &str,
) -> rusqlite::Result<Option<ThreadHandoff>> {
    let mut statement = db.prepare_cached(
        "SELECT m.data, d.status FROM team_room_deliveries d
         JOIN team_room_messages m ON m.id = d.message_id AND m.room_id = d.room_id
         JOIN team_rooms r ON r.id = d.room_id
         WHERE d.session_id = ?1 AND r.user_id = ?2
           AND d.status IN ('running','completed','delivered','failed','interrupted','blocked','cancelled')
         ORDER BY d.id DESC",
    )?;
    let mut rows = statement.query(params![thread_id, owner])?;
    let background:Option<String>=db.query_row("SELECT s.value FROM agent_threads t JOIN session_state s ON s.session_id=t.id WHERE t.id=?1 AND t.user_id=?2 AND s.key=?3",params![thread_id,owner,SELF_CHECK_SCOPE],|row|row.get(0)).optional()?;
    let mut self_check = background.is_some();
    let mut handoff = if let Some(raw) = background {
        // TypeScript stores true. Rust can also preserve the original tool ceiling.
        let allowed_tools = if raw == "true" {
            None
        } else {
            serde_json::from_str(&raw).map_err(invalid_message)?
        };
        Some(ThreadHandoff {
            runtime_mode: RuntimeMode::Supervised,
            allowed_tools,
            consent_session_id: thread_id.to_owned(),
        })
    } else {
        None
    };
    while let Some(row) = rows.next()? {
        let data: String = row.get(0)?;
        let message: Value = serde_json::from_str(&data).map_err(invalid_message)?;
        self_check |= message["handoffAuthority"]["selfCheck"] == true;
        let scope = if !message["handoffAuthority"].is_null() {
            let scope: ThreadHandoff = serde_json::from_value(message["handoffAuthority"].clone())
                .map_err(invalid_message)?;
            if scope.consent_session_id.trim().is_empty() {
                return Err(invalid_message(serde::de::Error::custom(
                    "team handoff is missing a consent session",
                )));
            }
            scope
        } else if row.get::<_, String>(1)? == "running"
            && message["sender"]["kind"] != "user"
            && let Some(source) = message["sender"]["sourceSessionId"]
                .as_str()
                .filter(|id| !id.trim().is_empty())
        {
            ThreadHandoff {
                runtime_mode: RuntimeMode::Supervised,
                allowed_tools: None,
                consent_session_id: source.to_owned(),
            }
        } else {
            continue;
        };
        match &mut handoff {
            Some(latest) => latest.restrict_with(scope),
            None => handoff = Some(scope),
        }
    }
    if self_check && let Some(grant) = &mut handoff {
        let profile:Option<Option<String>>=db.query_row("SELECT p.data FROM agent_threads t LEFT JOIN persona_agents p ON p.user_id=t.user_id AND p.id=t.persona_agent_id WHERE t.id=?1 AND t.user_id=?2 AND t.persona_agent_id IS NOT NULL",params![thread_id,owner],|r|r.get(0)).optional()?;
        if let Some(raw) = profile {
            let allowed_tools = match raw {
                Some(raw) => profile_tools(&serde_json::from_str(&raw).map_err(invalid_message)?),
                None => Some(Vec::new()),
            };
            grant.restrict_with(ThreadHandoff {
                runtime_mode: RuntimeMode::Supervised,
                allowed_tools,
                consent_session_id: thread_id.to_owned(),
            });
        }
    }
    Ok(handoff)
}

fn invalid_message(error: serde_json::Error) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(error))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn insert_delivery(db: &Connection, room: &str, id: &str, status: &str, message: Value) {
        db.execute(
            "INSERT INTO team_room_messages (id, room_id, client_key, data) VALUES (?1, ?2, ?1, ?3)",
            params![id, room, message.to_string()],
        )
        .unwrap();
        db.execute(
            "INSERT INTO team_room_deliveries (id, room_id, message_id, agent_id, session_id, status)
             VALUES (?1, ?2, ?1, 'agent', 'thread', ?3)",
            params![id, room, status],
        )
        .unwrap();
    }

    fn grant(runtime_mode: &str, tools: Value, origin: &str) -> Value {
        json!({"handoffAuthority": {
            "runtimeMode": runtime_mode,
            "allowedTools": tools,
            "consentSessionId": origin,
        }})
    }

    #[test]
    fn persona_authority_expires_on_pause_scope_change_or_removal() {
        let db = Connection::open_in_memory().unwrap();
        crate::db::migrate_database(&db).unwrap();
        db.execute_batch(r#"INSERT INTO users (id,username,password_hash,created_at,updated_at) VALUES ('owner','owner','fixture','old','old');
        INSERT INTO persona_agents VALUES('james','owner','{"allowedTools":["file.read"]}','old');"#).unwrap();
        let binding = PersonaBinding {
            agent: "james".into(),
            delivery: "chat".into(),
            thread: false,
        };
        let grant = restrict_profile(&db, "owner", "james", "chat", None).unwrap();
        let current = || {
            binding
                .current(&db, "owner", "chat", grant.as_ref())
                .unwrap()
        };
        assert!(current());
        assert!(
            !binding
                .current(&db, "owner", "wrong", grant.as_ref())
                .unwrap()
        );
        assert!(
            !binding
                .current(&db, "other", "chat", grant.as_ref())
                .unwrap()
        );
        for data in [
            json!({"paused":true,"allowedTools":["file.read"]}),
            json!({"allowedTools":["todo"]}),
        ] {
            db.execute(
                "UPDATE persona_agents SET data=?1 WHERE id='james'",
                [data.to_string()],
            )
            .unwrap();
            assert!(!current());
        }
        db.execute("DELETE FROM persona_agents WHERE id='james'", [])
            .unwrap();
        assert!(!current());
    }

    #[test]
    fn persona_scope_intersects_grants_and_cannot_borrow_a_foreign_profile() {
        let db = Connection::open_in_memory().unwrap();
        crate::db::migrate_database(&db).unwrap();
        db.execute_batch(r#"INSERT INTO users (id,username,password_hash,created_at,updated_at) VALUES ('owner','owner','fixture','old','old');
        INSERT INTO persona_agents VALUES('james','owner','{"allowedTools":["file.read"]}','old');"#).unwrap();
        let prior: ThreadHandoff = serde_json::from_value(
            grant("supervised", json!(["file.write", "todo"]), "source")["handoffAuthority"]
                .clone(),
        )
        .unwrap();
        let scope = restrict_profile(&db, "owner", "james", "target", Some(prior))
            .unwrap()
            .unwrap();
        assert_eq!(scope.consent_session_id, "source");
        assert_eq!(scope.allowed_tools.unwrap(), ["todo"]);
        let foreign = restrict_profile(&db, "other", "james", "target", None)
            .unwrap()
            .unwrap();
        assert_eq!(foreign.allowed_tools, Some(Vec::new()));
    }

    #[test]
    fn background_thread_keeps_its_own_supervision_and_intersects_delivery_limits() {
        let db = Connection::open_in_memory().unwrap();
        crate::db::migrate_database(&db).unwrap();
        db.execute_batch("INSERT INTO users (id,username,password_hash,created_at,updated_at) VALUES ('owner','owner','fixture','old','old');
            INSERT INTO agent_threads (id,user_id,title,provider_id,status,created_at,updated_at)
            VALUES ('thread','owner','Check','jait','idle','old','old');
            INSERT INTO session_state VALUES ('thread','thread.personaSelfCheck','true','old');
            INSERT INTO team_rooms VALUES ('room','owner','agent','{}');").unwrap();
        assert!(for_thread(&db, "other", "thread").unwrap().is_none());
        let initial = for_thread(&db, "owner", "thread").unwrap().unwrap();
        assert!(initial.requires_supervision());
        assert!(initial.allowed_tools.is_none());
        insert_delivery(
            &db,
            "room",
            "01",
            "completed",
            grant("full-access", json!(["todo"]), "source"),
        );
        let scope = for_thread(&db, "owner", "thread").unwrap().unwrap();
        assert!(scope.requires_supervision());
        assert_eq!(scope.consent_session_id, "thread");
        assert_eq!(scope.allowed_tools.unwrap(), ["todo"]);
    }

    #[test]
    fn applies_owned_grants_in_order_and_keeps_empty_intersections() {
        let db = Connection::open_in_memory().unwrap();
        crate::db::migrate_database(&db).unwrap();
        db.execute_batch(
            "INSERT INTO team_rooms VALUES ('room', 'owner', 'agent', '{}'),
                  ('other-room', 'other-owner', 'agent', '{}');",
        )
        .unwrap();
        insert_delivery(
            &db,
            "room",
            "03",
            "completed",
            grant("full-access", json!(["todo", "file.read"]), "newest"),
        );
        insert_delivery(
            &db,
            "room",
            "02",
            "running",
            grant("supervised", json!(["todo", "team.chat"]), "older"),
        );
        insert_delivery(
            &db,
            "room",
            "01",
            "failed",
            grant("full-access", Value::Null, "oldest"),
        );
        insert_delivery(
            &db,
            "other-room",
            "05",
            "completed",
            grant("full-access", json!([]), "other-owner-source"),
        );
        insert_delivery(
            &db,
            "room",
            "06",
            "queued",
            grant("full-access", json!([]), "queued-source"),
        );
        let owned = for_thread(&db, "owner", "thread").unwrap().unwrap();
        assert_eq!(owned.allowed_tools, Some(vec!["todo".to_owned()]));
        assert_eq!(owned.consent_session_id, "newest");
        assert!(owned.requires_supervision());
        assert!(for_thread(&db, "absent", "thread").unwrap().is_none());

        insert_delivery(
            &db,
            "room",
            "04",
            "interrupted",
            grant("full-access", json!(["terminal.run"]), "replacement"),
        );
        let owned = for_thread(&db, "owner", "thread").unwrap().unwrap();
        assert_eq!(owned.allowed_tools, Some(vec![]));
        assert_eq!(owned.consent_session_id, "replacement");
        assert!(owned.requires_supervision());
    }

    #[test]
    fn only_running_legacy_model_deliveries_supply_authority() {
        let db = Connection::open_in_memory().unwrap();
        crate::db::migrate_database(&db).unwrap();
        db.execute(
            "INSERT INTO team_rooms VALUES ('room', 'owner', 'agent', '{}')",
            [],
        )
        .unwrap();
        insert_delivery(
            &db,
            "room",
            "01",
            "completed",
            json!({
                "sender": {"kind": "agent", "sourceSessionId": "source-agent"}
            }),
        );
        insert_delivery(
            &db,
            "room",
            "02",
            "running",
            json!({
                "sender": {"kind": "user", "sourceSessionId": "source-user"}
            }),
        );
        assert!(for_thread(&db, "owner", "thread").unwrap().is_none());
        db.execute(
            "UPDATE team_room_deliveries SET status = 'running' WHERE id = '01'",
            [],
        )
        .unwrap();
        let handoff = for_thread(&db, "owner", "thread").unwrap().unwrap();
        assert!(handoff.requires_supervision());
        assert_eq!(handoff.allowed_tools, None);
        assert_eq!(handoff.consent_session_id, "source-agent");

        insert_delivery(
            &db,
            "room",
            "03",
            "completed",
            grant("full-access", Value::Null, ""),
        );
        assert!(for_thread(&db, "owner", "thread").is_err());
    }
}
