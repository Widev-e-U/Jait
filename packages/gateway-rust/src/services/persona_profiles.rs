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
    for runtime_field in ["activeTasks", "liveState", "checkHistory"] {
        if let Some(fields) = profile.as_object_mut() {
            fields.remove(runtime_field);
        }
    }
    if !valid_reporting_line(&tx, user_id, id, profile["reportsToId"].as_str())? {
        return Ok(SaveOutcome::InvalidReportingLine);
    }
    profile["updatedAt"] = json!(now);
    tx.execute(
        "INSERT INTO persona_agents (id, user_id, data, updated_at) VALUES (?1, ?2, ?3, ?4) \
         ON CONFLICT(id) DO UPDATE SET data = excluded.data, updated_at = excluded.updated_at \
         WHERE persona_agents.user_id = excluded.user_id",
        params![id, user_id, profile.to_string(), now],
    )?;
    let pause = if profile["paused"] == true {
        ProfilePause::record(&tx, user_id, id, &now)?
    } else {
        ProfilePause::default()
    };
    tx.commit()?;
    Ok(SaveOutcome::Saved { profile, pause })
}

/// Delete one owner-scoped profile and detach reports and thread references in
/// the same transaction. Returns false when no owned row matched.
pub fn delete(conn: &Connection, user_id: &str, id: &str, now: String) -> rusqlite::Result<bool> {
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    let changed = tx.execute(
        "DELETE FROM persona_agents WHERE id = ?1 AND user_id = ?2",
        params![id, user_id],
    )?;
    if changed == 0 {
        return Ok(false);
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
    tx.commit()?;
    Ok(true)
}
