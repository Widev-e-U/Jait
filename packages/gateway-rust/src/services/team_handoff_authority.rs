//! Stored team handoff permissions used by thread admission and settings.
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
enum RuntimeMode {
    Supervised,
    FullAccess,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ThreadHandoff {
    runtime_mode: RuntimeMode,
    pub(crate) allowed_tools: Option<Vec<String>>,
    pub(crate) consent_session_id: String,
    /// TS `selfCheck`: a recorded persona self-check thread may only run on
    /// its recorded provider session. Omitted (false) in stored grants that
    /// predate the field so existing persisted JSON stays valid.
    #[serde(default, skip_serializing_if = "is_false")]
    pub(crate) self_check: bool,
}

const CREATOR_AUTHORITY: &str = "thread.creatorAuthority";

/// Authority carried into work a saved agent opens itself.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CreatorAuthority {
    #[serde(flatten)]
    pub(crate) handoff: ThreadHandoff,
    pub(crate) project_root: String,
    pub(crate) persona_agent_id: String,
}

impl CreatorAuthority {
    pub(crate) fn directory(&self, requested: &str) -> Option<String> {
        let root = Path::new(&self.project_root);
        let path = root.join(requested).canonicalize().ok()?;
        if !path.starts_with(root) || !path.is_dir() {
            return None;
        }
        path.to_str().map(str::to_owned)
    }

    pub(crate) fn allows_binding(&self, persona: Option<&str>, directory: Option<&str>) -> bool {
        persona == Some(self.persona_agent_id.as_str())
            && directory.is_some_and(|path| self.directory(path).as_deref() == Some(path))
    }

    pub(crate) fn store(&self, db: &Connection, id: &str) -> rusqlite::Result<()> {
        db.execute(
            "INSERT INTO session_state (session_id, key, value, updated_at)
             VALUES (?1, ?2, ?3, strftime('%Y-%m-%dT%H:%M:%fZ','now'))",
            params![
                id,
                CREATOR_AUTHORITY,
                serde_json::to_string(self).map_err(invalid_message)?
            ],
        )?;
        Ok(())
    }
}

pub(crate) fn creator_authority(
    db: &Connection,
    owner: &str,
    thread: &str,
) -> rusqlite::Result<Option<CreatorAuthority>> {
    let raw: Option<String> = db
        .query_row(
            "SELECT s.value FROM session_state s JOIN agent_threads t ON t.id=s.session_id
             WHERE t.id=?1 AND t.user_id=?2 AND s.key=?3",
            params![thread, owner, CREATOR_AUTHORITY],
            |row| row.get(0),
        )
        .optional()?;
    raw.map(|value| serde_json::from_str(&value).map_err(invalid_message))
        .transpose()
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StoredRuntimeMode {
    Supervised,
    FullAccess,
}

impl ThreadHandoff {
    /// A relay inherits the original consent session and can only narrow its scope.
    pub(crate) fn relay(
        full_access: bool,
        allowed_tools: Option<Vec<String>>,
        source: &str,
        prior: Option<Self>,
    ) -> Self {
        let mut grant = Self {
            runtime_mode: if full_access {
                RuntimeMode::FullAccess
            } else {
                RuntimeMode::Supervised
            },
            allowed_tools,
            consent_session_id: source.to_owned(),
            self_check: false,
        };
        if let Some(earlier) = prior {
            grant
                .consent_session_id
                .clone_from(&earlier.consent_session_id);
            grant.restrict_with(earlier);
        }
        grant
    }

    /// Keep authorization off the public message type. Never rewrite a grant on retry.
    pub(crate) fn store(
        &self,
        db: &Connection,
        owner: &str,
        room: &str,
        message: &str,
    ) -> rusqlite::Result<()> {
        let data = serde_json::to_string(self).map_err(invalid_message)?;
        let written = db.execute(
            "UPDATE team_room_messages SET data=json_set(data,'$.handoffAuthority',json(?3))
             WHERE id=?1 AND room_id=?2 AND json_type(data,'$.handoffAuthority') IS NULL
             AND EXISTS (SELECT 1 FROM team_rooms r WHERE r.id=?2 AND r.user_id=?4)",
            params![message, room, data, owner],
        )?;
        if written != 1 {
            return Err(rusqlite::Error::StatementChangedRows(written));
        }
        Ok(())
    }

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
        if older.self_check {
            self.self_check = true;
        }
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

/// Loads permissions for the owning room only. Across grants, any restriction stays in force.
/// The newest grant supplies the consent session. Only running legacy deliveries without a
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
            self_check: false,
        };
        if let Some(current) = &mut grant {
            current.restrict_with(limit)
        } else {
            grant = Some(limit)
        }
    }
    Ok(grant)
}

/// recorded grant imply supervision.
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
    let mut handoff: Option<ThreadHandoff> = None;
    // A recorded self-check scope seeds authority before delivery grants intersect.
    // Checks without an inherited grant require supervision. Older rows still use
    // the TypeScript authority format with a JSON tool array or `true`.
    let seed: Option<(String, bool)> = db
        .query_row(
            "SELECT ss.value, EXISTS(
                SELECT 1 FROM session_state mode WHERE mode.session_id=t.id AND mode.key=?4
             ) FROM agent_threads t
             JOIN session_state ss ON ss.session_id = t.id
             WHERE t.id = ?1 AND t.user_id = ?2 AND ss.key = ?3",
            params![
                thread_id,
                owner,
                super::persona_self_check::PERSONA_SELF_CHECK_SCOPE,
                super::persona_self_check::SUPERVISED_SELF_CHECK,
            ],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    if let Some((raw, supervised)) = seed {
        let stored: Value = serde_json::from_str(&raw).map_err(invalid_message)?;
        let allowed_tools = if stored == Value::Bool(true) {
            None
        } else if let Some(list) = stored.as_array() {
            let mut tools = Vec::with_capacity(list.len());
            for entry in list {
                let Some(tool) = entry.as_str() else {
                    return Err(invalid_message(serde::de::Error::custom(
                        "team handoff self-check scope contains a non-string tool",
                    )));
                };
                tools.push(tool.to_owned());
            }
            Some(tools)
        } else {
            return Err(invalid_message(serde::de::Error::custom(
                "team handoff self-check scope is malformed",
            )));
        };
        let source: Option<String> = db
            .query_row(
                "SELECT value FROM session_state WHERE session_id=?1 AND key=?2",
                params![thread_id, super::persona_self_check::CHECK_SOURCE],
                |row| row.get(0),
            )
            .optional()?;
        handoff = Some(ThreadHandoff {
            runtime_mode: if supervised {
                RuntimeMode::Supervised
            } else {
                RuntimeMode::FullAccess
            },
            allowed_tools,
            consent_session_id: source.unwrap_or_else(|| thread_id.to_owned()),
            self_check: true,
        });
    }
    while let Some(row) = rows.next()? {
        let data: String = row.get(0)?;
        let message: Value = serde_json::from_str(&data).map_err(invalid_message)?;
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
                self_check: false,
            }
        } else {
            continue;
        };
        match &mut handoff {
            Some(latest) => latest.restrict_with(scope),
            None => handoff = Some(scope),
        }
    }
    if let Some(creator) = creator_authority(db, owner, thread_id)? {
        let mut grant = creator.handoff;
        if let Some(later) = handoff {
            grant.restrict_with(later);
        }
        handoff = Some(grant);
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

    #[test]
    fn self_check_defaults_false_and_old_grants_still_parse() {
        let old: ThreadHandoff = serde_json::from_value(json!({
            "runtimeMode": "full-access",
            "allowedTools": null,
            "consentSessionId": "origin",
        }))
        .unwrap();
        assert!(!old.self_check);
        let stored = serde_json::to_value(&old).unwrap();
        assert!(stored.get("selfCheck").is_none());
    }

    #[test]
    fn self_check_propagates_through_restriction_and_relay() {
        let checked: ThreadHandoff = serde_json::from_value(json!({
            "runtimeMode": "full-access",
            "allowedTools": ["todo"],
            "consentSessionId": "check-session",
            "selfCheck": true,
        }))
        .unwrap();
        let mut grant = ThreadHandoff::relay(true, None, "new-source", None);
        grant.restrict_with(checked);
        assert!(grant.self_check);
        assert_eq!(grant.consent_session_id, "new-source");
        let relayed = ThreadHandoff::relay(true, None, "ignored", Some(grant));
        assert!(relayed.self_check);
        assert_eq!(relayed.consent_session_id, "new-source");
    }

    fn seed_self_check(db: &Connection, value: &str) {
        db.execute(
            "INSERT INTO agent_threads (
                id, user_id, persona_agent_id, title, provider_id, model, runtime_mode,
                kind, skill_ids, status, created_at, updated_at
             ) VALUES ('thread', 'owner', 'agent', 'check', 'jait', 'm', 'full-access', 'delivery', '[]', 'idle', 1, 1)",
            [],
        )
        .unwrap();
        db.execute(
            "INSERT INTO session_state (session_id, key, value, updated_at)
             VALUES ('thread', 'thread.personaSelfCheck', ?1, 1)",
            params![value],
        )
        .unwrap();
    }

    #[test]
    fn recorded_self_check_seeds_authority_without_deliveries() {
        let db = Connection::open_in_memory().unwrap();
        crate::db::migrate_database(&db).unwrap();
        seed_self_check(&db, "[\"todo\"]");
        let handoff = for_thread(&db, "owner", "thread").unwrap().unwrap();
        assert!(handoff.self_check);
        assert!(!handoff.requires_supervision());
        assert_eq!(handoff.allowed_tools, Some(vec!["todo".to_owned()]));
        assert_eq!(handoff.consent_session_id, "thread");
        assert!(for_thread(&db, "absent", "thread").unwrap().is_none());
    }

    #[test]
    fn recorded_self_check_true_is_unrestricted_but_malformed_scopes_are_rejected() {
        for (value, expect_unrestricted) in [
            ("true", true),
            ("not json", false),
            ("\"self-check\"", false),
            ("[\"todo\", 1]", false),
            ("{}", false),
        ] {
            let db = Connection::open_in_memory().unwrap();
            crate::db::migrate_database(&db).unwrap();
            seed_self_check(&db, value);
            let result = for_thread(&db, "owner", "thread");
            if expect_unrestricted {
                let handoff = result.unwrap().unwrap();
                assert!(handoff.self_check);
                assert_eq!(handoff.allowed_tools, None);
            } else {
                assert!(result.is_err(), "stored scope {value} must be rejected");
            }
        }
    }
}
