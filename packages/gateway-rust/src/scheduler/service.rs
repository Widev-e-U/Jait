//! Durable scheduler with explicit SQLite, execution and preflight boundaries.
//! Database work never spans an external tool await. Construction starts no jobs.
use super::cron::is_valid_cron_expression;
use crate::{
    db::worker::{DatabaseError, DatabaseWorker, OperationError},
    execution::process_runner::ProcessCancellation,
    services::{calendar::truthy, storage::json_text, subscription_usage_fetchers::js_date_parse},
    text::js_trim,
    time::{Clock, default_clock, iso},
};
use futures_util::future::{BoxFuture, join_all};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    sync::{
        Arc, Mutex,
        atomic::{AtomicI64, Ordering},
    },
    time::Duration,
};

pub(crate) const SKILL_REVIEW_TOOL: &str = "skills.review";
pub const MINUTE_MS: i64 = 60_000;
pub const ONE_SHOT_RETENTION_MS: i64 = 86_400_000;
pub const PURGE_INTERVAL_MS: i64 = 3_600_000;
const SHUTDOWN_DRAIN: Duration = Duration::from_secs(5);
const INTERRUPTED_RUN: &str =
    "Gateway stopped before the execution outcome was recorded; verify effects before retrying.";
type Result<T> = std::result::Result<T, OperationError>;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduledJobRecord {
    pub id: String,
    pub user_id: Option<String>,
    pub name: String,
    pub cron: String,
    pub tool_name: String,
    pub input: Value,
    pub session_id: String,
    pub project_root: String,
    pub enabled: bool,
    pub last_run_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateJob {
    pub user_id: Option<String>,
    pub name: String,
    pub cron: String,
    pub tool_name: String,
    pub input: Option<Value>,
    pub session_id: Option<String>,
    pub project_root: Option<String>,
    pub enabled: Option<bool>,
    /// Only an authenticated user route may approve this request's exact effects.
    /// Skipped by serde so model-provided job arguments can never set it.
    #[serde(skip)]
    pub approve_execution: bool,
}

/// Hash exact persisted input and scope, including recurrence, as the reference's
/// `JSON.stringify([id, userId, cron, toolName, input, sessionId, projectRoot])`.
pub fn job_approval_revision(job: &ScheduledJobRecord) -> String {
    use sha2::Digest;
    let scope = json!([
        job.id,
        job.user_id,
        job.cron,
        job.tool_name,
        job.input,
        job.session_id,
        job.project_root
    ]);
    hex::encode(sha2::Sha256::digest(json_text(&scope).as_bytes()))
}
const READ_ONLY_SCHEDULED_TOOLS: [&str; 2] = ["gateway.status", "cron.list"];
const BUILT_IN_SCHEDULES: [&str; 4] = [
    r#"["Network Scan","network.scan",{}]"#,
    r#"["Self-Test","maintenance.run",{}]"#,
    r#"["Memory Review","memory.review_chats",{"limit":300}]"#,
    r#"["Memory Hygiene","memory.hygiene",{}]"#,
];
fn without_job_meta(input: &Value) -> Value {
    let mut input = input.as_object().cloned().unwrap_or_default();
    input.remove("__jaitJobMeta");
    Value::Object(input)
}

pub fn normalize_tool_name(name: &str) -> String {
    let name = js_trim(name);
    if name.contains('.') {
        name.into()
    } else {
        name.replacen('_', ".", 1)
    }
}
pub fn is_one_shot_job(input: &Value) -> bool {
    input["__jaitJobMeta"]["once"] == Value::Bool(true)
}
pub fn scheduled_time_zone(input: &Value) -> Option<&str> {
    input["__jaitJobMeta"]["timeZone"].as_str()
}
/// Object rest/spread is only used on object-like inputs in the source.
pub fn normalize_scheduled_execution(job: &ScheduledJobRecord) -> Value {
    let tool = normalize_tool_name(&job.tool_name);
    let input = &job.input;
    let meta = &input["__jaitJobMeta"];
    let is_agent = matches!(
        meta["jobType"].as_str(),
        Some("agent_task" | "agent_thread_job")
    );
    let visible = if input.is_object() {
        without_job_meta(input)
    } else {
        input.clone()
    };
    let mut execution = json!({"toolName":tool,"input":visible,"sessionId":job.session_id,
        "projectRoot":job.project_root,"userId":job.user_id});
    if !is_agent {
        return execution;
    }
    let mut stripped = visible.as_object().cloned().unwrap_or_default();
    stripped.remove("title");
    if tool == "thread.control" {
        let root = stripped
            .get("workingDirectory")
            .and_then(Value::as_str)
            .unwrap_or(&job.project_root)
            .to_owned();
        for (key, value) in [
            ("action", json!("create")),
            ("kind", json!("delivery")),
            ("workingDirectory", json!(root)),
            ("start", json!(true)),
            ("detach", json!(true)),
        ] {
            stripped.insert(key.into(), value);
        }
        execution["input"] = Value::Object(stripped);
    } else if tool != "agent.spawn" {
        execution["input"] = Value::Object(stripped);
    } else {
        execution["toolName"] = json!("thread.control");
        let mut request = json!({"action":"create","kind":"delivery","workingDirectory":job.project_root,
            "start":true,"detach":true,"prompt":input["prompt"].as_str().unwrap_or("")});
        for (from, to) in [("model", "model"), ("provider", "providerId")] {
            if let Some(value) = meta[from].as_str() {
                request[to] = json!(value)
            }
        }
        execution["input"] = request;
    }
    execution
}

pub struct SchedulerRepository<'a> {
    pub db: &'a Connection,
    pub now_ms: i64,
    pub project_root: &'a str,
}
impl SchedulerRepository<'_> {
    fn now(&self) -> Result<String> {
        Ok(iso(self.now_ms)?)
    }
    fn map(&self, row: &rusqlite::Row<'_>) -> rusqlite::Result<ScheduledJobRecord> {
        let input: Option<String> = row.get("input")?;
        let parsed = input
            .and_then(|v| serde_json::from_str(&v).ok())
            .unwrap_or_else(|| json!({}));
        Ok(ScheduledJobRecord {
            id: row.get("id")?,
            user_id: row.get("user_id")?,
            name: row.get("name")?,
            cron: row.get("cron")?,
            tool_name: normalize_tool_name(&row.get::<_, String>("tool_name")?),
            input: parsed,
            session_id: row
                .get::<_, Option<String>>("session_id")?
                .unwrap_or("default".into()),
            project_root: row
                .get::<_, Option<String>>("project_root")?
                .unwrap_or_else(|| self.project_root.into()),
            enabled: row.get::<_, i64>("enabled")? == 1,
            last_run_at: row.get("last_run_at")?,
            created_at: row.get("created_at")?,
            updated_at: row.get("updated_at")?,
        })
    }
    pub fn list(&self, user: Option<&str>) -> Result<Vec<ScheduledJobRecord>> {
        let mut q = self
            .db
            .prepare("SELECT * FROM scheduled_jobs ORDER BY updated_at DESC")?;
        let rows = q
            .query_map([], |row| self.map(row))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows
            .into_iter()
            .filter(|job| {
                user.filter(|s| !s.is_empty())
                    .is_none_or(|u| job.user_id.as_deref().is_none_or(|owner| owner == u))
            })
            .collect())
    }
    pub fn get(&self, id: &str, user: Option<&str>) -> Result<Option<ScheduledJobRecord>> {
        let job = self
            .db
            .query_row("SELECT * FROM scheduled_jobs WHERE id=?", [id], |row| {
                self.map(row)
            })
            .optional()?;
        Ok(job.filter(|job| {
            user.filter(|s| !s.is_empty())
                .is_none_or(|u| job.user_id.as_deref().is_none_or(|owner| owner == u))
        }))
    }
    pub fn create(&self, request: CreateJob) -> Result<ScheduledJobRecord> {
        if !is_valid_cron_expression(&request.cron) {
            return Err("Invalid cron expression".into());
        }
        let now = self.now()?;
        let id = crate::db::identifiers::uuidv7().to_string();
        let input = request
            .input
            .filter(|v| !v.is_null())
            .unwrap_or_else(|| json!({}));
        let job = ScheduledJobRecord {
            id: id.clone(),
            user_id: request.user_id,
            name: request.name,
            cron: request.cron,
            tool_name: normalize_tool_name(&request.tool_name),
            input,
            session_id: request.session_id.unwrap_or("default".into()),
            project_root: request
                .project_root
                .unwrap_or_else(|| self.project_root.into()),
            enabled: request.enabled != Some(false),
            last_run_at: None,
            created_at: now.clone(),
            updated_at: now,
        };
        let digest = (request.approve_execution && job.user_id.is_some())
            .then(|| job_approval_revision(&job));
        self.db.execute("INSERT INTO scheduled_jobs(id,user_id,name,cron,tool_name,input,session_id,project_root,enabled,approval_digest,created_at,updated_at) VALUES(?,?,?,?,?,?,?,?,?,?,?,?)",
            params![job.id,job.user_id,job.name,job.cron,job.tool_name,json_text(&job.input),job.session_id,job.project_root,i64::from(job.enabled),digest,job.created_at,job.updated_at])?;
        self.get(&id, None)?
            .ok_or_else(|| "created job disappeared".into())
    }
    fn approval_digest(&self, id: &str) -> Result<Option<String>> {
        Ok(self
            .db
            .query_row(
                "SELECT approval_digest FROM scheduled_jobs WHERE id=?",
                [id],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()?
            .flatten())
    }
    fn is_built_in_schedule(&self, job: &ScheduledJobRecord) -> bool {
        if job.user_id.is_some()
            || job.project_root != self.project_root
            || job.session_id != "default"
        {
            return false;
        }
        let effect = json_text(&json!([
            job.name,
            job.tool_name,
            without_job_meta(&job.input)
        ]));
        BUILT_IN_SCHEDULES.contains(&effect.as_str())
    }
    /// Read-only tools, built-in schedules and owner-approved revisions run unattended.
    pub fn can_run_unattended(&self, job: &ScheduledJobRecord) -> Result<bool> {
        Ok(READ_ONLY_SCHEDULED_TOOLS.contains(&job.tool_name.as_str())
            || self.is_built_in_schedule(job)
            || (job.user_id.is_some()
                && self.approval_digest(&job.id)?.as_deref()
                    == Some(job_approval_revision(job).as_str())))
    }
    /// The exact effect an owner must review before the job may run unattended.
    pub fn review(&self, job: &ScheduledJobRecord) -> Result<Option<Value>> {
        if job.user_id.is_none() || self.can_run_unattended(job)? {
            return Ok(None);
        }
        let execution = normalize_scheduled_execution(job);
        Ok(Some(json!({
            "revision": job_approval_revision(job),
            "tool": execution["toolName"],
            "project": execution["projectRoot"],
            "input": execution["input"],
        })))
    }
    pub fn approve(
        &self,
        id: &str,
        user: &str,
        revision: &str,
    ) -> Result<Option<ScheduledJobRecord>> {
        let Some(job) = self.get(id, Some(user))? else {
            return Ok(None);
        };
        if job.user_id.as_deref() != Some(user) || revision != job_approval_revision(&job) {
            return Ok(None);
        }
        self.db.execute(
            "UPDATE scheduled_jobs SET approval_digest=? WHERE id=? AND user_id=?",
            params![revision, id, user],
        )?;
        self.get(id, Some(user))
    }
    pub fn remove(&self, id: &str, user: Option<&str>) -> Result<bool> {
        if self.get(id, user)?.is_none() {
            return Ok(false);
        }
        let tx = self.db.unchecked_transaction()?;
        tx.execute("DELETE FROM scheduled_jobs WHERE id=?", [id])?;
        if let Some(user_id) = user {
            let removed: std::collections::HashSet<String> =
                std::iter::once(id.to_owned()).collect();
            let now = self.now()?;
            let rows = {
                let mut statement =
                    tx.prepare("SELECT id, data FROM persona_agents WHERE user_id = ?1")?;
                let mapped = statement.query_map([user_id], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?;
                mapped.collect::<rusqlite::Result<Vec<_>>>()?
            };
            for (profile_id, data) in rows {
                let Ok(profile) = serde_json::from_str::<Value>(&data) else {
                    continue;
                };
                let Some(next) = crate::services::persona_task_schedules::detach_task_schedules(
                    &profile, &removed,
                ) else {
                    continue;
                };
                let mut next = next;
                if let Some(fields) = next.as_object_mut() {
                    fields.insert("updatedAt".into(), json!(now));
                }
                tx.execute(
                    "UPDATE persona_agents SET data = ?1, updated_at = ?2 \
                     WHERE id = ?3 AND user_id = ?4",
                    params![next.to_string(), now, profile_id, user_id],
                )?;
            }
        }
        tx.commit()?;
        Ok(true)
    }
    pub fn update(
        &self,
        id: &str,
        patch: &Value,
        user: Option<&str>,
    ) -> Result<Option<ScheduledJobRecord>> {
        let Some(existing) = self.get(id, user)? else {
            return Ok(None);
        };
        if let Some(cron) = patch.get("cron") {
            let Some(cron) = cron.as_str() else {
                return Err("Invalid cron expression".into());
            };
            if !is_valid_cron_expression(cron) {
                return Err("Invalid cron expression".into());
            }
        }
        let existing_revision = job_approval_revision(&existing);
        let updated = ScheduledJobRecord {
            name: patch["name"].as_str().unwrap_or(&existing.name).to_owned(),
            cron: patch["cron"].as_str().unwrap_or(&existing.cron).to_owned(),
            tool_name: patch["toolName"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(normalize_tool_name)
                .unwrap_or_else(|| existing.tool_name.clone()),
            enabled: patch.get("enabled").map(truthy).unwrap_or(existing.enabled),
            input: patch.get("input").unwrap_or(&existing.input).clone(),
            ..existing
        };
        // Any change to the reviewed effect or recurrence revokes the owner's approval.
        let revoke = job_approval_revision(&updated) != existing_revision;
        self.db.execute("UPDATE scheduled_jobs SET name=?,cron=?,tool_name=?,enabled=?,input=?,approval_digest=CASE WHEN ? THEN NULL ELSE approval_digest END,updated_at=? WHERE id=?",
            params![updated.name,updated.cron,updated.tool_name,i64::from(updated.enabled),json_text(&updated.input),revoke,self.now()?,id])?;
        self.get(id, user)
    }
    fn map_run(row: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
        Ok(json!({
            "id": row.get::<_, String>("id")?,
            "jobId": row.get::<_, String>("job_id")?,
            "status": row.get::<_, String>("status")?,
            "triggeredBy": row.get::<_, String>("triggered_by")?,
            "output": row.get::<_, Option<String>>("output")?,
            "error": row.get::<_, Option<String>>("error")?,
            "planId": row.get::<_, Option<String>>("plan_id")?,
            "startedAt": row.get::<_, String>("started_at")?,
            "completedAt": row.get::<_, Option<String>>("completed_at")?
        }))
    }
    pub fn get_run(&self, job_id: &str, run_id: &str, user: &str) -> Result<Option<Value>> {
        Ok(self.db.query_row(
            "SELECT run.* FROM scheduled_job_runs AS run JOIN scheduled_jobs AS job ON job.id = run.job_id
             WHERE run.job_id = ?1 AND run.id = ?2 AND (job.user_id IS NULL OR job.user_id = ?3)",
            params![job_id, run_id, user],
            Self::map_run,
        ).optional()?)
    }
    pub fn list_runs(&self, job_id: &str) -> Result<Vec<Value>> {
        let mut q = self
            .db
            .prepare("SELECT * FROM scheduled_job_runs WHERE job_id=? ORDER BY started_at DESC")?;
        Ok(q.query_map([job_id], Self::map_run)?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    }
    fn forget(&self, id: &str) -> Result<()> {
        self.db
            .execute("DELETE FROM scheduled_job_runs WHERE job_id=?", [id])?;
        self.db
            .execute("DELETE FROM scheduled_jobs WHERE id=?", [id])?;
        Ok(())
    }
    pub fn purge_spent_one_shots(&self, now_ms: i64, retention_ms: f64) -> Result<usize> {
        let cutoff = now_ms as f64 - retention_ms;
        let spent = self
            .list(None)?
            .into_iter()
            .filter(|job| {
                !job.enabled
                    && is_one_shot_job(&job.input)
                    && job
                        .last_run_at
                        .as_deref()
                        .and_then(js_date_parse)
                        .is_some_and(|ms| (ms as f64) <= cutoff)
            })
            .collect::<Vec<_>>();
        for job in &spent {
            self.forget(&job.id)?
        }
        Ok(spent.len())
    }
    /// Call only before admitting jobs or after all execution futures have stopped.
    pub fn reconcile_interrupted_runs(&self) -> Result<usize> {
        let now = self.now()?;
        let tx = self.db.unchecked_transaction()?;
        let pending = {
            let mut query = tx.prepare(
                "SELECT job_id,max(started_at) FROM scheduled_job_runs WHERE status='running' GROUP BY job_id",
            )?;
            query
                .query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        for (id, started) in pending {
            let Some(job) = self.get(&id, None)? else {
                continue;
            };
            tx.execute(
                "UPDATE scheduled_jobs SET enabled=CASE WHEN ?1 THEN 0 ELSE enabled END,last_run_at=CASE WHEN last_run_at IS NULL OR last_run_at<?2 THEN ?2 ELSE last_run_at END,updated_at=?3 WHERE id=?4",
                params![is_one_shot_job(&job.input), started, now, id],
            )?;
        }
        let recovered = tx.execute(
            "UPDATE scheduled_job_runs SET status='failed',error=?1,completed_at=?2 WHERE status='running'",
            params![INTERRUPTED_RUN, now],
        )?;
        tx.commit()?;
        Ok(recovered)
    }
    fn begin(&self, id: &str, user: Option<&str>, run_ms: i64, trigger: &str) -> Result<Run> {
        let job = self
            .get(id, user)?
            .ok_or_else(|| format!("Job not found: {id}"))?;
        if trigger == "schedule"
            && self.db.query_row(
                "SELECT EXISTS(SELECT 1 FROM scheduled_job_runs WHERE job_id=?1 AND status='running')",
                [id],
                |row| row.get::<_, bool>(0),
            )?
        {
            return Err("Scheduled job has an unfinished run; verify its outcome before retrying".into());
        }
        let action_id = crate::db::identifiers::uuidv7().to_string();
        let started = iso(run_ms)?;
        self.db.execute("INSERT INTO scheduled_job_runs(id,job_id,status,triggered_by,started_at) VALUES(?,?,'running',?,?)",
            params![action_id,id,trigger,started])?;
        let owner_approved = self.can_run_unattended(&job)?;
        Ok(Run {
            job,
            action_id,
            started,
            scheduled: trigger == "schedule",
            owner_approved,
        })
    }
    /// A schedule-triggered run that the executor refused for missing review pauses the
    /// job, unless it was edited or approved while the run was in flight.
    fn pause_for_review(
        &self,
        run: &Run,
        result: &std::result::Result<Value, String>,
    ) -> Result<bool> {
        let required = result
            .as_ref()
            .is_ok_and(|r| r["data"]["scheduleReviewRequired"] == Value::Bool(true));
        if !required || !run.scheduled {
            return Ok(false);
        }
        let Some(current) = self.get(&run.job.id, None)? else {
            return Ok(false);
        };
        Ok(
            job_approval_revision(&current) == job_approval_revision(&run.job)
                && !self.can_run_unattended(&current)?,
        )
    }
    fn finish(&self, run: &Run, result: &std::result::Result<Value, String>) -> Result<()> {
        let now = self.now()?;
        let succeeded = result.as_ref().is_ok_and(|r| truthy(&r["ok"]));
        let (output, error) = match result {
            Ok(result) if succeeded => {
                let data = result
                    .get("data")
                    .filter(|v| !v.is_null())
                    .or_else(|| result.get("message"));
                (
                    data.map(|v| {
                        v.as_str()
                            .map(str::to_owned)
                            .unwrap_or_else(|| json_text(v))
                    }),
                    None,
                )
            }
            Ok(result) => (None, result["message"].as_str().map(str::to_owned)),
            Err(error) => (None, Some(error.clone())),
        };
        self.db.execute(
            "UPDATE scheduled_job_runs SET status=?,output=?,error=?,completed_at=? WHERE id=?",
            params![
                if succeeded { "completed" } else { "failed" },
                output,
                error,
                now,
                run.action_id
            ],
        )?;
        let one_shot = run.scheduled && is_one_shot_job(&run.job.input);
        if one_shot && succeeded {
            self.forget(&run.job.id)?
        } else {
            if one_shot || self.pause_for_review(run, result)? {
                self.db.execute(
                    "UPDATE scheduled_jobs SET last_run_at=?,updated_at=?,enabled=0 WHERE id=?",
                    params![run.started, now, run.job.id],
                )?;
            } else {
                self.db.execute(
                    "UPDATE scheduled_jobs SET last_run_at=?,updated_at=? WHERE id=?",
                    params![run.started, now, run.job.id],
                )?;
            }
        }
        Ok(())
    }
}
struct Run {
    job: ScheduledJobRecord,
    action_id: String,
    started: String,
    scheduled: bool,
    owner_approved: bool,
}
pub type ExecuteTool =
    Arc<dyn Fn(Value) -> BoxFuture<'static, std::result::Result<Value, String>> + Send + Sync>;
pub type BeforeTick =
    Arc<dyn Fn() -> BoxFuture<'static, std::result::Result<(), String>> + Send + Sync>;
pub type OnExecuted =
    Arc<dyn Fn(Option<&str>, &Value) -> std::result::Result<(), String> + Send + Sync>;
pub type Log = Arc<dyn Fn(&str) + Send + Sync>;
pub struct SchedulerOptions {
    pub db: DatabaseWorker,
    pub project_root: String,
    pub execute_tool: ExecuteTool,
    pub clock: Clock,
    pub before_tick: Option<BeforeTick>,
    pub on_executed: Option<OnExecuted>,
    pub log: Log,
}
impl SchedulerOptions {
    pub fn new(db: DatabaseWorker, project_root: String, execute_tool: ExecuteTool) -> Self {
        Self {
            db,
            project_root,
            execute_tool,
            clock: default_clock(),
            before_tick: None,
            on_executed: None,
            log: Arc::new(|message| eprintln!("{message}")),
        }
    }
}
struct Inner {
    options: SchedulerOptions,
    running: Mutex<HashSet<String>>,
    last_purge: AtomicI64,
    timer: Mutex<Option<tokio::task::AbortHandle>>,
}
#[derive(Clone)]
pub struct SchedulerService {
    inner: Arc<Inner>,
}
struct RunningGuard {
    inner: Arc<Inner>,
    id: String,
}
impl Drop for RunningGuard {
    fn drop(&mut self) {
        if let Ok(mut running) = self.inner.running.lock() {
            running.remove(&self.id);
        }
    }
}
fn database_message(error: DatabaseError) -> String {
    match error {
        DatabaseError::Operation(cause) => cause.to_string(),
        other => other.to_string(),
    }
}
impl SchedulerService {
    pub fn new(options: SchedulerOptions) -> Self {
        Self {
            inner: Arc::new(Inner {
                options,
                running: Mutex::new(HashSet::new()),
                last_purge: AtomicI64::new(0),
                timer: Mutex::new(None),
            }),
        }
    }
    pub async fn with_repository<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&SchedulerRepository<'_>) -> Result<T> + Send + 'static,
    ) -> std::result::Result<T, String> {
        let now_ms = (self.inner.options.clock)();
        let root = self.inner.options.project_root.clone();
        self.inner
            .options
            .db
            .run(move |db| {
                operation(&SchedulerRepository {
                    db,
                    now_ms,
                    project_root: &root,
                })
            })
            .await
            .map_err(database_message)
    }
    pub async fn create(
        &self,
        request: CreateJob,
    ) -> std::result::Result<ScheduledJobRecord, String> {
        self.with_repository(move |r| r.create(request)).await
    }
    pub async fn list(
        &self,
        user: Option<String>,
    ) -> std::result::Result<Vec<ScheduledJobRecord>, String> {
        self.with_repository(move |r| r.list(user.as_deref())).await
    }
    pub async fn get(
        &self,
        id: String,
        user: Option<String>,
    ) -> std::result::Result<Option<ScheduledJobRecord>, String> {
        self.with_repository(move |r| r.get(&id, user.as_deref()))
            .await
    }
    pub async fn update(
        &self,
        id: String,
        patch: Value,
        user: Option<String>,
    ) -> std::result::Result<Option<ScheduledJobRecord>, String> {
        self.with_repository(move |r| r.update(&id, &patch, user.as_deref()))
            .await
    }
    pub async fn remove(
        &self,
        id: String,
        user: Option<String>,
    ) -> std::result::Result<bool, String> {
        self.with_repository(move |r| r.remove(&id, user.as_deref()))
            .await
    }
    pub async fn list_runs(&self, id: String) -> std::result::Result<Vec<Value>, String> {
        self.with_repository(move |r| r.list_runs(&id)).await
    }
    pub async fn purge_spent_one_shots(
        &self,
        now_ms: i64,
        retention_ms: f64,
    ) -> std::result::Result<usize, String> {
        self.with_repository(move |r| r.purge_spent_one_shots(now_ms, retention_ms))
            .await
    }
    pub async fn reconcile_interrupted_runs(&self) -> std::result::Result<usize, String> {
        let recovered = self
            .with_repository(|r| r.reconcile_interrupted_runs())
            .await?;
        if recovered > 0 {
            (self.inner.options.log)(&format!(
                "Scheduler: recorded {recovered} interrupted run(s) with unknown execution outcomes"
            ));
        }
        Ok(recovered)
    }
    pub async fn trigger(
        &self,
        id: String,
        user: Option<String>,
        run_ms: i64,
        trigger: String,
    ) -> std::result::Result<Value, String> {
        let run = self
            .with_repository(move |r| r.begin(&id, user.as_deref(), run_ms, &trigger))
            .await?;
        let mut execution = normalize_scheduled_execution(&run.job);
        // Only the native skills reviewer needs the trusted job identity to
        // deduplicate proposals. Ordinary tool payloads follow the Node contract.
        if execution["toolName"] == SKILL_REVIEW_TOOL {
            execution["jobId"] = json!(run.job.id);
        }
        if run.owner_approved {
            execution["ownerApproved"] = json!(true);
        }
        let result = (self.inner.options.execute_tool)(execution).await;
        let payload =
            json!({"jobId":run.job.id,"actionId":run.action_id,"result":result.as_ref().ok()});
        let owner = run.job.user_id.clone();
        self.with_repository(move |r| {
            r.finish(&run, &result)?;
            Ok(result)
        })
        .await??;
        if let Some(on_executed) = &self.inner.options.on_executed {
            on_executed(owner.as_deref(), &payload)?;
        }
        Ok(payload)
    }
    /// Idempotent interval startup. Like setInterval, a slow tick does not block a later tick.
    pub fn start(&self, poll_ms: Option<u64>) {
        let mut timer = self.inner.timer.lock().expect("scheduler timer");
        if timer.is_some() {
            return;
        }
        let period = Duration::from_millis(poll_ms.unwrap_or(MINUTE_MS as u64).max(1));
        let service = self.clone();
        let deadline = tokio::time::Instant::now() + period;
        let task = tokio::spawn(async move {
            let mut interval = tokio::time::interval_at(deadline, period);
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                interval.tick().await;
                let service = service.clone();
                let now_ms = (service.inner.options.clock)();
                tokio::spawn(async move {
                    if let Err(error) = service.tick(now_ms).await {
                        (service.inner.options.log)(&format!(
                            "Scheduler preflight failed: {error}"
                        ));
                    }
                });
            }
        });
        *timer = Some(task.abort_handle());
    }
    /// Stops future polls; already-started executions finish and persist their result.
    pub fn stop(&self) {
        if let Some(timer) = self.inner.timer.lock().expect("scheduler timer").take() {
            timer.abort();
        }
    }
    /// Owned application poller. Preserve overlapping ticks, but retain every task and drain
    /// after stopping admission. Dropping this future aborts its owned ticks.
    pub async fn run_until_stopped(
        &self,
        stopped: ProcessCancellation,
        poll_ms: u64,
    ) -> std::result::Result<(), String> {
        let period = Duration::from_millis(poll_ms.max(1));
        let mut interval = tokio::time::interval_at(tokio::time::Instant::now() + period, period);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut ticks = tokio::task::JoinSet::new();
        let mut failure = None;
        loop {
            tokio::select! {
                biased;
                _ = stopped.wait_cancelled() => break,
                result = ticks.join_next(), if !ticks.is_empty() => {
                    if result.is_some_and(|result| result.is_err()) {
                        failure = Some("Scheduler poll task failed".to_owned());
                        break;
                    }
                }
                _ = interval.tick() => {
                    let service = self.clone();
                    let now_ms = (service.inner.options.clock)();
                    ticks.spawn(async move {
                        if let Err(error) = service.tick(now_ms).await {
                            (service.inner.options.log)(&format!("Scheduler preflight failed: {error}"));
                        }
                    });
                }
            }
        }
        stopped.cancel();
        let drained = tokio::time::timeout(SHUTDOWN_DRAIN, async {
            while let Some(result) = ticks.join_next().await {
                if result.is_err() {
                    failure.get_or_insert_with(|| "Scheduler poll task failed".to_owned());
                }
            }
        })
        .await;
        if drained.is_err() {
            ticks.abort_all();
            while let Some(result) = ticks.join_next().await {
                if result.is_err_and(|error| error.is_panic()) {
                    (self.inner.options.log)("Scheduler poll task failed during shutdown");
                }
            }
            failure = Some(
                "Scheduler drain exceeded five seconds; execution outcomes may be unknown".into(),
            );
        }
        if let Some(error) = failure {
            (self.inner.options.log)(&error);
            Err(error)
        } else {
            Ok(())
        }
    }
    pub async fn tick(&self, now_ms: i64) -> std::result::Result<(), String> {
        if let Some(before) = &self.inner.options.before_tick {
            before().await?;
        }
        let jobs = self.list(None).await?;
        let mut selected = vec![];
        {
            let mut running = self
                .inner
                .running
                .lock()
                .map_err(|_| "scheduler state unavailable")?;
            for job in jobs {
                if job.enabled
                    && !running.contains(&job.id)
                    && super::minute::matches_cron_minute(
                        &job.cron,
                        Some(now_ms),
                        scheduled_time_zone(&job.input),
                    )
                    && !job
                        .last_run_at
                        .as_deref()
                        .and_then(js_date_parse)
                        .is_some_and(|v| v.div_euclid(MINUTE_MS) == now_ms.div_euclid(MINUTE_MS))
                {
                    running.insert(job.id.clone());
                    selected.push(job.id);
                }
            }
        }
        let executions = selected
            .into_iter()
            .map(|id| {
                let service = self.clone();
                let guard = RunningGuard {
                    inner: self.inner.clone(),
                    id: id.clone(),
                };
                async move {
                    let _guard = guard;
                    if let Err(error) = service
                        .trigger(id.clone(), None, now_ms, "schedule".into())
                        .await
                    {
                        (service.inner.options.log)(&format!("Scheduled job failed: {id} {error}"));
                    }
                }
            })
            .collect::<Vec<_>>();
        let housekeeping = async {
            let previous = self.inner.last_purge.load(Ordering::SeqCst);
            if now_ms.saturating_sub(previous) < PURGE_INTERVAL_MS {
                return;
            }
            if self
                .inner
                .last_purge
                .compare_exchange(previous, now_ms, Ordering::SeqCst, Ordering::SeqCst)
                .is_err()
            {
                return;
            }
            match self
                .purge_spent_one_shots(now_ms, ONE_SHOT_RETENTION_MS as f64)
                .await
            {
                Ok(removed) if removed > 0 => (self.inner.options.log)(&format!(
                    "Scheduler: cleaned up {removed} spent one-off job(s)"
                )),
                Err(error) => {
                    (self.inner.options.log)(&format!("Scheduler cleanup failed: {error}"))
                }
                _ => {}
            }
        };
        tokio::join!(join_all(executions), housekeeping);
        Ok(())
    }
}
impl crate::tools::cron::CronScheduler for SchedulerRepository<'_> {
    fn call(&self, operation: &str, args: Vec<Value>) -> std::result::Result<Value, String> {
        let user = |i: usize| args.get(i).and_then(Value::as_str);
        let id = || args.first().and_then(Value::as_str).unwrap_or("");
        let result: Result<Value> = (|| {
            Ok(match operation {
                "create" => json!(self.create(serde_json::from_value(args[0].clone())?)?),
                "list" => json!(self.list(user(0))?),
                "remove" => json!(self.remove(id(), user(1))?),
                "update" => json!(self.update(id(), &args[1], user(2))?),
                _ => return Err("unknown scheduler operation".into()),
            })
        })();
        result.map_err(|error| error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{num::NonZeroU16, path::Path, sync::atomic::AtomicUsize};

    fn owned_service(execute: ExecuteTool) -> (SchedulerService, DatabaseWorker) {
        let connection = crate::db::open_database(Path::new(":memory:")).unwrap();
        crate::db::migrate_database(&connection).unwrap();
        let worker = DatabaseWorker::new(connection, NonZeroU16::new(32).unwrap()).unwrap();
        let mut options = SchedulerOptions::new(worker.clone(), "/fixture".into(), execute);
        options.clock = Arc::new(|| 60_000);
        options.log = Arc::new(|_| {});
        (SchedulerService::new(options), worker)
    }

    fn job(name: &str, once: bool) -> CreateJob {
        CreateJob {
            user_id: Some("alice".into()),
            name: name.into(),
            cron: "* * * * *".into(),
            tool_name: "fixture.execute".into(),
            input: Some(json!({"__jaitJobMeta":{"once":once}})),
            session_id: None,
            project_root: None,
            enabled: None,
            approve_execution: true,
        }
    }

    #[test]
    fn approval_revision_hashes_the_reference_json_scope() {
        // Digest from the reference: sha256(JSON.stringify([id, userId, cron, toolName,
        // input, sessionId, projectRoot])) for this exact record, computed with Node.
        let input = serde_json::from_str(
            r#"{"path":"approved.txt","content":"reviewed ü  ","n":1.5,"big":1e21,"__jaitJobMeta":{"jobType":"system_job"}}"#,
        )
        .unwrap();
        let job = ScheduledJobRecord {
            id: "job-1".into(),
            user_id: Some("owner".into()),
            name: "not part of the revision".into(),
            cron: "0 6 * * *".into(),
            tool_name: "file.write".into(),
            input,
            session_id: "default".into(),
            project_root: "/fixture".into(),
            enabled: false,
            last_run_at: None,
            created_at: String::new(),
            updated_at: String::new(),
        };
        assert_eq!(
            job_approval_revision(&job),
            "0c05ea62cf50623dd79fa8d66d39ce493bc155ac5e5d4bac897dcd552942bdcb"
        );
    }

    #[test]
    fn model_supplied_job_arguments_cannot_preapprove_execution() {
        let request: CreateJob = serde_json::from_value(json!({
            "userId":"owner","name":"x","cron":"* * * * *","toolName":"file.write",
            "approveExecution":true,"approve_execution":true,
        }))
        .unwrap();
        assert!(!request.approve_execution);
    }

    #[tokio::test]
    async fn only_scheduled_skill_reviews_receive_the_server_job_identity() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let captured = seen.clone();
        let (service, worker) = owned_service(Arc::new(move |execution| {
            captured.lock().unwrap().push(execution);
            Box::pin(async { Ok(json!({"ok":true,"message":"review"})) })
        }));
        for tool in ["file.read", SKILL_REVIEW_TOOL] {
            let mut request = job("test", false);
            request.tool_name = tool.into();
            request.input = Some(json!({"jobId":"untrusted"}));
            let stored = service.create(request).await.unwrap();
            service
                .trigger(
                    stored.id.clone(),
                    stored.user_id,
                    1_777_000_000_000,
                    "manual".into(),
                )
                .await
                .unwrap();
            let execution = seen.lock().unwrap().pop().unwrap();
            assert_eq!(execution["input"]["jobId"], "untrusted");
            if tool == SKILL_REVIEW_TOOL {
                assert_eq!(execution["jobId"], stored.id)
            } else {
                assert!(execution.get("jobId").is_none())
            }
        }
        worker.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn unreviewed_effects_pause_until_the_owner_approves_the_exact_revision() {
        let seen = Arc::new(Mutex::new(Vec::<Value>::new()));
        let captured = seen.clone();
        // Stands in for the consent executor: effects need the scheduler's owner approval.
        let (service, worker) = owned_service(Arc::new(move |execution: Value| {
            captured.lock().unwrap().push(execution.clone());
            Box::pin(async move {
                Ok(if execution["ownerApproved"] == true {
                    json!({"ok":true,"message":"written"})
                } else {
                    json!({"ok":false,"message":"Review this job's action in Jobs before it can run.",
                        "data":{"scheduleReviewRequired":true}})
                })
            })
        }));
        let input = json!({"path":"approved.txt","content":"reviewed","__jaitJobMeta":{"jobType":"system_job"}});
        let mut request = job("write", false);
        request.tool_name = "file.write".into();
        request.input = Some(input.clone());
        request.approve_execution = false;
        let job = service.create(request).await.unwrap();
        let review = service
            .with_repository({
                let job = job.clone();
                move |r| r.review(&job)
            })
            .await
            .unwrap()
            .expect("an unapproved owner job needs review");
        let revision = review["revision"].as_str().unwrap().to_owned();
        assert_eq!(revision, job_approval_revision(&job));
        assert_eq!(review["tool"], "file.write");
        assert_eq!(review["project"], "/fixture");
        assert_eq!(
            review["input"],
            json!({"path":"approved.txt","content":"reviewed"})
        );

        // A schedule-triggered refusal pauses the job; a manual one would not.
        let blocked = service
            .trigger(
                job.id.clone(),
                Some("alice".into()),
                60_000,
                "schedule".into(),
            )
            .await
            .unwrap();
        assert_eq!(blocked["result"]["data"]["scheduleReviewRequired"], true);
        assert!(seen.lock().unwrap()[0].get("ownerApproved").is_none());
        assert!(
            !service
                .get(job.id.clone(), None)
                .await
                .unwrap()
                .unwrap()
                .enabled
        );

        let approve = |user: &'static str, revision: String| {
            let (service, id) = (service.clone(), job.id.clone());
            async move {
                service
                    .with_repository(move |r| r.approve(&id, user, &revision))
                    .await
                    .unwrap()
            }
        };
        assert!(approve("mallory", revision.clone()).await.is_none());
        assert!(approve("alice", "stale".into()).await.is_none());
        assert!(approve("alice", revision.clone()).await.is_some());
        let ran = service
            .trigger(
                job.id.clone(),
                Some("alice".into()),
                120_000,
                "manual".into(),
            )
            .await
            .unwrap();
        assert_eq!(ran["result"]["ok"], true);
        assert_eq!(seen.lock().unwrap()[1]["ownerApproved"], true);

        // Renaming or re-enabling keeps the approval; an input change revokes it for good.
        service
            .update(
                job.id.clone(),
                json!({"name":"renamed","enabled":true}),
                Some("alice".into()),
            )
            .await
            .unwrap();
        let current = service.get(job.id.clone(), None).await.unwrap().unwrap();
        assert!(
            service
                .with_repository(move |r| r.review(&current))
                .await
                .unwrap()
                .is_none()
        );
        let mut changed = input.clone();
        changed["path"] = json!("different.txt");
        service
            .update(
                job.id.clone(),
                json!({"input":changed}),
                Some("alice".into()),
            )
            .await
            .unwrap();
        assert!(approve("alice", revision.clone()).await.is_none());
        let refused = service
            .trigger(
                job.id.clone(),
                Some("alice".into()),
                180_000,
                "manual".into(),
            )
            .await
            .unwrap();
        assert_eq!(refused["result"]["ok"], false);
        assert!(
            service
                .get(job.id.clone(), None)
                .await
                .unwrap()
                .unwrap()
                .enabled,
            "manual runs never pause"
        );
        service
            .update(job.id.clone(), json!({"input":input}), Some("alice".into()))
            .await
            .unwrap();
        let restored = service
            .trigger(
                job.id.clone(),
                Some("alice".into()),
                240_000,
                "manual".into(),
            )
            .await
            .unwrap();
        assert_eq!(
            restored["result"]["ok"], false,
            "restoring the input does not restore approval"
        );
        assert_eq!(seen.lock().unwrap().len(), 4);
        worker.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn read_only_tools_run_unattended_without_review() {
        let (service, worker) = owned_service(Arc::new(|execution: Value| {
            Box::pin(async move {
                Ok(json!({"ok":execution["ownerApproved"] == true,"message":"status"}))
            })
        }));
        let mut request = job("status", false);
        request.tool_name = "gateway_status".into();
        request.approve_execution = false;
        let job = service.create(request).await.unwrap();
        let reviewed = job.clone();
        assert!(
            service
                .with_repository(move |r| r.review(&reviewed))
                .await
                .unwrap()
                .is_none()
        );
        let ran = service
            .trigger(job.id, Some("alice".into()), 60_000, "schedule".into())
            .await
            .unwrap();
        assert_eq!(ran["result"]["ok"], true);
        worker.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn unfinished_run_blocks_automatic_retry_but_not_an_explicit_manual_trigger() {
        let executions = Arc::new(AtomicUsize::new(0));
        let count = executions.clone();
        let (service, worker) = owned_service(Arc::new(move |_| {
            count.fetch_add(1, Ordering::SeqCst);
            Box::pin(async { Ok(json!({"ok":true,"message":"explicitly retried"})) })
        }));
        let job = service.create(job("unfinished", false)).await.unwrap();
        let id = job.id.clone();
        service.with_repository(move |r| {
            r.db.execute(
                "INSERT INTO scheduled_job_runs(id,job_id,status,triggered_by,started_at) VALUES('unfinished-run',?1,'running','schedule','1970-01-01T00:00:00.000Z')",
                [id],
            )?;
            Ok(())
        }).await.unwrap();
        service.tick(60_000).await.unwrap();
        assert_eq!(executions.load(Ordering::SeqCst), 0);
        service
            .trigger(
                job.id.clone(),
                Some("alice".into()),
                60_000,
                "manual".into(),
            )
            .await
            .unwrap();
        assert_eq!(executions.load(Ordering::SeqCst), 1);
        assert_eq!(service.list_runs(job.id).await.unwrap().len(), 2);
        assert_eq!(service.reconcile_interrupted_runs().await.unwrap(), 1);
        worker.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn owned_poller_stops_admission_and_drains_the_started_execution() {
        let entered = Arc::new(tokio::sync::Semaphore::new(0));
        let release = Arc::new(tokio::sync::Semaphore::new(0));
        let captured_entered = entered.clone();
        let captured_release = release.clone();
        let (service, worker) = owned_service(Arc::new(move |_| {
            captured_entered.add_permits(1);
            let release = captured_release.clone();
            Box::pin(async move {
                release.acquire().await.unwrap().forget();
                Ok(json!({"ok":true,"message":"delivered"}))
            })
        }));
        let job = service.create(job("drain", false)).await.unwrap();
        let stop = ProcessCancellation::default();
        let runner = {
            let (service, stop) = (service.clone(), stop.clone());
            tokio::spawn(async move { service.run_until_stopped(stop, 1).await })
        };
        tokio::time::timeout(Duration::from_secs(2), entered.acquire())
            .await
            .unwrap()
            .unwrap()
            .forget();
        stop.cancel();
        assert!(!runner.is_finished());
        assert_eq!(
            service.list_runs(job.id.clone()).await.unwrap()[0]["status"],
            "running"
        );
        release.add_permits(1);
        tokio::time::timeout(Duration::from_secs(2), runner)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let runs = service.list_runs(job.id).await.unwrap();
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0]["status"], "completed");
        assert_eq!(runs[0]["output"], "delivered");
        assert_eq!(entered.available_permits(), 0);
        worker.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn owned_poller_deadline_and_recovery_do_not_retry_interrupted_one_offs() {
        let entered = Arc::new(tokio::sync::Semaphore::new(0));
        let executions = Arc::new(AtomicUsize::new(0));
        let count = executions.clone();
        let captured_entered = entered.clone();
        let (service, worker) = owned_service(Arc::new(move |_| {
            let pending = count.fetch_add(1, Ordering::SeqCst) < 2;
            captured_entered.add_permits(1);
            Box::pin(async move {
                if pending {
                    std::future::pending::<()>().await;
                }
                Ok(json!({"ok":true,"message":"next scheduled occurrence"}))
            })
        }));
        let once = service.create(job("one off", true)).await.unwrap();
        let periodic = service.create(job("periodic", false)).await.unwrap();
        let stop = ProcessCancellation::default();
        let runner = {
            let (service, stop) = (service.clone(), stop.clone());
            tokio::spawn(async move { service.run_until_stopped(stop, 1).await })
        };
        tokio::time::timeout(Duration::from_secs(2), entered.acquire_many(2))
            .await
            .unwrap()
            .unwrap()
            .forget();
        stop.cancel();
        let result = tokio::time::timeout(Duration::from_secs(7), runner)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            result.unwrap_err(),
            "Scheduler drain exceeded five seconds; execution outcomes may be unknown"
        );
        assert!(service.inner.running.lock().unwrap().is_empty());
        assert_eq!(service.reconcile_interrupted_runs().await.unwrap(), 2);
        for id in [&once.id, &periodic.id] {
            let runs = service.list_runs(id.clone()).await.unwrap();
            assert_eq!(runs[0]["status"], "failed");
            assert_eq!(runs[0]["error"], INTERRUPTED_RUN);
        }
        assert!(!service.get(once.id, None).await.unwrap().unwrap().enabled);
        assert!(
            service
                .get(periodic.id.clone(), None)
                .await
                .unwrap()
                .unwrap()
                .enabled
        );
        service.tick(60_000).await.unwrap();
        assert_eq!(executions.load(Ordering::SeqCst), 2);
        service.tick(120_000).await.unwrap();
        assert_eq!(executions.load(Ordering::SeqCst), 3);
        assert_eq!(service.list_runs(periodic.id).await.unwrap().len(), 2);
        worker.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn owned_poller_observes_panics_and_stops_before_recovery() {
        let (service, worker) = owned_service(Arc::new(|_| {
            Box::pin(async { panic!("fixture effect panicked") })
        }));
        let job = service.create(job("panic", true)).await.unwrap();
        let stop = ProcessCancellation::default();
        let result = tokio::time::timeout(
            Duration::from_secs(2),
            service.run_until_stopped(stop.clone(), 1),
        )
        .await
        .unwrap();
        assert_eq!(result.unwrap_err(), "Scheduler poll task failed");
        assert!(stop.is_cancelled());
        assert!(service.inner.running.lock().unwrap().is_empty());
        assert_eq!(service.reconcile_interrupted_runs().await.unwrap(), 1);
        assert!(!service.get(job.id, None).await.unwrap().unwrap().enabled);
        worker.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn stopping_polls_keeps_inflight_execution_and_its_persisted_result() {
        let connection = crate::db::open_database(Path::new(":memory:")).unwrap();
        crate::db::migrate_database(&connection).unwrap();
        let worker = DatabaseWorker::new(connection, NonZeroU16::new(32).unwrap()).unwrap();
        let entered = Arc::new(tokio::sync::Semaphore::new(0));
        let release = Arc::new(tokio::sync::Semaphore::new(0));
        let finished = Arc::new(tokio::sync::Semaphore::new(0));
        let captured_entered = entered.clone();
        let captured_release = release.clone();
        let mut options = SchedulerOptions::new(
            worker.clone(),
            "/fixture".into(),
            Arc::new(move |_| {
                captured_entered.add_permits(1);
                let release = captured_release.clone();
                Box::pin(async move {
                    release.acquire().await.unwrap().forget();
                    Ok(json!({"ok":true,"message":"delivered"}))
                })
            }),
        );
        options.clock = Arc::new(|| 60_000);
        options.log = Arc::new(|_| {});
        let captured_finished = finished.clone();
        options.on_executed = Some(Arc::new(move |_, _| {
            captured_finished.add_permits(1);
            Ok(())
        }));
        let service = SchedulerService::new(options);
        let job = service
            .create(CreateJob {
                user_id: Some("alice".into()),
                name: "owned fixture".into(),
                cron: "* * * * *".into(),
                tool_name: "fixture.execute".into(),
                input: None,
                session_id: None,
                project_root: None,
                enabled: None,
                approve_execution: true,
            })
            .await
            .unwrap();
        service.start(Some(1));
        tokio::time::timeout(Duration::from_secs(2), entered.acquire())
            .await
            .unwrap()
            .unwrap()
            .forget();
        service.stop();
        let running = service.list_runs(job.id.clone()).await.unwrap();
        assert_eq!(running.len(), 1);
        assert_eq!(running[0]["status"], "running");
        release.add_permits(1);
        tokio::time::timeout(Duration::from_secs(2), finished.acquire())
            .await
            .unwrap()
            .unwrap()
            .forget();
        let runs = service.list_runs(job.id.clone()).await.unwrap();
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0]["status"], "completed");
        assert_eq!(runs[0]["output"], "delivered");
        assert_eq!(
            service
                .get(job.id, Some("alice".into()))
                .await
                .unwrap()
                .unwrap()
                .last_run_at
                .as_deref(),
            Some("1970-01-01T00:01:00.000Z")
        );
        assert_eq!(entered.available_permits(), 0);
        worker.shutdown().await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn interval_start_is_idempotent_and_stop_prevents_future_polls() {
        let connection = crate::db::open_database(Path::new(":memory:")).unwrap();
        crate::db::migrate_database(&connection).unwrap();
        let worker = DatabaseWorker::new(connection, NonZeroU16::new(32).unwrap()).unwrap();
        let count = Arc::new(AtomicUsize::new(0));
        let captured = count.clone();
        let mut options = SchedulerOptions::new(
            worker.clone(),
            "/fixture".into(),
            Arc::new(|_| Box::pin(async { panic!("empty scheduler must not execute") })),
        );
        options.clock = Arc::new(|| 0);
        options.log = Arc::new(|_| {});
        options.before_tick = Some(Arc::new(move || {
            captured.fetch_add(1, Ordering::SeqCst);
            Box::pin(async { Ok(()) })
        }));
        let service = SchedulerService::new(options);
        service.start(Some(10));
        service.start(Some(1));
        tokio::task::yield_now().await;
        tokio::time::advance(Duration::from_millis(9)).await;
        tokio::task::yield_now().await;
        assert_eq!(count.load(Ordering::SeqCst), 0);
        tokio::time::advance(Duration::from_millis(1)).await;
        tokio::task::yield_now().await;
        assert_eq!(count.load(Ordering::SeqCst), 1);
        service.stop();
        service.stop();
        tokio::time::advance(Duration::from_secs(1)).await;
        tokio::task::yield_now().await;
        assert_eq!(count.load(Ordering::SeqCst), 1);
        service.start(Some(7));
        tokio::task::yield_now().await;
        tokio::time::advance(Duration::from_millis(6)).await;
        tokio::task::yield_now().await;
        assert_eq!(count.load(Ordering::SeqCst), 1);
        tokio::time::advance(Duration::from_millis(1)).await;
        tokio::task::yield_now().await;
        assert_eq!(count.load(Ordering::SeqCst), 2);
        service.stop();
        worker.shutdown().await.unwrap();
    }
}
