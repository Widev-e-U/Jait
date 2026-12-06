//! Durable orchestration state and owner-scoped run history.
use super::{
    agent_control::{AgentControlService, DEFAULT_HALTED_MESSAGE},
    plans::PlanService,
    repositories::RepositoryService,
};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;

pub(crate) enum IntegrationRepository {
    Local(std::path::PathBuf),
    Unavailable,
}

const RUN_COLUMNS: &str = "id, plan_id, title, status, paused, max_workers, error, created_at, updated_at, finished_at, definition";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Definition {
    order: Vec<String>,
    tasks: Vec<TaskDefinition>,
    origin_session_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TaskDefinition {
    id: String,
    title: String,
    depends_on: Vec<String>,
    claims: Claims,
    max_attempts: u32,
    worker: Option<StoredWorker>,
    tools: Option<Vec<String>>,
}

#[derive(Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "lowercase",
    rename_all_fields = "camelCase"
)]
enum StoredWorker {
    Jait {
        model: Option<String>,
    },
    Acp {
        provider_id: String,
    },
    Agent {
        agent_id: String,
        name: Option<String>,
        base: Option<Box<StoredWorker>>,
    },
    #[serde(other)]
    None,
}

impl StoredWorker {
    fn label(&self) -> String {
        match self {
            Self::Jait { model: Some(model) } if !model.is_empty() => format!("jait:{model}"),
            Self::Jait { .. } => "jait".into(),
            Self::Acp { provider_id } => format!("acp:{provider_id}"),
            Self::Agent { agent_id, name, .. } => {
                format!("agent:{}", name.as_deref().unwrap_or(agent_id))
            }
            Self::None => "none".into(),
        }
    }
}

impl TaskDefinition {
    fn projected_tools(&self) -> Vec<&str> {
        if let Some(tools) = &self.tools {
            return tools.iter().map(String::as_str).collect();
        }
        // Older Node runs stored neither the worker nor its default file tools.
        let worker = match &self.worker {
            Some(StoredWorker::Agent {
                base: Some(base), ..
            }) => Some(base.as_ref()),
            worker => worker.as_ref(),
        };
        if !matches!(worker, None | Some(StoredWorker::Jait { .. })) {
            return vec![];
        }
        if self
            .claims
            .writes
            .iter()
            .any(|key| !key.starts_with("name:"))
        {
            return vec!["file.read", "file.list", "file.write", "file.patch"];
        }
        if self
            .claims
            .reads
            .iter()
            .any(|key| !key.starts_with("name:"))
        {
            return vec!["file.read", "file.list"];
        }
        vec![]
    }
}

#[derive(Deserialize)]
struct Claims {
    reads: Vec<String>,
    writes: Vec<String>,
    #[serde(default)]
    protects: Option<Vec<String>>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TextTask {
    pub id: String,
    pub title: String,
    pub description: String,
    pub timeout_seconds: u64,
    pub max_attempts: u32,
}

pub enum CreateRun {
    Created(Value),
    Missing,
    Halted,
    Full,
    Invalid(Vec<Value>),
    Unsupported,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InspectionDecision {
    task_id: String,
    decision: InspectionAction,
    note: String,
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum InspectionAction {
    Retry,
    Fail,
}

impl InspectionDecision {
    pub fn valid(&self) -> bool {
        !self.task_id.is_empty() && (1..=500).contains(&self.note.chars().count())
    }
}

pub enum ResumeRun {
    Resumed(Value),
    Missing,
    Halted,
    Unsupported,
    Full,
    Conflict(String),
}

pub(super) struct TextAttempt {
    pub run: String,
    pub owner: String,
    pub id: String,
    pub task: TextTask,
    pub number: u32,
}

pub(super) enum TextOutcome {
    Passed(Value),
    Failed {
        error: String,
        report: Option<Value>,
        retryable: bool,
    },
    Interrupted(&'static str),
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

// An explicit marker distinguishes this worker's durable queue from Node runs.
const TEXT_QUEUE: &str = "text-only-v1";
const MANUAL_RETRY_BUDGET: u32 = 1;

fn issue(code: &str, id: Option<&str>, message: impl Into<String>) -> Value {
    json!({"code":code,"taskId":id,"message":message.into()})
}

fn empty_list(value: Option<&Value>) -> bool {
    value.is_none_or(|value| value.as_array().is_some_and(Vec::is_empty))
}

fn integer(value: Option<&Value>, default: u64, maximum: u64) -> Option<u64> {
    let number = match value {
        None => default,
        Some(value) => value.as_u64()?,
    };
    (1..=maximum).contains(&number).then_some(number)
}

fn text_task(raw: &Value) -> Result<TextTask, CreateRun> {
    let invalid = |code, id, message| CreateRun::Invalid(vec![issue(code, id, message)]);
    let Some(task) = raw.as_object() else {
        return Err(invalid("invalid_shape", None, "task #1 must be an object"));
    };
    let id = task.get("id").and_then(Value::as_str).unwrap_or_default();
    if id.len() > 64
        || !id.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte))
    {
        return Err(invalid(
            "invalid_task_id",
            None,
            "task #1 needs an id of letters, digits, \".\", \"_\" or \"-\" (max 64)",
        ));
    }
    let title = task
        .get("title")
        .and_then(Value::as_str)
        .map(crate::text::js_trim)
        .unwrap_or_default();
    if title.is_empty() || title.encode_utf16().count() > 200 {
        return Err(invalid(
            "invalid_title",
            Some(id),
            "title must be 1-200 characters",
        ));
    }
    let description = match task.get("description") {
        None => "",
        Some(Value::String(value)) => crate::text::js_trim(value),
        _ => {
            return Err(invalid(
                "invalid_shape",
                Some(id),
                "description must be a string",
            ));
        }
    };
    if description.encode_utf16().count() > 4000 {
        return Err(invalid(
            "invalid_description",
            Some(id),
            "description must be at most 4000 characters",
        ));
    }
    let Some(max_attempts) = integer(task.get("maxAttempts"), 2, 5) else {
        return Err(invalid(
            "invalid_attempts",
            Some(id),
            "maxAttempts must be an integer from 1 to 5",
        ));
    };
    let Some(timeout_seconds) = integer(task.get("timeoutSeconds"), 1800, 86_400) else {
        return Err(invalid(
            "invalid_timeout",
            Some(id),
            "timeoutSeconds must be an integer from 1 to 86400",
        ));
    };
    // Omitted resources imply write access to the project. Admit only explicit
    // empty claims, no verification commands and the in-process Jait worker.
    if !task
        .get("resources")
        .and_then(Value::as_object)
        .is_some_and(|claims| {
            claims
                .keys()
                .all(|key| ["reads", "writes", "protects"].contains(&key.as_str()))
                && claims.values().all(|claim| empty_list(Some(claim)))
        })
        || !empty_list(task.get("dependsOn"))
        || !empty_list(task.get("verification"))
        || !task
            .get("worker")
            .is_none_or(|worker| worker["kind"] == "jait")
        || !task
            .get("priority")
            .is_none_or(|p| p.as_i64().is_some_and(|p| (-10..=10).contains(&p)))
    {
        return Err(CreateRun::Unsupported);
    }
    Ok(TextTask {
        id: id.into(),
        title: title.into(),
        description: description.into(),
        timeout_seconds,
        max_attempts: max_attempts as u32,
    })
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

fn text_queue_full(db: &Connection, owner: &str) -> rusqlite::Result<bool> {
    let (total, owned): (i64, i64) = db.query_row(
        "SELECT count(*), coalesce(sum(user_id = ?1), 0) FROM orchestration_runs
         WHERE status = 'running' AND paused = 0 AND json_valid(definition)
           AND json_extract(definition, '$.rustQueue') = ?2",
        params![owner, TEXT_QUEUE],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    Ok(total >= 64 || owned >= 8)
}

impl PlanRunStore<'_> {
    pub fn create_text_run(
        &self,
        owner: &str,
        plan: &str,
        max_workers: u8,
    ) -> rusqlite::Result<CreateRun> {
        let tx = Transaction::new_unchecked(self.0, TransactionBehavior::Immediate)?;
        let now = now();
        if AgentControlService::new(&tx, &|| now.clone()).is_halted(owner)? {
            return Ok(CreateRun::Halted);
        }
        let Some(plan) = PlanService::new(&tx)
            .get(plan)?
            .filter(|plan| plan.user_id.as_deref() == Some(owner))
        else {
            return Ok(CreateRun::Missing);
        };
        let unapproved: Vec<_> = plan
            .tasks
            .iter()
            .filter(|task| task.is_object() && task["status"] != "approved")
            .map(|task| {
                let id = task["id"].as_str();
                let label = id
                    .map(|id| format!("\"{id}\""))
                    .unwrap_or_else(|| "(unnamed)".into());
                let status = task["status"].as_str().unwrap_or("not approved");
                issue(
                    "task_not_approved",
                    id,
                    format!("task {label} is {status}; approve it before running the plan"),
                )
            })
            .collect();
        if !unapproved.is_empty() {
            return Ok(CreateRun::Invalid(unapproved));
        }
        let task = match plan.tasks.as_slice() {
            [] => {
                return Ok(CreateRun::Invalid(vec![issue(
                    "empty_plan",
                    None,
                    "a plan needs at least one task",
                )]));
            }
            [single] => match text_task(single) {
                Ok(task) => task,
                Err(result) => return Ok(result),
            },
            _ => return Ok(CreateRun::Unsupported),
        };
        if text_queue_full(&tx, owner)? {
            return Ok(CreateRun::Full);
        }
        let run = crate::db::identifiers::uuidv7().to_string();
        let mut definition = json!(task);
        definition["dependsOn"] = json!([]);
        definition["claims"] = json!({"reads":[],"writes":[]});
        definition["worker"] = json!({"kind":"jait"});
        definition["priority"] = plan.tasks[0].get("priority").cloned().unwrap_or(json!(0));
        definition["verification"] = json!([]);
        let definition =
            json!({"order":[task.id], "tasks":[definition], "rustQueue":TEXT_QUEUE}).to_string();
        tx.execute(
            "INSERT INTO orchestration_runs (id, plan_id, user_id, repo_id, title, status, max_workers, definition, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, 'running', ?6, ?7, ?8, ?8)",
            params![run, plan.id, owner, plan.repo_id, plan.title, max_workers, definition, now],
        )?;
        tx.execute(
            "INSERT INTO orchestration_task_runs (run_id, task_id, state, updated_at) VALUES (?1, ?2, 'ready', ?3)",
            params![run, task.id, now],
        )?;
        let view = PlanRunStore(&tx)
            .get(owner, &run)?
            .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        tx.commit()?;
        Ok(CreateRun::Created(view))
    }

    pub fn resume_text_run(
        &self,
        owner: &str,
        run: &str,
        decisions: &[InspectionDecision],
    ) -> rusqlite::Result<ResumeRun> {
        let tx = Transaction::new_unchecked(self.0, TransactionBehavior::Immediate)?;
        let saved = tx.query_row(
            "SELECT status, paused, definition FROM orchestration_runs WHERE id = ?1 AND user_id = ?2",
            params![run, owner],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, bool>(1)?, row.get::<_, String>(2)?)),
        ).optional()?;
        let Some((status, paused, definition)) = saved else {
            return Ok(ResumeRun::Missing);
        };
        let now = now();
        if AgentControlService::new(&tx, &|| now.clone()).is_halted(owner)? {
            return Ok(ResumeRun::Halted);
        }
        let conflict = |message| Ok(ResumeRun::Conflict(message));
        if !matches!(status.as_str(), "running" | "interrupted") {
            return conflict(format!("run is {status}; there is nothing to resume"));
        }
        let definition: Value = serde_json::from_str(&definition)
            .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
        if definition["rustQueue"] != TEXT_QUEUE {
            return Ok(ResumeRun::Unsupported);
        }
        let task: TextTask = serde_json::from_value(definition["tasks"][0].clone())
            .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
        let (state, attempt_count): (String, u32) = tx.query_row(
            "SELECT state, attempt_count FROM orchestration_task_runs WHERE run_id = ?1 AND task_id = ?2",
            params![run, task.id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let mut inspection = None;
        for decision in decisions {
            if decision.task_id != task.id || state != "interrupted" {
                return conflict(format!(r#"task "{}" is not interrupted"#, decision.task_id));
            }
            if inspection.is_some() {
                return conflict(format!(r#"duplicate decision for task "{}""#, task.id));
            }
            let note = crate::text::js_trim(&decision.note);
            if !(1..=500).contains(&note.encode_utf16().count()) {
                return conflict(format!(
                    r#"inspection note for "{}" must be 1-500 characters"#,
                    task.id
                ));
            }
            let retry = decision.decision == InspectionAction::Retry;
            if retry && attempt_count >= task.max_attempts.saturating_add(MANUAL_RETRY_BUDGET) {
                return conflict(format!(
                    r#"task "{}" has no attempts left; decide fail instead"#,
                    task.id
                ));
            }
            inspection = Some((retry, note));
        }
        if state == "interrupted" && inspection.is_none() {
            return conflict(format!(
                r#"task "{}" was interrupted; inspect it and record a retry or fail decision"#,
                task.id
            ));
        }
        if state == "running" && paused {
            return conflict(format!(
                r#"task "{}" is still shutting down its previous attempt"#,
                task.id
            ));
        }
        let failed = inspection.is_some_and(|(retry, _)| !retry);
        if paused && !failed && text_queue_full(&tx, owner)? {
            return Ok(ResumeRun::Full);
        }
        let finished = failed.then_some(&now);
        if let Some((retry, note)) = inspection {
            let (next, action) = if retry {
                ("ready", "resumed")
            } else {
                ("failed", "failed")
            };
            tx.execute(
                "UPDATE orchestration_task_runs SET state = ?3, last_error = ?4, finished_at = ?5, updated_at = ?6
                 WHERE run_id = ?1 AND task_id = ?2 AND state = 'interrupted'",
                params![run, task.id, next, format!("{action} after inspection: {note}"), finished, now],
            )?;
        }
        if paused || inspection.is_some() {
            let next = if failed { "failed" } else { "running" };
            tx.execute(
                "UPDATE orchestration_runs SET status = ?3, paused = 0, error = NULL, finished_at = ?4, updated_at = ?5
                 WHERE id = ?1 AND user_id = ?2",
                params![run, owner, next, finished, now],
            )?;
        }
        let view = PlanRunStore(&tx)
            .get(owner, run)?
            .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        tx.commit()?;
        Ok(ResumeRun::Resumed(view))
    }

    pub(super) fn claim_text_attempt(&self) -> rusqlite::Result<Option<TextAttempt>> {
        let tx = Transaction::new_unchecked(self.0, TransactionBehavior::Immediate)?;
        let next = tx.query_row(
            "SELECT r.id, r.user_id, r.definition, t.attempt_count, t.task_id
             FROM orchestration_runs r JOIN orchestration_task_runs t ON t.run_id = r.id
             WHERE r.status = 'running' AND r.paused = 0 AND t.state = 'ready'
               AND json_valid(r.definition) AND json_extract(r.definition, '$.rustQueue') = ?1
               AND NOT EXISTS (SELECT 1 FROM agent_control a WHERE a.user_id = r.user_id AND a.halted = 1)
             ORDER BY t.updated_at, r.id LIMIT 1",
            [TEXT_QUEUE], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?,
                row.get::<_, String>(2)?, row.get::<_, u32>(3)?, row.get::<_, String>(4)?)),
        ).optional()?;
        let Some((run, owner, definition, previous, task_id)) = next else {
            return Ok(None);
        };
        let definition: Value = serde_json::from_str(&definition)
            .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
        let task: TextTask = serde_json::from_value(definition["tasks"][0].clone())
            .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
        if task.id != task_id || previous >= task.max_attempts.saturating_add(MANUAL_RETRY_BUDGET) {
            return Err(rusqlite::Error::InvalidQuery);
        }
        let id = crate::db::identifiers::uuidv7().to_string();
        let number = previous + 1;
        let now = now();
        tx.execute("INSERT INTO orchestration_attempts (id, run_id, task_id, attempt_no, state, started_at)
                    VALUES (?1, ?2, ?3, ?4, 'running', ?5)", params![id, run, task.id, number, now])?;
        tx.execute(
            "UPDATE orchestration_task_runs SET state = 'running', attempt_count = ?3,
                    current_attempt_id = ?4, started_at = coalesce(started_at, ?5), updated_at = ?5
                    WHERE run_id = ?1 AND task_id = ?2",
            params![run, task.id, number, id, now],
        )?;
        tx.execute(
            "UPDATE orchestration_runs SET updated_at = ?2 WHERE id = ?1",
            params![run, now],
        )?;
        tx.commit()?;
        Ok(Some(TextAttempt {
            run,
            owner,
            id,
            task,
            number,
        }))
    }

    pub(super) fn text_attempt_admitted(&self, attempt: &TextAttempt) -> rusqlite::Result<bool> {
        self.0.query_row(
            "SELECT EXISTS (SELECT 1 FROM orchestration_runs r JOIN orchestration_task_runs t ON t.run_id = r.id
             WHERE r.id = ?1 AND r.user_id = ?2 AND r.status = 'running' AND r.paused = 0
               AND t.task_id = ?3 AND t.current_attempt_id = ?4 AND t.state = 'running'
               AND NOT EXISTS (SELECT 1 FROM agent_control a WHERE a.user_id = r.user_id AND a.halted = 1))",
            params![attempt.run, attempt.owner, attempt.task.id, attempt.id], |row| row.get(0),
        )
    }

    pub(super) fn finish_text_attempt(
        &self,
        attempt: &TextAttempt,
        mut outcome: TextOutcome,
    ) -> rusqlite::Result<()> {
        let tx = Transaction::new_unchecked(self.0, TransactionBehavior::Immediate)?;
        if !PlanRunStore(&tx).text_attempt_admitted(attempt)? {
            outcome = TextOutcome::Interrupted(DEFAULT_HALTED_MESSAGE);
        }
        let (state, next, error, report, verification) = match outcome {
            TextOutcome::Passed(report) => {
                ("passed", "passed", None, Some(report), Some(json!([])))
            }
            TextOutcome::Failed {
                error,
                report,
                retryable,
            } => {
                let next = if retryable && attempt.number < attempt.task.max_attempts {
                    "ready"
                } else {
                    "failed"
                };
                ("failed", next, Some(error), report, None)
            }
            TextOutcome::Interrupted(reason) => (
                "interrupted",
                "interrupted",
                Some(reason.into()),
                None,
                None,
            ),
        };
        let now = now();
        let finished = (next != "ready").then_some(&now);
        if tx.execute(
            "UPDATE orchestration_task_runs SET state = ?4, current_attempt_id = NULL, last_error = ?5,
             result = ?6, verification = ?7, updated_at = ?8, finished_at = ?9
             WHERE run_id = ?1 AND task_id = ?2 AND current_attempt_id = ?3 AND state = 'running'",
            params![attempt.run, attempt.task.id, attempt.id, next, error,
                report.as_ref().map(ToString::to_string), verification.as_ref().map(ToString::to_string), now, finished],
        )? == 0 { return Ok(()) }
        let saved =
            report.map(|report| json!({"report":report,"verification":verification}).to_string());
        tx.execute("UPDATE orchestration_attempts SET state = ?2, outcome = ?3, error = ?4, finished_at = ?5
                    WHERE id = ?1 AND state = 'running'", params![attempt.id, state, saved, error, now])?;
        let run_state = if next == "ready" { "running" } else { next };
        let run_finished = (next == "passed" || next == "failed").then_some(&now);
        tx.execute("UPDATE orchestration_runs SET status = ?2, paused = ?3, updated_at = ?4, finished_at = ?5
                    WHERE id = ?1 AND status = 'running'",
            params![attempt.run, run_state, next == "interrupted", now, run_finished],
        )?;
        tx.commit()
    }

    /// Mirrors Node `OrchestrationStore.pauseRunsForUser`: a halt pauses every
    /// unfinished run so an operator can inspect and resume it; it never cancels.
    pub(crate) fn pause_owner_runs(&self, owner: &str) -> rusqlite::Result<usize> {
        self.0.execute(
            "UPDATE orchestration_runs SET paused = 1, updated_at = ?2
             WHERE user_id = ?1 AND status IN ('running', 'interrupted')",
            params![owner, now()],
        )
    }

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

    pub(crate) fn integration_repository(
        &self,
        owner: &str,
        run: &str,
    ) -> rusqlite::Result<Option<IntegrationRepository>> {
        let repo = self
            .0
            .query_row(
                "SELECT repo_id FROM orchestration_runs WHERE user_id = ?1 AND id = ?2",
                params![owner, run],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()?;
        let Some(repo) = repo else { return Ok(None) };
        let path = match repo {
            Some(id) => RepositoryService::new(self.0)
                .get(&id)?
                .filter(|repo| repo.user_id.as_deref() == Some(owner) && repo.device_id.is_none())
                .map(|repo| std::path::PathBuf::from(repo.local_path)),
            None => None,
        };
        Ok(Some(path.map_or(
            IntegrationRepository::Unavailable,
            IntegrationRepository::Local,
        )))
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
        let integration_branch = definition
            .tasks
            .iter()
            .any(|task| !task.claims.reads.is_empty() || !task.claims.writes.is_empty())
            .then(|| format!("jait/wf/{id}/integration"));
        let tasks = self.tasks(&id, &definition)?;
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
            "originSessionId": definition.origin_session_id,
            "integrationBranch": integration_branch,
            "tasks": tasks,
        }))
    }

    fn tasks(&self, run: &str, definition: &Definition) -> rusqlite::Result<Vec<Value>> {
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
                "workerLabel": task.worker.as_ref().map_or_else(|| "jait".into(), StoredWorker::label),
                "tools": task.projected_tools(),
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
