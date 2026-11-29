//! Durable orchestration state and owner-scoped run history.
use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;

const RUN_COLUMNS: &str = "id, plan_id, title, status, paused, max_workers, error, created_at, updated_at, finished_at, definition";

#[derive(Deserialize)]
struct Definition {
    order: Vec<String>,
    tasks: Vec<TaskDefinition>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TaskDefinition {
    id: String,
    title: String,
    depends_on: Vec<String>,
    claims: Claims,
    max_attempts: u32,
}

#[derive(Deserialize)]
struct Claims {
    reads: Vec<String>,
    writes: Vec<String>,
    #[serde(default)]
    protects: Option<Vec<String>>,
}

pub enum AttemptHistory {
    RunMissing,
    TaskMissing,
    Found(Vec<Value>),
}

pub enum CancelRun {
    Found(Value),
    Missing,
    Final(String),
}

const CANCEL_REASON: &str = "cancelled by operator";
const RESTART_REASON: &str =
    "gateway restarted before the attempt finished; outcome unknown, not retried automatically";

pub struct PlanRunStore<'a>(pub &'a Connection);

fn stored_json(row: &Row<'_>, column: &str) -> rusqlite::Result<Value> {
    let raw: Option<String> = row.get(column)?;
    Ok(raw
        .as_deref()
        .and_then(|raw| serde_json::from_str(raw).ok())
        .unwrap_or(Value::Null))
}

impl PlanRunStore<'_> {
    pub fn recover_interrupted(&self, now: &str) -> rusqlite::Result<()> {
        let tx = Transaction::new_unchecked(self.0, TransactionBehavior::Immediate)?;
        tx.execute(
            "UPDATE orchestration_attempts AS a SET state = 'interrupted', error = ?1, finished_at = ?2
             WHERE a.state IN ('running', 'verifying') AND EXISTS (
                 SELECT 1 FROM orchestration_task_runs t
                 WHERE t.run_id = a.run_id AND t.task_id = a.task_id
                   AND t.current_attempt_id = a.id AND t.state IN ('running', 'verifying')
             )",
            params![RESTART_REASON, now],
        )?;
        tx.execute(
            "UPDATE orchestration_runs AS r SET status = 'interrupted', finished_at = NULL
             WHERE r.status <> 'cancelled' AND EXISTS (
                 SELECT 1 FROM orchestration_task_runs t
                 WHERE t.run_id = r.id AND t.state IN ('running', 'verifying')
             )",
            [],
        )?;
        tx.execute(
            "UPDATE orchestration_task_runs
             SET state = 'interrupted', current_attempt_id = NULL, last_error = ?1,
                 finished_at = ?2, updated_at = ?2
             WHERE state IN ('running', 'verifying')",
            params![RESTART_REASON, now],
        )?;
        tx.execute(
            "UPDATE orchestration_runs SET paused = 1, updated_at = ?1
             WHERE status IN ('running', 'interrupted')",
            [now],
        )?;
        tx.commit()
    }

    pub fn cancel(&self, owner: &str, run: &str, now: &str) -> rusqlite::Result<CancelRun> {
        let tx = Transaction::new_unchecked(self.0, TransactionBehavior::Immediate)?;
        let status: Option<String> = tx
            .query_row(
                "SELECT status FROM orchestration_runs WHERE user_id = ?1 AND id = ?2",
                params![owner, run],
                |row| row.get(0),
            )
            .optional()?;
        match status.as_deref() {
            None => return Ok(CancelRun::Missing),
            Some("running" | "interrupted") => {
                tx.execute(
                    "UPDATE orchestration_attempts AS a SET state = 'cancelled', error = ?2, finished_at = ?3
                     WHERE a.run_id = ?1 AND a.state IN ('running', 'verifying') AND EXISTS (
                         SELECT 1 FROM orchestration_task_runs t
                         WHERE t.run_id = a.run_id AND t.task_id = a.task_id
                           AND t.current_attempt_id = a.id AND t.state IN ('running', 'verifying')
                     )",
                    params![run, CANCEL_REASON, now],
                )?;
                tx.execute(
                    "UPDATE orchestration_task_runs
                     SET state = 'cancelled', current_attempt_id = NULL, finished_at = ?2, updated_at = ?2
                     WHERE run_id = ?1 AND state NOT IN ('passed', 'failed', 'cancelled')",
                    params![run, now],
                )?;
                tx.execute(
                    "UPDATE orchestration_runs SET status = 'cancelled', error = ?3, finished_at = ?4, updated_at = ?4
                     WHERE user_id = ?1 AND id = ?2",
                    params![owner, run, CANCEL_REASON, now],
                )?;
            }
            Some("cancelled") => {}
            Some(final_state) => return Ok(CancelRun::Final(final_state.to_owned())),
        }
        let view = PlanRunStore(&tx)
            .get(owner, run)?
            .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        tx.commit()?;
        Ok(CancelRun::Found(view))
    }

    pub fn list(&self, owner: &str) -> rusqlite::Result<Vec<Value>> {
        let mut statement = self.0.prepare(&format!(
            "SELECT {RUN_COLUMNS} FROM orchestration_runs WHERE user_id = ?1 ORDER BY created_at DESC"
        ))?;
        statement
            .query_map([owner], |row| self.project(row))?
            .collect()
    }

    pub fn get(&self, owner: &str, id: &str) -> rusqlite::Result<Option<Value>> {
        self.0
            .query_row(
                &format!(
                    "SELECT {RUN_COLUMNS} FROM orchestration_runs WHERE user_id = ?1 AND id = ?2"
                ),
                params![owner, id],
                |row| self.project(row),
            )
            .optional()
    }

    fn project(&self, row: &Row<'_>) -> rusqlite::Result<Value> {
        let id: String = row.get("id")?;
        let definition: String = row.get("definition")?;
        let definition: Definition = serde_json::from_str(&definition).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                row.as_ref()
                    .column_index("definition")
                    .expect("selected definition"),
                rusqlite::types::Type::Text,
                Box::new(error),
            )
        })?;
        let tasks = self.tasks(&id, definition)?;
        Ok(json!({
            "id": id,
            "planId": row.get::<_, Option<String>>("plan_id")?,
            "title": row.get::<_, String>("title")?,
            "status": row.get::<_, String>("status")?,
            "paused": row.get::<_, bool>("paused")?,
            "maxWorkers": row.get::<_, i64>("max_workers")?,
            "error": row.get::<_, Option<String>>("error")?,
            "createdAt": row.get::<_, String>("created_at")?,
            "updatedAt": row.get::<_, String>("updated_at")?,
            "finishedAt": row.get::<_, Option<String>>("finished_at")?,
            "workerSessionId": format!("workflow:{id}"),
            // A native workflow owner must supply live approvals. A chat
            // session with the same string ID does not grant access.
            "pendingApprovals": [],
            "tasks": tasks,
        }))
    }

    fn tasks(&self, run: &str, definition: Definition) -> rusqlite::Result<Vec<Value>> {
        let by_id: HashMap<_, _> = definition
            .tasks
            .iter()
            .map(|task| (task.id.as_str(), task))
            .collect();
        let mut statement = self.0.prepare(
            "SELECT task_id, state, attempt_count, current_attempt_id, last_error, agent_ref, \
             worktree_ref, verification, result, started_at, finished_at \
             FROM orchestration_task_runs WHERE run_id = ?1",
        )?;
        let mut rows = statement.query([run])?;
        let mut views = HashMap::new();
        while let Some(row) = rows.next()? {
            let id: String = row.get("task_id")?;
            let Some(task) = by_id.get(id.as_str()) else {
                continue;
            };
            let view = json!({
                "taskId": id,
                "title": task.title,
                "state": row.get::<_, String>("state")?,
                "dependsOn": task.depends_on,
                "resources": {
                    "reads": task.claims.reads,
                    "writes": task.claims.writes,
                    "protects": task.claims.protects.as_deref().unwrap_or_default(),
                },
                "attemptCount": row.get::<_, i64>("attempt_count")?,
                "maxAttempts": task.max_attempts,
                "currentAttemptId": row.get::<_, Option<String>>("current_attempt_id")?,
                "lastError": row.get::<_, Option<String>>("last_error")?,
                "agentRef": row.get::<_, Option<String>>("agent_ref")?,
                "worktreeRef": row.get::<_, Option<String>>("worktree_ref")?,
                "verification": stored_json(row, "verification")?,
                "result": stored_json(row, "result")?,
                "startedAt": row.get::<_, Option<String>>("started_at")?,
                "finishedAt": row.get::<_, Option<String>>("finished_at")?,
            });
            views.insert(id, view);
        }
        Ok(definition
            .order
            .iter()
            .filter_map(|id| views.get(id).cloned())
            .collect())
    }

    pub fn attempts(&self, owner: &str, run: &str, task: &str) -> rusqlite::Result<AttemptHistory> {
        let task_exists = self.0.query_row(
            "SELECT EXISTS (SELECT 1 FROM orchestration_task_runs WHERE run_id = ?2 AND task_id = ?3) \
             FROM orchestration_runs WHERE user_id = ?1 AND id = ?2",
            params![owner, run, task],
            |row| row.get::<_, bool>(0),
        ).optional()?;
        match task_exists {
            None => return Ok(AttemptHistory::RunMissing),
            Some(false) => return Ok(AttemptHistory::TaskMissing),
            Some(true) => {}
        }
        let mut statement = self.0.prepare(
            "SELECT id, attempt_no, state, agent_ref, worktree_ref, outcome, error, started_at, finished_at \
             FROM orchestration_attempts WHERE run_id = ?1 AND task_id = ?2 ORDER BY attempt_no",
        )?;
        let attempts = statement
            .query_map(params![run, task], |row| {
                let outcome = stored_json(row, "outcome")?;
                Ok(json!({
                    "id": row.get::<_, String>("id")?,
                    "attemptNo": row.get::<_, i64>("attempt_no")?,
                    "state": row.get::<_, String>("state")?,
                    "agentRef": row.get::<_, Option<String>>("agent_ref")?,
                    "worktreeRef": row.get::<_, Option<String>>("worktree_ref")?,
                    "error": row.get::<_, Option<String>>("error")?,
                    "startedAt": row.get::<_, String>("started_at")?,
                    "finishedAt": row.get::<_, Option<String>>("finished_at")?,
                    "result": outcome["report"],
                    "verification": outcome["verification"],
                }))
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(AttemptHistory::Found(attempts))
    }
}
