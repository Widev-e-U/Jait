//! Owner-scoped persistent agent profile storage shared by HTTP and mounted tools.
//!
//! Provider availability is checked by the caller before [`save`]; this module owns
//! reporting-line integrity, schedule reconciliation, detachment on delete and the
//! single SQL transaction boundaries so both entry points observe identical state.
use super::plan_runs::ProfilePause;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde_json::{Map, Value, json};
use std::collections::HashSet;

pub(crate) enum SaveOutcome {
    Saved { profile: Value, pause: ProfilePause },
    NotFound,
    InvalidReportingLine,
    StorageFull,
    Unconfirmed,
}

fn remove_runtime_fields(fields: &mut Map<String, Value>) {
    for field in ["activeTasks", "liveState", "checkHistory","reviewState"] {
        fields.remove(field);
    }
}

fn persona_agent_json(row: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    let id: String = row.get(0)?;
    let user_id: String = row.get(1)?;
    let data: String = row.get(2)?;
    let updated_at: Option<String> = row.get(3)?;
    let mut object = match serde_json::from_str::<Value>(&data) {
        Ok(Value::Object(map)) => map,
        _ => Map::new(),
    };
    // Older rows can predate the write filter. Only live queries supply diagnostics.
    remove_runtime_fields(&mut object);
    object.insert("id".to_string(), Value::String(id));
    object.insert("userId".to_string(), Value::String(user_id));
    object.insert("requiresApproval".to_string(), Value::Bool(false));
    object.insert(
        "updatedAt".to_string(),
        updated_at.map(Value::String).unwrap_or(Value::Null),
    );
    Ok(Value::Object(object))
}

pub fn select(conn: &Connection, id: &str, user_id: &str) -> rusqlite::Result<Option<Value>> {
    conn.query_row(
        "SELECT id, user_id, data, updated_at FROM persona_agents WHERE id = ?1 AND user_id = ?2",
        params![id, user_id],
        persona_agent_json,
    )
    .optional()
}

/// Diagnostics are derived only for a single owner-scoped inspection.
pub(crate) fn inspect(conn: &Connection, id: &str, user: &str) -> rusqlite::Result<Option<Value>> {
    let Some(mut profile) = select(conn, id, user)? else {
        return Ok(None);
    };
    profile["checkHistory"] = json!(super::persona_self_check::history(conn, user, id)?);
    if let Some(view)=super::persona_self_check::review_states(conn,user,Some(id))?.remove(id) {
        profile["reviewState"]=view;
    }
    Ok(Some(profile))
}

/// Raw owner-scoped profiles in newest-first order. Callers may enrich live
/// task fields without changing the persisted record.
pub fn list(conn: &Connection, user_id: &str) -> rusqlite::Result<Vec<Value>> {
    let mut profiles = conn.prepare(
        "SELECT id, user_id, data, updated_at FROM persona_agents WHERE user_id = ?1 \
         ORDER BY updated_at DESC",
    )?;
    profiles
        .query_map([user_id], persona_agent_json)?
        .collect::<rusqlite::Result<Vec<_>>>()
}

pub fn valid_reporting_line(
    conn: &Connection,
    owner: &str,
    agent_id: &str,
    manager_id: Option<&str>,
) -> rusqlite::Result<bool> {
    let mut seen = HashSet::from([agent_id.to_owned()]);
    let mut next = manager_id.map(str::to_owned);
    while let Some(manager) = next {
        if !seen.insert(manager.clone()) {
            return Ok(false);
        }
        let Some(profile) = select(conn, &manager, owner)? else {
            return Ok(false);
        };
        next = profile["reportsToId"].as_str().map(str::to_owned);
    }
    Ok(true)
}

/// Save an already schema-validated profile. The owner check, schedule
/// reconciliation, reporting-line validation, upsert and Plan Run pause are one transaction.
pub(crate) fn save(
    conn: &Connection,
    user_id: &str,
    id: &str,
    mut profile: Value,
    now: String,
) -> rusqlite::Result<SaveOutcome> {
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    let stored_owner: Option<String> = tx
        .query_row(
            "SELECT user_id FROM persona_agents WHERE id = ?1",
            [id],
            |row| row.get(0),
        )
        .optional()?;
    if stored_owner.is_some_and(|owner| owner != user_id) {
        return Ok(SaveOutcome::NotFound);
    }
    profile =
        crate::services::persona_task_schedules::reconcile_task_schedules(&tx, user_id, &profile)?;
    if let Some(fields) = profile.as_object_mut() {
        remove_runtime_fields(fields);
    }
    if !valid_reporting_line(&tx, user_id, id, profile["reportsToId"].as_str())? {
        return Ok(SaveOutcome::InvalidReportingLine);
    }
    profile["updatedAt"] = json!(now);
    let data = profile.to_string();
    let changed = tx.execute(
        "INSERT INTO persona_agents (id, user_id, data, updated_at) VALUES (?1, ?2, ?3, ?4) \
         ON CONFLICT(id) DO UPDATE SET data = excluded.data, updated_at = excluded.updated_at \
         WHERE persona_agents.user_id = excluded.user_id",
        params![id, user_id, data, now],
    )?;
    if changed != 1 {
        return Ok(SaveOutcome::Unconfirmed);
    }
    let pause = if profile["paused"] == true {
        ProfilePause::record(&tx, user_id, id, &now)?
    } else {
        ProfilePause::default()
    };
    let confirmed = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM persona_agents
                       WHERE id = ?1 AND user_id = ?2 AND data = ?3 AND updated_at = ?4)",
        params![id, user_id, data, now],
        |row| row.get::<_, bool>(0),
    )?;
    if !confirmed {
        return Ok(SaveOutcome::Unconfirmed);
    }
    tx.commit()?;
    Ok(SaveOutcome::Saved { profile, pause })
}

pub(crate) enum DeleteOutcome {
    Deleted,
    NotFound,
    Unconfirmed,
}

/// Remove the owned profile and confirm detachment before committing either change.
pub(crate) fn delete(
    conn: &Connection,
    user_id: &str,
    id: &str,
    now: String,
) -> rusqlite::Result<DeleteOutcome> {
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    let owned = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM persona_agents WHERE id = ?1 AND user_id = ?2)",
        params![id, user_id],
        |row| row.get::<_, bool>(0),
    )?;
    if !owned {
        return Ok(DeleteOutcome::NotFound);
    }
    let changed = tx.execute(
        "DELETE FROM persona_agents WHERE id = ?1 AND user_id = ?2",
        params![id, user_id],
    )?;
    if changed != 1 {
        return Ok(DeleteOutcome::Unconfirmed);
    }
    tx.execute(
        "UPDATE persona_agents SET data = json_set(data, '$.reportsToId', NULL, '$.updatedAt', ?3), \
         updated_at = ?3 WHERE user_id = ?2 \
         AND CASE WHEN json_valid(data) THEN json_extract(data, '$.reportsToId') END = ?1",
        params![id, user_id, now],
    )?;
    tx.execute(
        "UPDATE agent_threads SET persona_agent_id = NULL WHERE persona_agent_id = ?1 AND user_id = ?2",
        params![id, user_id],
    )?;
    let confirmed = tx.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM persona_agents WHERE id = ?1)
            AND NOT EXISTS(SELECT 1 FROM persona_agents WHERE user_id = ?2
                AND CASE WHEN json_valid(data) THEN json_extract(data, '$.reportsToId') END = ?1)
            AND NOT EXISTS(SELECT 1 FROM agent_threads
                WHERE persona_agent_id = ?1 AND user_id = ?2)",
        params![id, user_id],
        |row| row.get::<_, bool>(0),
    )?;
    if !confirmed {
        return Ok(DeleteOutcome::Unconfirmed);
    }
    tx.commit()?;
    Ok(DeleteOutcome::Deleted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::routes::{auth::AuthState, threads::ThreadRoutes};

    #[tokio::test]
    async fn mounted_profile_removal_requires_confirmed_storage_and_links() {
        let db = Connection::open_in_memory().unwrap();
        crate::db::migrate_database(&db).unwrap();
        db.execute_batch(
            r#"INSERT INTO persona_agents (id, user_id, data, updated_at) VALUES
                ('lead', 'owner', '{}', 'old'),
                ('report', 'owner', '{"reportsToId":"lead"}', 'old'),
                ('legacy', 'owner', '{', 'old'),
                ('other-report', 'other', '{"reportsToId":"lead"}', 'old');
               INSERT INTO agent_threads
                   (id, user_id, title, provider_id, created_at, updated_at, persona_agent_id)
               VALUES ('owned-thread', 'owner', 'Owned', 'jait', 'old', 'old', 'lead'),
                      ('other-thread', 'other', 'Other', 'jait', 'old', 'old', 'lead');"#,
        )
        .unwrap();
        let auth = AuthState::new(db, "profile-removal-fixture".into()).unwrap();
        let routes = ThreadRoutes::new(auth.clone());
        let remove = |owner| {
            routes.persona_profile_tool(owner, false, json!({"action":"delete","id":"lead"}))
        };
        let missing = json!({"ok":false,"message":"Agent profile not found."});
        assert_eq!(remove("other").await.unwrap(), missing);

        for fault in [
            "CREATE TRIGGER removal_fault BEFORE DELETE ON persona_agents
             BEGIN SELECT RAISE(IGNORE); END;",
            "CREATE TRIGGER removal_fault AFTER DELETE ON persona_agents
             BEGIN INSERT INTO persona_agents (id, user_id, data, updated_at)
                 VALUES (OLD.id, OLD.user_id, OLD.data, OLD.updated_at); END;",
            "CREATE TRIGGER removal_fault BEFORE UPDATE OF data ON persona_agents
             BEGIN SELECT RAISE(IGNORE); END;",
            "CREATE TRIGGER removal_fault BEFORE UPDATE OF persona_agent_id ON agent_threads
             BEGIN SELECT RAISE(IGNORE); END;",
            "CREATE TRIGGER removal_fault BEFORE DELETE ON persona_agents
             BEGIN SELECT RAISE(ABORT, 'fixture storage diagnostic'); END;",
        ] {
            auth.with_database(move |db| {
                db.execute_batch(fault)?;
                Ok(())
            })
            .await
            .unwrap();
            assert_eq!(
                remove("owner").await.unwrap(),
                json!({"ok":false,"message":"Unable to remove agent profile."})
            );
            auth.with_database(|db| {
                assert!(select(db, "lead", "owner")?.is_some());
                let report = select(db, "report", "owner")?.unwrap();
                assert_eq!(report["reportsToId"], "lead");
                assert_eq!(report["updatedAt"], "old");
                let linked: String = db.query_row(
                    "SELECT persona_agent_id FROM agent_threads WHERE id = 'owned-thread'",
                    [],
                    |row| row.get(0),
                )?;
                assert_eq!(linked, "lead");
                db.execute_batch("DROP TRIGGER removal_fault")?;
                Ok(())
            })
            .await
            .unwrap();
        }

        assert_eq!(
            remove("owner").await.unwrap(),
            json!({
                "ok":true,
                "message":"Agent deleted; direct reports and thread references were detached.",
                "data":{"id":"lead"}
            })
        );
        assert_eq!(remove("owner").await.unwrap(), missing);
        auth.with_database(|db| {
            assert!(select(db, "lead", "owner")?.is_none());
            assert!(select(db, "report", "owner")?.unwrap()["reportsToId"].is_null());
            assert_eq!(select(db, "legacy", "owner")?.unwrap()["updatedAt"], "old");
            assert_eq!(
                select(db, "other-report", "other")?.unwrap()["reportsToId"],
                "lead"
            );
            let owned: Option<String> = db.query_row(
                "SELECT persona_agent_id FROM agent_threads WHERE id = 'owned-thread'",
                [],
                |row| row.get(0),
            )?;
            let other: String = db.query_row(
                "SELECT persona_agent_id FROM agent_threads WHERE id = 'other-thread'",
                [],
                |row| row.get(0),
            )?;
            assert_eq!(owned, None);
            assert_eq!(other, "lead");
            Ok(())
        })
        .await
        .unwrap();
    }
}
