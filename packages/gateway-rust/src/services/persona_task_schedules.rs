//! Port of `packages/gateway/src/services/persona-task-schedules.ts`.
//!
//! Task links stored in agent profile JSON are detached when their backing
//! scheduled job disappears (unlinked job id, deleted job, or removed schedule).

use std::collections::HashSet;

use rusqlite::{Connection, params_from_iter};
use serde_json::Value;

/// Remove `jobId` links whose backing scheduled job is gone and clear their
/// `cron` schedule. Returns `None` when the profile is unchanged, mirroring the
/// TS identity-preserving early return.
pub fn detach_task_schedules(profile: &Value, removed: &HashSet<String>) -> Option<Value> {
    let tasks = profile.get("tasks")?.as_array()?;
    if removed.is_empty() {
        return None;
    }
    let mut changed = false;
    let mut next_tasks = Vec::with_capacity(tasks.len());
    for task in tasks {
        let job_id = task.get("jobId").and_then(Value::as_str);
        if job_id.is_some_and(|job_id| removed.contains(job_id)) {
            changed = true;
            let mut updated = task.as_object().cloned().unwrap_or_default();
            updated.remove("jobId");
            updated.insert("cron".into(), Value::String(String::new()));
            next_tasks.push(Value::Object(updated));
        } else {
            next_tasks.push(task.clone());
        }
    }
    if !changed {
        return None;
    }
    let mut next_profile = profile.clone();
    if let Some(object) = next_profile.as_object_mut() {
        object.insert("tasks".into(), Value::Array(next_tasks));
    }
    Some(next_profile)
}

/// Reconcile a profile against the user's scheduled jobs: any task `jobId` that
/// does not belong to an existing job owned by `user_id` is detached.
pub fn reconcile_task_schedules(
    conn: &Connection,
    user_id: &str,
    profile: &Value,
) -> rusqlite::Result<Value> {
    let Some(tasks) = profile.get("tasks").and_then(Value::as_array) else {
        return Ok(profile.clone());
    };
    let mut link_ids: Vec<String> = Vec::new();
    for task in tasks {
        if let Some(job_id) = task.get("jobId").and_then(Value::as_str)
            && !link_ids.iter().any(|existing| existing == job_id)
        {
            link_ids.push(job_id.to_owned());
        }
    }
    if link_ids.is_empty() {
        return Ok(profile.clone());
    }
    let placeholders = (0..link_ids.len())
        .map(|index| format!("?{}", index + 2))
        .collect::<Vec<_>>()
        .join(", ");
    let sql =
        format!("SELECT id FROM scheduled_jobs WHERE user_id = ?1 AND id IN ({placeholders})");
    let mut statement = conn.prepare(&sql)?;
    let params = std::iter::once(user_id).chain(link_ids.iter().map(String::as_str));
    let rows = statement.query_map(params_from_iter(params), |row| row.get::<_, String>(0))?;
    let mut existing = HashSet::new();
    for row in rows {
        existing.insert(row?);
    }
    let removed: HashSet<String> = link_ids
        .into_iter()
        .filter(|job_id| !existing.contains(job_id))
        .collect();
    Ok(detach_task_schedules(profile, &removed).unwrap_or_else(|| profile.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;
    use serde_json::json;

    fn setup() -> Connection {
        let conn = Connection::open_in_memory().expect("in-memory db");
        conn.execute_batch("CREATE TABLE scheduled_jobs (id TEXT PRIMARY KEY, user_id TEXT);")
            .expect("schema");
        conn
    }

    #[test]
    fn detach_removes_job_link_and_clears_cron() {
        let profile = json!({
            "tasks": [
                {"title": "keep", "cron": "0 9 * * *", "jobId": "job-1"},
                {"title": "drop", "cron": "0 10 * * *", "jobId": "job-2"}
            ]
        });
        let removed = HashSet::from(["job-2".to_owned()]);
        let next = detach_task_schedules(&profile, &removed).expect("changed");
        let tasks = next["tasks"].as_array().unwrap();
        assert_eq!(tasks[0]["jobId"], "job-1");
        assert_eq!(tasks[0]["cron"], "0 9 * * *");
        assert!(tasks[1].get("jobId").is_none());
        assert_eq!(tasks[1]["cron"], "");
        assert_eq!(tasks[1]["title"], "drop");
    }

    #[test]
    fn detach_returns_none_when_nothing_matches_or_profile_malformed() {
        let profile = json!({"tasks": [{"jobId": "job-1", "cron": "0 9 * * *"}]});
        assert!(detach_task_schedules(&profile, &HashSet::new()).is_none());
        assert!(detach_task_schedules(&profile, &HashSet::from(["other".to_owned()])).is_none());
        assert!(
            detach_task_schedules(&json!({"name": "x"}), &HashSet::from(["a".to_owned()]))
                .is_none()
        );
        assert!(
            detach_task_schedules(&json!({"tasks": "nope"}), &HashSet::from(["a".to_owned()]))
                .is_none()
        );
    }

    #[test]
    fn reconcile_keeps_user_owned_jobs_and_detaches_missing_or_foreign_jobs() {
        let conn = setup();
        conn.execute(
            "INSERT INTO scheduled_jobs (id, user_id) VALUES ('mine', 'u1')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO scheduled_jobs (id, user_id) VALUES ('foreign', 'u2')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO scheduled_jobs (id, user_id) VALUES ('unowned', NULL)",
            [],
        )
        .unwrap();
        let profile = json!({
            "tasks": [
                {"jobId": "mine", "cron": "0 9 * * *"},
                {"jobId": "foreign", "cron": "0 10 * * *"},
                {"jobId": "unowned", "cron": "0 11 * * *"},
                {"jobId": "missing", "cron": "0 12 * * *"},
                {"title": "unlinked", "cron": "0 13 * * *"}
            ]
        });
        let reconciled = reconcile_task_schedules(&conn, "u1", &profile).unwrap();
        let tasks = reconciled["tasks"].as_array().unwrap();
        assert_eq!(tasks[0]["jobId"], "mine");
        assert_eq!(tasks[0]["cron"], "0 9 * * *");
        for index in 1..=3 {
            assert!(tasks[index].get("jobId").is_none(), "task {index}");
            assert_eq!(tasks[index]["cron"], "");
        }
        assert!(tasks[4].get("jobId").is_none());
        assert_eq!(tasks[4]["cron"], "0 13 * * *");
    }

    #[test]
    fn reconcile_is_noop_without_task_links() {
        let conn = setup();
        let profile = json!({"tasks": [{"title": "manual", "cron": "0 9 * * *"}]});
        assert_eq!(
            reconcile_task_schedules(&conn, "u1", &profile).unwrap(),
            profile
        );
        let other = json!({"name": "no tasks"});
        assert_eq!(
            reconcile_task_schedules(&conn, "u1", &other).unwrap(),
            other
        );
    }
}
