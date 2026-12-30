//! Supervised dispatch for saved workflow tasks and verification gates.
mod agent;
use super::{
    plan_runs::{
        NativeWorker, PlanRunStore, ProfilePause, TextAttempt, TextOutcome, VerificationCheck,
        normalize_gate_path,
    },
    users::UserService,
};
use crate::{
    db::worker::{DatabaseError, DatabaseWorker},
    execution::process_runner::ProcessCancellation,
    routes::providers::redact_text,
    runtime::chat_tools,
    security::{
        consent_executor::{
            ExecuteOptions, ExecutionOrigin, RuntimeMode, ToolExecutionContext, ToolResult,
        },
        consent_manager::ConsentManager,
    },
    text::js_trim,
};
use futures_util::{StreamExt, stream::FuturesUnordered};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, LazyLock, Mutex},
    time::Duration,
};
use tokio::{sync::Notify, task::JoinHandle};

const GLOBAL_WORKERS: usize = 4;
const QUOTA_RETRY: Duration = Duration::from_secs(60);

const WORKER_FAILED: &str =
    "executor failed: the configured Jait model did not complete the task; outcome unknown";
const PROVIDER_UNAVAILABLE: &str = "provider capacity unavailable";
const WORKER_STOPPED: &str = "attempt halted; outcome unknown";
const WORKER_TIMED_OUT: &str = "attempt timed out; outcome unknown";

struct ActiveAttempt {
    provider_keys: Vec<String>,
    owner: String,
    run: String,
    task_id: String,
    stopped: ProcessCancellation,
}

pub(crate) type PlanRunEvents = Arc<dyn Fn(&str, &str, Option<&str>) + Send + Sync>;

#[derive(Clone)]
pub struct PlanWorker {
    database: DatabaseWorker,
    events: PlanRunEvents,
    consent: ConsentManager,
    integration: crate::runtime::plan_integration::PlanIntegration,
    query_tools: crate::runtime::query_tools::QueryTools,
    pub(crate) providers: crate::providers::registry::ProviderRegistry,
    ready: Arc<Notify>,
    active: Arc<Mutex<HashMap<String, ActiveAttempt>>>,
    stop: ProcessCancellation,
}

impl PlanWorker {
    pub(crate) fn new(
        database: DatabaseWorker,
        events: PlanRunEvents,
        consent: ConsentManager,
        integration: crate::runtime::plan_integration::PlanIntegration,
        query_tools: crate::runtime::query_tools::QueryTools,
        providers: crate::providers::registry::ProviderRegistry,
    ) -> Self {
        Self {
            database,
            events,
            consent,
            integration,
            query_tools,
            providers,
            ready: Arc::new(Notify::new()),
            active: Arc::new(Mutex::new(HashMap::new())),
            stop: ProcessCancellation::default(),
        }
    }

    pub fn accepting(&self) -> bool {
        !self.stop.is_cancelled()
    }

    pub fn wake(&self) {
        self.ready.notify_one();
    }

    pub(crate) fn has_active_attempt(&self, owner: &str, run: &str) -> bool {
        self.active
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .values()
            .any(|a| a.owner == owner && a.run == run)
    }

    pub fn cancel_run(&self, owner: &str, run: &str) {
        self.cancel_active(|_, active| active.owner == owner && active.run == run);
    }

    /// Aborts the owner's active attempts and returns whether any were stopped.
    pub fn cancel_owner(&self, owner: &str) -> bool {
        self.cancel_active(|_, active| active.owner == owner)
    }

    pub(crate) fn profile_saved(&self, owner: &str, pause: &ProfilePause) {
        if !pause.attempts.is_empty() {
            self.cancel_active(|id, active| active.owner == owner && pause.attempts.contains(id));
        }
        for (run, plan) in &pause.runs {
            (self.events)(owner, run, plan.as_deref());
        }
        self.wake();
    }

    fn cancel_active(&self, matches: impl Fn(&str, &ActiveAttempt) -> bool) -> bool {
        let active = self
            .active
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let mut stopped = false;
        for (_, attempt) in active.iter().filter(|(id, attempt)| matches(id, attempt)) {
            if !attempt.stopped.is_cancelled() {
                attempt.stopped.cancel();
                stopped = true;
            }
        }
        stopped
    }

    pub fn close(&self) {
        self.stop.cancel();
        self.cancel_active(|_, _| true);
    }

    pub fn start(self) -> PlanWorkerTask {
        let worker = self.clone();
        let task = tokio::spawn(async move {
            let mut work = FuturesUnordered::new();
            while worker.accepting() {
                let mut retry = false;
                let mut quota_wait = false;
                if work.len() < GLOBAL_WORKERS {
                    match worker.claim().await {
                        Ok((Some(attempt), _)) => {
                            let cancelled = worker.register_attempt(&attempt);
                            work.push(worker.run_attempt(Arc::new(attempt), cancelled));
                            continue;
                        }
                        Ok((None, waiting)) => quota_wait = waiting,
                        Err(_) => {
                            eprintln!("Plan worker could not claim a database checkpoint");
                            retry = true;
                        }
                    }
                }
                tokio::select! {
                    _ = worker.stop.wait_cancelled() => break,
                    _ = worker.ready.notified(), if !retry => {},
                    _ = work.next(), if !work.is_empty() => {},
                    _ = tokio::time::sleep(Duration::from_secs(1)), if retry => {},
                    _ = tokio::time::sleep(QUOTA_RETRY), if quota_wait => {},
                }
            }
            while work.next().await.is_some() {}
        });
        PlanWorkerTask { worker: self, task }
    }

    async fn claim(&self) -> Result<(Option<TextAttempt>, bool), DatabaseError> {
        let (active_providers, in_flight) = {
            let active = self
                .active
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            let mut providers = Vec::new();
            let mut tasks = Vec::with_capacity(active.len());
            for attempt in active.values() {
                providers.extend(
                    attempt
                        .provider_keys
                        .iter()
                        .map(|key| (attempt.owner.clone(), key.clone())),
                );
                tasks.push((attempt.run.clone(), attempt.task_id.clone()));
            }
            (providers, tasks)
        };
        let worker = self.clone();
        self.database
            .run(move |db| {
                if !worker.accepting() {
                    return Ok((None, false));
                }
                let mut budget = super::plan_runs::quota::DispatchBudget::new(active_providers);
                let attempt = PlanRunStore(db).claim_text_attempt(&mut budget, &in_flight)?;
                if let Some(attempt) = &attempt {
                    (worker.events)(&attempt.owner, &attempt.run, attempt.plan_id.as_deref());
                }
                Ok((attempt, budget.waiting))
            })
            .await
    }

    fn register_attempt(&self, attempt: &TextAttempt) -> ProcessCancellation {
        let cancelled = ProcessCancellation::default();
        let mut active = self
            .active
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        active.insert(
            attempt.id.clone(),
            ActiveAttempt {
                provider_keys: attempt.provider_keys.clone(),
                owner: attempt.owner.clone(),
                run: attempt.run.clone(),
                task_id: attempt.task.id.clone(),
                stopped: cancelled.clone(),
            },
        );
        if !self.accepting() {
            cancelled.cancel();
        }
        cancelled
    }

    async fn run_attempt(&self, attempt: Arc<TextAttempt>, cancelled: ProcessCancellation) {
        let mut attempt = attempt;
        let outcome = match self.prepare_workspace(&mut attempt, &cancelled).await {
            Ok(()) => self.execute(attempt.clone(), &cancelled).await,
            Err(reason) => TextOutcome::Interrupted(reason),
        };
        let events = self.events.clone();
        let attempt_id = attempt.id.clone();
        let saved = self
            .database
            .run(move |db| {
                let outcome = if cancelled.is_cancelled() {
                    TextOutcome::Interrupted(WORKER_STOPPED)
                } else {
                    outcome
                };
                if PlanRunStore(db).finish_text_attempt(&attempt, outcome)? {
                    events(&attempt.owner, &attempt.run, attempt.plan_id.as_deref());
                }
                Ok(())
            })
            .await;
        self.active
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(&attempt_id);
        if saved.is_err() {
            eprintln!("Plan worker could not advance a database checkpoint");
        }
    }

    async fn prepare_workspace(
        &self,
        attempt: &mut Arc<TextAttempt>,
        cancel: &ProcessCancellation,
    ) -> Result<(), &'static str> {
        if !attempt.task.worktree {
            return Ok(());
        }
        let bound = attempt.clone();
        let path = self
            .database
            .run(move |db| Ok(PlanRunStore(db).text_attempt_verification_root(&bound)?))
            .await
            .map_err(|_| WORKER_FAILED)?
            .ok_or(WORKER_STOPPED)?;
        let workspace = self
            .integration
            .prepare(
                path,
                &attempt.run,
                &attempt.task.id,
                attempt
                    .task
                    .claims
                    .has_writes()
                    .then(|| attempt.task.claims.clone()),
                cancel.clone(),
            )
            .await?;
        let path = workspace.path.clone();
        let bound = attempt.clone();
        let recorded = self
            .database
            .run(move |db| Ok(PlanRunStore(db).record_workspace(&bound, &path)?))
            .await
            .map_err(|_| WORKER_FAILED)?;
        if !recorded || cancel.is_cancelled() {
            return Err(WORKER_STOPPED);
        }
        Arc::get_mut(attempt).ok_or(WORKER_STOPPED)?.workspace = Some(workspace);
        Ok(())
    }

    async fn execute(
        &self,
        attempt: Arc<TextAttempt>,
        cancelled: &ProcessCancellation,
    ) -> TextOutcome {
        let owned = attempt.clone();
        let admitted = self
            .database
            .run(move |db| Ok(PlanRunStore(db).text_attempt_admitted(&owned)?))
            .await;
        if !matches!(admitted, Ok(true)) || cancelled.is_cancelled() {
            return TextOutcome::Interrupted(WORKER_STOPPED);
        }
        if !attempt.task.supported_by_queue() {
            return TextOutcome::Interrupted(WORKER_FAILED);
        }
        let worker = attempt.task.worker.selection();
        if matches!(worker, NativeWorker::None) {
            if attempt.task.verification.is_empty() || !attempt.task.claims.writes.is_empty() {
                return TextOutcome::Interrupted(WORKER_FAILED);
            }
            let report = json!({"taskId":attempt.task.id,"attemptId":attempt.id,"status":"completed",
                "summary":"Check-only task. No agent ran. The verification results determine the outcome.",
                "changedFiles":[],"artifacts":[],"followUps":[]});
            return self
                .run_verification_gates(attempt, report, cancelled, "")
                .await;
        };
        let result = match worker {
            NativeWorker::Jait { model, backend } => {
                self.turn(
                    attempt.clone(),
                    agent::Role::Worker {
                        requested: model.as_deref(),
                        backend: *backend,
                    },
                    cancelled,
                )
                .await
            }
            NativeWorker::Acp { provider_id, model } => {
                self.acp_turn(attempt.clone(), provider_id, model.clone(), cancelled)
                    .await
            }
            _ => Err(WORKER_FAILED),
        };
        let (text, key) = match result {
            Ok(result) => result,
            Err(reason) => return TextOutcome::Interrupted(reason),
        };
        match report(&attempt, &text, &key) {
            TextOutcome::Passed { report, .. } => {
                self.run_verification_gates(attempt, report, cancelled, &key)
                    .await
            }
            other => other,
        }
    }

    async fn run_verification_gates(
        &self,
        mut attempt: Arc<TextAttempt>,
        report: Value,
        cancelled: &ProcessCancellation,
        api_key: &str,
    ) -> TextOutcome {
        let mut results = Vec::with_capacity(attempt.task.verification.len());
        let mut failed_required = Vec::new();
        let mut snapshot = None;
        let reported: Vec<String> = report["changedFiles"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|path| path.as_str().map(str::to_owned))
            .collect();
        let mut verifying = None;
        if let Some(workspace) = attempt.workspace.as_ref().filter(|w| w.writing).cloned() {
            let owned = attempt.clone();
            let root = self
                .database
                .run(move |db| Ok(PlanRunStore(db).text_attempt_verification_root(&owned)?))
                .await;
            if !matches!(root,Ok(Some(path)) if path==workspace.path) || cancelled.is_cancelled() {
                return TextOutcome::Interrupted(WORKER_STOPPED);
            }
            let lease = match self
                .integration
                .before_checks(
                    workspace,
                    attempt.task.claims.clone(),
                    reported.clone(),
                    cancelled.clone(),
                )
                .await
            {
                Ok(lease) => lease,
                Err(reason) => return TextOutcome::Interrupted(reason),
            };
            // All gates, including the reviewer, now see the combined tree.
            Arc::make_mut(&mut attempt).workspace = Some(lease.workspace.clone());
            let result = lease
                .workspace
                .snapshot(attempt.task.claims.clone(), reported.clone())
                .await;
            let detail = match result.as_ref() {
                Ok(scope) => format!(
                    "{} changed files in scope. Deleted files: {}",
                    scope.changed.len(),
                    scope.deleted.join(", ")
                ),
                Err(reason) => reason.to_string(),
            };
            results.push(json!({"gateId":"system:scope","label":"Changes stay within declared writes","required":true,"passed":result.is_ok(),"detail":clean(&detail,2000,api_key)}));
            match result {
                Err(reason) => {
                    return TextOutcome::Failed {
                        error: reason.into(),
                        report: Some(report),
                        verification: Some(results),
                        retryable: false,
                    };
                }
                Ok(scope) => {
                    snapshot = Some(scope);
                    verifying = Some(lease);
                }
            }
        }
        // Required deterministic failures avoid spending any reviewer tokens.
        let mut gates = attempt.task.verification.iter().collect::<Vec<_>>();
        gates.sort_by_key(|gate| matches!(gate.check, VerificationCheck::Review { .. }));
        let mut deterministic_failed = false;
        for gate in gates {
            if cancelled.is_cancelled() {
                return TextOutcome::Interrupted(WORKER_STOPPED);
            }
            if let Some(workspace) = &attempt.workspace
                && !workspace.current().await
            {
                return TextOutcome::Interrupted(
                    "The workflow branch changed during verification.",
                );
            }
            let result = match &gate.check {
                VerificationCheck::Command {
                    command,
                    timeout_seconds,
                } => {
                    self.run_verification_command(
                        attempt.clone(),
                        command,
                        *timeout_seconds,
                        cancelled,
                    )
                    .await
                }
                VerificationCheck::Review { .. } if deterministic_failed => {
                    Err("not run: a required deterministic gate failed first".into())
                }
                VerificationCheck::Review { review } => {
                    let role = agent::Role::Reviewer {
                        check: review,
                        report: &report,
                    };
                    match self.turn(attempt.clone(), role, cancelled).await {
                        Ok((text, key)) => Ok(agent::verdict(&text, &key)),
                        Err(WORKER_STOPPED) => return TextOutcome::Interrupted(WORKER_STOPPED),
                        Err(PROVIDER_UNAVAILABLE) if gate.required => {
                            return TextOutcome::Interrupted(PROVIDER_UNAVAILABLE);
                        }
                        Err(PROVIDER_UNAVAILABLE) => Err(PROVIDER_UNAVAILABLE.into()),
                        Err(_) => Err("reviewer could not finish".into()),
                    }
                }
                VerificationCheck::File { file_check } => {
                    self.run_file_check(attempt.clone(), file_check.clone(), cancelled)
                        .await
                }
                VerificationCheck::Artifact { artifact_path } => {
                    self.run_verification_artifact(attempt.clone(), artifact_path)
                        .await
                }
            }
            .unwrap_or_else(|message| ToolResult::message(false, message));
            if cancelled.is_cancelled() {
                return TextOutcome::Interrupted(WORKER_STOPPED);
            }
            let data = result.data.unwrap_or_default();
            let unfinished = ["yielded", "isBackground", "timedOut"]
                .iter()
                .any(|field| data[*field].as_bool() == Some(true));
            let passed = result.ok && !unfinished;
            let output = if unfinished {
                "command did not finish before its deadline, so the gate cannot pass"
            } else if gate.id.is_some() {
                if result.message.trim().is_empty() {
                    "no output"
                } else {
                    &result.message
                }
            } else {
                data["output"]
                    .as_str()
                    .filter(|output| !output.trim().is_empty())
                    .unwrap_or(&result.message)
            };
            let detail = clean(output, 2_000, api_key);
            if let Some(id) = &gate.id {
                results.push(json!({
                    "gateId": id,
                    "label": gate.label,
                    "required": gate.required,
                    "passed": passed,
                    "detail": detail,
                }));
                if gate.required && !passed {
                    if !matches!(gate.check, VerificationCheck::Review { .. }) {
                        deterministic_failed = true;
                    }
                    failed_required.push(gate.label.as_str());
                }
            } else if let VerificationCheck::Command { command, .. } = &gate.check {
                results.push(json!({
                    "label": gate.label,
                    "command": command,
                    "passed": passed,
                    "exitCode": data["exitCode"].as_i64().unwrap_or(-1),
                    "output": detail,
                }));
                if !passed {
                    return TextOutcome::Failed {
                        error: format!("verification gate failed: {}", gate.label),
                        report: Some(report),
                        verification: Some(results),
                        retryable: true,
                    };
                }
            }
        }
        if !failed_required.is_empty() {
            return TextOutcome::Failed {
                error: format!("verification failed: {}", failed_required.join("; ")),
                report: Some(report),
                verification: Some(results),
                retryable: true,
            };
        }
        if let (Some(lease), Some(snapshot)) = (verifying, snapshot) {
            let workspace = &lease.workspace;
            let owned = attempt.clone();
            let root = self
                .database
                .run(move |db| Ok(PlanRunStore(db).text_attempt_verification_root(&owned)?))
                .await;
            if !matches!(root,Ok(Some(path)) if path==workspace.path) || cancelled.is_cancelled() {
                return TextOutcome::Interrupted(WORKER_STOPPED);
            }
            match self.integration.integrate(lease,attempt.task.claims.clone(),reported,snapshot,cancelled.clone()).await{
                Ok(head)=>results.push(json!({"gateId":"system:integration","label":"Merged into the review branch","required":true,"passed":true,"detail":format!("integration head {head}")})),
                Err(reason)=>return TextOutcome::Interrupted(reason)
            }
        }
        TextOutcome::Passed {
            report,
            verification: results,
        }
    }

    async fn run_file_check(
        &self,
        attempt: Arc<TextAttempt>,
        check: super::plan_file_checks::FileCheck,
        cancelled: &ProcessCancellation,
    ) -> Result<ToolResult, String> {
        let admitted = attempt.clone();
        let root = self
            .database
            .run(move |db| Ok(PlanRunStore(db).text_attempt_verification_root(&admitted)?))
            .await
            .map_err(|_| "could not check repository ownership")?
            .ok_or("an owned gateway-local repository is required")?;
        let expected = root.clone();
        let result = tokio::select! {biased;
            ()=cancelled.wait_cancelled()=>return Err("verification cancelled".into()),
            result=tokio::task::spawn_blocking(move||check.run(&root))=>result.map_err(|_|"verification did not finish")?,
        };
        let current = self
            .database
            .run(move |db| Ok(PlanRunStore(db).text_attempt_verification_root(&attempt)?))
            .await
            .map_err(|_| "could not recheck repository ownership")?;
        if current.as_ref() != Some(&expected) {
            return Err("verification attempt or repository changed".into());
        }
        result
    }

    async fn run_verification_artifact(
        &self,
        attempt: Arc<TextAttempt>,
        raw_path: &str,
    ) -> Result<ToolResult, String> {
        let path = normalize_gate_path(raw_path)
            .ok_or_else(|| "gate path must be a repository-relative file".to_owned())?;
        let root = self
            .database
            .run(move |db| Ok(PlanRunStore(db).text_attempt_verification_root(&attempt)?))
            .await
            .map_err(|error| error.to_string())?
            .ok_or_else(|| "an owned gateway-local repository is required".to_owned())?;
        let missing = |_| "artifact could not be verified".to_owned();
        let root = tokio::fs::canonicalize(root).await.map_err(missing)?;
        let file = tokio::fs::canonicalize(root.join(&path))
            .await
            .map_err(missing)?;
        if file == root || !file.starts_with(&root) {
            return Err("file resolves outside the repository".into());
        }
        if !tokio::fs::symlink_metadata(file)
            .await
            .map_err(missing)?
            .is_file()
        {
            return Err(format!("{path} must be a regular file"));
        }
        Ok(ToolResult::message(
            true,
            "artifact file exists in the repository",
        ))
    }

    async fn run_verification_command(
        &self,
        attempt: Arc<TextAttempt>,
        command: &str,
        timeout_seconds: u64,
        cancelled: &ProcessCancellation,
    ) -> Result<ToolResult, String> {
        let admitted = attempt.clone();
        let (root, disabled) = self
            .database
            .run(move |db| {
                let root = PlanRunStore(db).text_attempt_verification_root(&admitted)?;
                let disabled = UserService::new(db)
                    .get_settings(&admitted.owner)?
                    .disabled_tools;
                Ok((root, disabled))
            })
            .await
            .map_err(|error| error.to_string())?;
        let Some(root) = root else {
            return Err("command gates need an owned gateway-local repository".into());
        };
        let project_root = tokio::fs::canonicalize(root)
            .await
            .map_err(|_| "command gate repository is unavailable".to_owned())?;
        let session_id = format!("workflow:{}", attempt.run);
        let (_, mut executor) = chat_tools::project_tools_with_terminals(
            &attempt.owner,
            &session_id,
            self.consent.clone(),
            chat_tools::ProjectToolOptions {
                disabled_tools: disabled.into_iter().collect(),
                account_tool_db: Some(self.database.clone()),
                ..Default::default()
            },
        )?;
        let database = self.database.clone();
        let authority_attempt = attempt.clone();
        Arc::get_mut(&mut executor)
            .expect("new workflow tool executor")
            .set_effect_authority(Arc::new(move |context| {
                let database = database.clone();
                let attempt = authority_attempt.clone();
                Box::pin(async move {
                    if let Some(workspace) = &attempt.workspace
                        && !workspace.current().await
                    {
                        return Err(
                            "The workflow branch changed while waiting for command approval."
                                .into(),
                        );
                    }
                    let root = database
                        .run(move |db| {
                            Ok(PlanRunStore(db).text_attempt_verification_root(&attempt)?)
                        })
                        .await
                        .map_err(|error| error.to_string())?;
                    if let Some(root) = root
                        && tokio::fs::canonicalize(root)
                            .await
                            .is_ok_and(|root| root == context.project_root)
                    {
                        return Ok(());
                    }
                    Err(
                        "command gate attempt or repository changed while awaiting execution"
                            .into(),
                    )
                })
            }));
        let context = ToolExecutionContext {
            user_id: attempt.owner.clone(),
            session_id,
            action_id: attempt.id.clone(),
            project_root,
            origin: ExecutionOrigin::Workflow,
            runtime_mode: RuntimeMode::Guarded,
            cancellation: cancelled.clone(),
            on_output: None,
            on_nested_event: None,
        };
        executor
            .execute(
                "terminal.run",
                &json!({"command": command, "timeoutMs": timeout_seconds.clamp(1, 86_400) * 1000}),
                &context,
                ExecuteOptions::default(),
            )
            .await
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct ReportArtifact {
    path: String,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    kind: Value,
}
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ModelReport {
    task_id: String,
    attempt_id: String,
    status: String,
    summary: String,
    #[serde(default)]
    changed_files: Vec<String>,
    #[serde(default, deserialize_with = "report_artifacts")]
    artifacts: Vec<ReportArtifact>,
    #[serde(default)]
    follow_ups: Vec<String>,
    #[serde(
        default,
        deserialize_with = "deserialize_report_error",
        skip_serializing_if = "Option::is_none"
    )]
    error: Option<String>,
}

// A derived struct also accepts a positional sequence. Require actual JSON
// objects and keep duplicate-field detection in the typed deserializer.
fn report_artifacts<'de, D>(deserializer: D) -> Result<Vec<ReportArtifact>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error;
    let items = Vec::<&serde_json::value::RawValue>::deserialize(deserializer)?;
    if items.len() > 50 {
        return Err(D::Error::custom("too many report artifacts"));
    }
    items
        .into_iter()
        .map(|item| {
            if !item.get().starts_with('{') {
                return Err(D::Error::custom("expected an artifact object"));
            }
            serde_json::from_str(item.get()).map_err(D::Error::custom)
        })
        .collect()
}

fn deserialize_report_error<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    String::deserialize(deserializer).map(Some)
}

static REPORT_CREDENTIALS: LazyLock<[(regex::Regex, &str); 3]> = LazyLock::new(|| {
    [
        (
            regex::Regex::new(
                r"(?s:-----BEGIN [A-Z ]*PRIVATE KEY-----.*?-----END [A-Z ]*PRIVATE KEY-----)",
            )
            .expect("static private key pattern"),
            "[redacted private key]",
        ),
        (
            regex::Regex::new(concat!(
                r"(?-u:\b)(?:github_pat_[A-Za-z0-9_]{20,}|gh[pousr]_[A-Za-z0-9]{20,}",
                r"|sk-[A-Za-z0-9_-]{16,}|AKIA[0-9A-Z]{16})(?-u:\b)",
            ))
            .expect("static credential pattern"),
            "[redacted token]",
        ),
        (
            regex::Regex::new(r"(?i:(?-u:\b)Bearer[\s\u{feff}]+[A-Za-z0-9._~+/=-]{12,})")
                .expect("static bearer token pattern"),
            "Bearer [redacted]",
        ),
    ]
});

static REPORT_SECRET_ASSIGNMENT: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"(?i:(?-u:\b)(password|passwd|secret|token|api[_-]?key)([\s\u{feff}]*[:=][\s\u{feff}]*)\S+)")
        .expect("static secret assignment pattern")
});

fn redact_report_text(value: &str, key: &str) -> String {
    let mut redacted = js_trim(value).to_owned();
    if !key.is_empty() {
        redacted = redacted.replace(key, "[redacted]");
    }
    redact_report_secrets(redacted)
}

/// Mask credential shapes in saved evidence before taking excerpts.
pub(crate) fn redact_report_secrets(mut redacted: String) -> String {
    for (pattern, replacement) in REPORT_CREDENTIALS.iter() {
        if let std::borrow::Cow::Owned(next) = pattern.replace_all(&redacted, *replacement) {
            redacted = next;
        }
    }
    redact_text(&REPORT_SECRET_ASSIGNMENT.replace_all(&redacted, "${1}${2}[redacted]"))
}

fn clean(value: &str, maximum: usize, key: &str) -> String {
    redact_report_text(value, key)
        .chars()
        .take(maximum)
        .collect()
}

fn bound_report_text(value: &str, maximum: usize, ellipsis: bool, key: &str) -> String {
    let mut text = redact_report_text(value, key);
    if text.encode_utf16().count() > maximum {
        let budget = maximum - usize::from(ellipsis);
        let mut units = 0;
        let mut cut = text.len();
        for (index, ch) in text.char_indices() {
            units += ch.len_utf16();
            if units > budget {
                cut = index;
                break;
            }
        }
        text.truncate(cut);
        if ellipsis {
            text.push('…');
        }
    }
    text
}

fn report_path(raw: &str, key: &str) -> Option<String> {
    super::plan_runs::workflow_path(raw).filter(|path| {
        path != "."
            && (key.is_empty() || !path.contains(key))
            && !REPORT_CREDENTIALS
                .iter()
                .any(|(pattern, _)| pattern.is_match(path))
            && redact_text(path) == *path
    })
}

fn report(attempt: &TextAttempt, text: &str, key: &str) -> TextOutcome {
    let rejected = || TextOutcome::Failed {
        error: "invalid agent report: expected a bounded report for this task and attempt".into(),
        report: None,
        verification: None,
        retryable: true,
    };
    if text.len() > 64 * 1024 {
        return rejected();
    }
    // The reference extracts one object even from a fenced reply. Do not
    // deserialize a bare array as the struct's fields in declaration order.
    let (Some(start), Some(end)) = (text.find('{'), text.rfind('}')) else {
        return rejected();
    };
    let Some(candidate) = text.get(start..=end) else {
        return rejected();
    };
    let Ok(mut report) = serde_json::from_str::<ModelReport>(candidate) else {
        return rejected();
    };
    if report.task_id != attempt.task.id
        || report.attempt_id != attempt.id
        || report.follow_ups.len() > 20
    {
        return rejected();
    }
    if report.changed_files.len() > 500 {
        return rejected();
    }
    let writable = attempt
        .workspace
        .as_ref()
        .is_some_and(|workspace| workspace.writing);
    if !writable && !report.changed_files.is_empty() {
        return rejected();
    }
    let mut changes = Vec::new();
    for file in report.changed_files {
        let Some(path) = report_path(&file, key) else {
            return rejected();
        };
        if !attempt.task.claims.permits_write(&path) {
            return rejected();
        }
        if !changes.contains(&path) {
            changes.push(path);
        }
    }
    report.changed_files = changes;
    for artifact in &mut report.artifacts {
        let Some(path) = report_path(&artifact.path, key) else {
            return rejected();
        };
        artifact.path = path;
        artifact.kind = artifact
            .kind
            .as_str()
            .map(|kind| bound_report_text(kind, 64, false, key))
            .filter(|kind| !kind.is_empty())
            .map_or(Value::Null, Value::String);
    }
    report.summary = bound_report_text(&report.summary, 4000, true, key);
    if report.summary.is_empty() {
        return rejected();
    }
    report.follow_ups = report
        .follow_ups
        .iter()
        .map(|value| bound_report_text(value, 500, true, key))
        .filter(|value| !value.is_empty())
        .collect();
    report.error = report
        .error
        .map(|error| bound_report_text(&error, 2000, true, key));
    match (report.status.as_str(), report.error.as_ref()) {
        ("completed", None) => TextOutcome::Passed {
            report: json!(report),
            verification: Vec::new(),
        },
        ("failed" | "blocked", Some(error)) if !error.is_empty() => TextOutcome::Failed {
            error: error.clone(),
            retryable: report.status == "failed",
            report: Some(json!(report)),
            verification: None,
        },
        _ => rejected(),
    }
}

#[cfg(test)]
mod report_reference_tests;

#[cfg(test)]
mod report_tests {
    use super::*;

    pub(super) fn attempt() -> TextAttempt {
        TextAttempt {
            completed_dependencies: Vec::new(),
            previous_attempt: None,
            provider_keys: vec!["jait:openai".into()],
            run: "run".into(),
            plan_id: None,
            owner: "owner".into(),
            id: "current".into(),
            task: serde_json::from_value(json!({"id":"task","title":"Check report"})).unwrap(),
            number: 1,
            repo_id: None,
            repo_path: None,
            workspace: None,
        }
    }

    #[test]
    fn bounds_and_redacts_a_valid_agent_report() {
        let token = format!("ghp_{}", "a".repeat(36));
        let input = json!({
            "taskId": "task",
            "attemptId": "current",
            "status": "completed",
            "summary": format!("Pushed with {token} and password=fixture-value {}", "🦀".repeat(4000)),
            "artifacts": [{"path":"./out/token=example.txt","kind":format!("{} {token}", "x".repeat(40))}],
            "followUps": [" ", format!("Bearer {}", "a".repeat(24))],
        });
        let TextOutcome::Passed {
            report,
            verification,
        } = report(&attempt(), &input.to_string(), "fixture-provider-key")
        else {
            panic!("expected a valid report");
        };
        let summary = report["summary"].as_str().unwrap();
        assert!(summary.starts_with("Pushed with [redacted token] and password=[redacted] "));
        assert!(summary.ends_with('…'));
        assert!(summary.encode_utf16().count() <= 4000);
        assert_eq!(
            report["artifacts"],
            json!([{
                "path":"out/token=example.txt",
                "kind":format!("{} [redacted token]", "x".repeat(40)),
            }])
        );
        assert_eq!(report["followUps"], json!(["Bearer [redacted]"]));
        assert!(verification.is_empty());
    }

    #[test]
    fn report_projects_optional_artifact_fields_and_bounds_utf16_text() {
        let summary_prefix = format!("{}🦀", "x".repeat(3997));
        let artifact_kind = format!("{}🦀", "x".repeat(62));
        let input = json!({
            "taskId":"task", "attemptId":"current", "status":"completed",
            "summary":format!("{summary_prefix}xx"),
            "artifacts":[
                {"path":"out/first.txt", "kind":false, "comment":"ignored"},
                {"path":"out/second.txt", "kind":null},
                {"path":"out/third.txt", "kind":format!("{artifact_kind}xx")},
            ],
        });
        let TextOutcome::Passed { report, .. } = report(&attempt(), &input.to_string(), "") else {
            panic!("expected a valid report");
        };
        assert_eq!(report["summary"], format!("{summary_prefix}…"));
        assert_eq!(
            report["artifacts"],
            json!([
                {"path":"out/first.txt"},
                {"path":"out/second.txt"},
                {"path":"out/third.txt", "kind":artifact_kind},
            ])
        );
    }

    #[test]
    fn rejects_credentials_and_outside_paths_in_an_agent_report() {
        let credential_path = format!("out/github_pat_{}.txt", "a".repeat(30));
        for path in [
            credential_path.as_str(),
            "out/fixture-provider-key.txt",
            "../outside.txt",
        ] {
            let input = json!({
                "taskId":"task", "attemptId":"current", "status":"completed", "summary":"Done",
                "artifacts":[{"path":path}],
            });
            let TextOutcome::Failed {
                error,
                report: rejected,
                ..
            } = report(&attempt(), &input.to_string(), "fixture-provider-key")
            else {
                panic!("expected a rejected path");
            };
            assert!(rejected.is_none());
            assert!(!error.contains(path));
        }
    }

    #[test]
    fn refuses_agent_reports_for_another_attempt_or_with_control_fields() {
        let input =
            json!({"taskId":"task","attemptId":"current","status":"completed","summary":"Done"});
        for (field, value) in [
            ("taskId", json!("other")),
            ("attemptId", json!("old")),
            ("verified", json!(true)),
            ("status", json!("passed")),
            ("error", json!("failed")),
            ("error", Value::Null),
        ] {
            let mut invalid = input.clone();
            invalid[field] = value;
            assert!(matches!(
                report(&attempt(), &invalid.to_string(), ""),
                TextOutcome::Failed { report: None, .. }
            ));
        }
    }
}

#[cfg(test)]
mod profile_pause_tests {
    use super::*;
    use crate::{
        routes::{auth::AuthState, code_graph, threads::ThreadRoutes},
        security::{consent_manager::ConsentManagerOptions, http_auth},
        services::{
            code_graph::service::CodeGraphService,
            plan_runs::{AttemptHistory, plan_worker_selection_tests::saved_worker_run},
        },
    };
    use axum::{body::Body, http::Request};
    use tower::ServiceExt;

    const KEY: &str = "profile-pause-test-key";

    fn worker(auth: &AuthState, events: PlanRunEvents) -> PlanWorker {
        let project = std::path::Path::new("/fixture-repository");
        let graph = code_graph::CodeGraphRoutes {
            auth: auth.clone(),
            backend: Arc::new(code_graph::NativeCodeGraphBackend {
                service: Arc::new(CodeGraphService::with_worker(
                    auth.worker(),
                    String::new(),
                    String::new(),
                    Arc::new(|_| panic!("worker pause does not build a code graph")),
                    Arc::new(|_| Box::pin(async { None })),
                )),
                projects: code_graph::owned_projects_from_auth(auth.clone()),
            }),
            cwd: project.to_string_lossy().into_owned(),
        };
        PlanWorker::new(
            auth.worker(),
            events,
            ConsentManager::new(ConsentManagerOptions::default()),
            crate::runtime::plan_integration::PlanIntegration::new(project.into(), project),
            crate::runtime::query_tools::QueryTools::new(graph),
            Default::default(),
        )
    }

    async fn save_http_response(
        routes: &ThreadRoutes,
        owner: Option<&str>,
        profile: &Value,
    ) -> axum::response::Response {
        let id = profile["id"].as_str().unwrap();
        let mut request = Request::put(format!("/api/persona-agents/{id}"))
            .header("content-type", "application/json");
        if let Some(owner) = owner {
            let token = http_auth::sign_auth_token(
                &http_auth::AuthUser {
                    id: owner.into(),
                    username: owner.into(),
                },
                KEY,
            )
            .unwrap();
            request = request.header("authorization", format!("Bearer {token}"));
        }
        routes
            .clone()
            .router()
            .oneshot(request.body(Body::from(profile.to_string())).unwrap())
            .await
            .unwrap()
    }

    async fn save_http(routes: &ThreadRoutes, owner: &str, profile: &Value) -> u16 {
        save_http_response(routes, Some(owner), profile)
            .await
            .status()
            .as_u16()
    }

    #[tokio::test]
    async fn agent_profile_creation_requires_a_persisted_row() {
        let (db, _, mut profile) = saved_worker_run();
        db.execute_batch(
            "CREATE TRIGGER skip_new_profile BEFORE INSERT ON persona_agents
             BEGIN SELECT RAISE(IGNORE); END;",
        )
        .unwrap();
        let auth = AuthState::new(db, KEY.into()).unwrap();
        let (events, mut changes) = tokio::sync::mpsc::unbounded_channel();
        let routes = ThreadRoutes::new(auth.clone()).with_thread_lifecycle(Arc::new(
            move |owner, kind, _| {
                events.send((owner.to_owned(), kind.to_owned())).unwrap();
            },
        ));
        profile["id"] = json!("new-profile");
        assert_eq!(save_http(&routes, "owner", &profile).await, 500);
        let reply = routes
            .persona_profile_tool(
                "owner",
                false,
                json!({"action":"create","profile":{"name":"New helper","providerId":"jait"}}),
            )
            .await
            .unwrap();
        assert_eq!(
            reply,
            json!({"ok":false,"message":"Unable to save agent profile."})
        );
        assert!(changes.try_recv().is_err());

        auth.with_database(|db| {
            assert_eq!(
                crate::services::persona_profiles::list(db, "owner")?.len(),
                1
            );
            db.execute_batch("DROP TRIGGER skip_new_profile")?;
            Ok(())
        })
        .await
        .unwrap();

        assert_eq!(save_http(&routes, "owner", &profile).await, 200);
        assert_eq!(
            changes.try_recv().unwrap(),
            ("owner".into(), "agent.profile.changed".into())
        );
        assert!(changes.try_recv().is_err());
        auth.with_database(|db| {
            let profiles = crate::services::persona_profiles::list(db, "owner")?;
            assert_eq!(profiles.len(), 2);
            assert!(
                profiles
                    .iter()
                    .any(|profile| profile["id"] == "new-profile")
            );
            Ok(())
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn agent_profile_creation_reports_storage_exhaustion_and_allows_retry() {
        use crate::services::persona_profiles;

        let (db, _, mut profile) = saved_worker_run();
        let auth = AuthState::new(db, KEY.into()).unwrap();
        let (events, mut changes) = tokio::sync::mpsc::unbounded_channel();
        let routes = ThreadRoutes::new(auth.clone()).with_thread_lifecycle(Arc::new(
            move |owner, kind, _| {
                events.send((owner.to_owned(), kind.to_owned())).unwrap();
            },
        ));
        let (existing, page_limit) = auth
            .with_database(|db| {
                let existing = persona_profiles::list(db, "owner")?;
                db.execute_batch("VACUUM")?;
                let page_count: u32 = db.query_row("PRAGMA page_count", [], |row| row.get(0))?;
                let page_limit: u32 =
                    db.query_row("PRAGMA max_page_count", [], |row| row.get(0))?;
                let limit: u32 = db.query_row(
                    &format!("PRAGMA max_page_count = {page_count}"),
                    [],
                    |row| row.get(0),
                )?;
                assert_eq!(limit, page_count);
                Ok((existing, page_limit))
            })
            .await
            .unwrap();

        profile["id"] = json!("new-profile");
        profile["reportsToId"] = json!("reviewer");
        // Force new SQLite pages within the valid profile size.
        profile["persona"] = json!("fixture ".repeat(1_100));
        let input = json!({"action":"create","profile":{
            "name":"New helper", "providerId":"jait",
            "persona":profile["persona"], "reportsToId":"reviewer"
        }});
        let anonymous = save_http_response(&routes, None, &profile).await;
        assert_eq!(anonymous.status(), 401);
        let mut foreign_profile = profile.clone();
        foreign_profile["id"] = json!("reviewer");
        assert_eq!(save_http(&routes, "other", &foreign_profile).await, 404);
        let denied = routes
            .persona_profile_tool(
                "other",
                false,
                json!({"action":"update","id":"reviewer","profile":{"name":"Renamed"}}),
            )
            .await
            .unwrap();
        assert_eq!(
            denied,
            json!({"ok":false,"message":"Agent profile not found."})
        );

        let full = save_http_response(&routes, Some("owner"), &profile).await;
        assert_eq!(full.status(), 507);
        let body = axum::body::to_bytes(full.into_body(), 4096).await.unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&body).unwrap(),
            json!({"error":"Insufficient storage to save the agent profile."})
        );
        let tool_failure = routes
            .persona_profile_tool("owner", false, input.clone())
            .await
            .unwrap();
        assert_eq!(
            tool_failure,
            json!({"ok":false,"message":"Insufficient storage to save the agent profile."})
        );
        assert!(changes.try_recv().is_err());

        let retained = existing.clone();
        auth.with_database(move |db| {
            assert_eq!(persona_profiles::list(db, "owner")?, retained);
            let restored: u32 = db.query_row(
                &format!("PRAGMA max_page_count = {page_limit}"),
                [],
                |row| row.get(0),
            )?;
            assert_eq!(restored, page_limit);
            db.execute_batch(
                "CREATE TRIGGER reject_profile_save BEFORE INSERT ON persona_agents
                 BEGIN SELECT RAISE(ABORT, 'database or disk is full'); END;",
            )?;
            Ok(())
        })
        .await
        .unwrap();

        // A different SQLite error with the same diagnostic text stays generic.
        assert_eq!(save_http(&routes, "owner", &profile).await, 500);
        let generic_failure = routes
            .persona_profile_tool("owner", false, input)
            .await
            .unwrap();
        assert_eq!(
            generic_failure,
            json!({"ok":false,"message":"Unable to save agent profile."})
        );
        assert!(changes.try_recv().is_err());
        let retained = existing;
        auth.with_database(move |db| {
            assert_eq!(persona_profiles::list(db, "owner")?, retained);
            db.execute_batch("DROP TRIGGER reject_profile_save")?;
            Ok(())
        })
        .await
        .unwrap();

        assert_eq!(save_http(&routes, "owner", &profile).await, 200);
        assert_eq!(
            changes.try_recv().unwrap(),
            ("owner".into(), "agent.profile.changed".into())
        );
        assert!(changes.try_recv().is_err());
        auth.with_database(|db| {
            let saved = persona_profiles::select(db, "new-profile", "owner")?.unwrap();
            assert_eq!(saved["reportsToId"], "reviewer");
            assert_eq!(persona_profiles::list(db, "owner")?.len(), 2);
            Ok(())
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn plan_profile_pause_is_atomic_and_fences_results_after_restore() {
        let (db, run, profile) = saved_worker_run();
        let auth = AuthState::new(db, KEY.into()).unwrap();
        let (events, mut changes) = tokio::sync::mpsc::unbounded_channel();
        let worker = worker(
            &auth,
            Arc::new(move |owner, run, plan| {
                events
                    .send((owner.to_owned(), run.to_owned(), plan.map(str::to_owned)))
                    .unwrap();
            }),
        );
        let routes = ThreadRoutes::new(auth.clone()).with_plan_worker(Some(worker.clone()));
        let (attempt, _) = worker.claim().await.unwrap();
        let attempt = attempt.unwrap();
        assert_eq!(attempt.task.id, "produce");
        let stopped = worker.register_attempt(&attempt);
        let event = ("owner".to_owned(), run.clone(), attempt.plan_id.clone());
        assert_eq!(changes.try_recv().unwrap(), event);

        let attempt_ref = attempt.id.clone();
        let run_ref = run.clone();
        auth.with_database(move |db| {
            // Frozen native tasks are authoritative even if the retained source differs.
            db.execute(
                "UPDATE orchestration_runs SET definition = json_set(
                    json_set(definition, '$.rustTasks', json_extract(definition, '$.tasks')),
                    '$.tasks[0].worker.agentId', 'source-only') WHERE id = ?1",
                [&run_ref],
            )?;
            assert_eq!(db.execute(
                "UPDATE orchestration_attempts SET worktree_ref = '/recorded-worktree' WHERE id = ?1",
                [&attempt_ref],
            )?, 1);
            // A foreign run carries the same saved profile identity in its frozen data.
            db.execute(
                "INSERT INTO orchestration_runs
                   (id, user_id, title, status, max_workers, definition, created_at, updated_at)
                 SELECT 'foreign-run', 'other', title, status, max_workers, definition, created_at, updated_at
                 FROM orchestration_runs WHERE id = ?1",
                [&run_ref],
            )?;
            db.execute(
                "INSERT INTO orchestration_task_runs
                   (run_id, task_id, state, current_attempt_id, updated_at)
                 VALUES ('foreign-run', 'produce', 'running', 'foreign-attempt', 'now')",
                [],
            )?;
            db.execute(
                "INSERT INTO orchestration_attempts (id, run_id, task_id, attempt_no, state, started_at)
                 VALUES ('foreign-attempt', 'foreign-run', 'produce', 1, 'running', 'now')",
                [],
            )?;
            db.execute_batch(
                "CREATE TRIGGER reject_interruption BEFORE UPDATE OF state ON orchestration_task_runs
                 WHEN NEW.state = 'interrupted'
                 BEGIN SELECT RAISE(ABORT, 'fixture interruption failure'); END;",
            )?;
            Ok(())
        })
        .await
        .unwrap();

        let mut paused = profile.clone();
        paused["paused"] = json!(true);
        let input = json!({"action":"update", "id":"reviewer", "profile":{"paused":true}});
        assert_eq!(save_http(&routes, "other", &paused).await, 404);
        let foreign = routes
            .persona_profile_tool("other", false, input.clone())
            .await
            .unwrap();
        assert_eq!(foreign["ok"], false);
        assert_eq!(foreign["message"], "Agent profile not found.");
        assert_eq!(save_http(&routes, "owner", &paused).await, 500);
        auth.with_database(|db| {
            db.execute_batch(
                "DROP TRIGGER reject_interruption;
                 CREATE TRIGGER skip_profile_update BEFORE UPDATE OF data ON persona_agents
                 BEGIN SELECT RAISE(IGNORE); END;",
            )?;
            Ok(())
        })
        .await
        .unwrap();
        assert_eq!(save_http(&routes, "owner", &paused).await, 500);

        auth.with_database(|db| {
            db.execute_batch(
                "DROP TRIGGER skip_profile_update;
                 CREATE TRIGGER rewrite_profile_update AFTER UPDATE OF data ON persona_agents
                 WHEN json_extract(NEW.data, '$.paused') = 1
                 BEGIN UPDATE persona_agents SET data = OLD.data WHERE id = NEW.id; END;",
            )?;
            Ok(())
        })
        .await
        .unwrap();
        let unconfirmed = routes
            .persona_profile_tool("owner", false, input.clone())
            .await
            .unwrap();
        assert_eq!(
            unconfirmed,
            json!({"ok":false,"message":"Unable to save agent profile."})
        );
        assert!(!stopped.is_cancelled());
        assert!(changes.try_recv().is_err());

        let run_ref = run.clone();
        auth.with_database(move |db| {
            let profile =
                crate::services::persona_profiles::select(db, "reviewer", "owner")?.unwrap();
            let store = PlanRunStore(db);
            assert_eq!(profile["paused"], false);
            assert_eq!(
                store.get("owner", &run_ref)?.unwrap()["tasks"][0]["state"],
                "running"
            );
            assert!(matches!(store.attempts("owner", &run_ref, "produce")?,
                AttemptHistory::Found(attempts) if attempts[0]["state"] == "running"));
            db.execute_batch("DROP TRIGGER rewrite_profile_update")?;
            Ok(())
        })
        .await
        .unwrap();

        assert_eq!(save_http(&routes, "owner", &profile).await, 200);
        assert!(!stopped.is_cancelled());
        assert!(changes.try_recv().is_err());
        let reply = routes
            .persona_profile_tool("owner", false, input)
            .await
            .unwrap();
        assert_eq!(reply["data"]["agent"]["paused"], true, "{reply}");
        assert!(stopped.is_cancelled());
        assert_eq!(changes.try_recv().unwrap(), event);
        assert!(changes.try_recv().is_err());
        assert_eq!(save_http(&routes, "owner", &profile).await, 200);
        assert!(worker.has_active_attempt("owner", &run));
        assert!(
            worker.claim().await.unwrap().0.is_none(),
            "slot stays reserved while draining"
        );

        let attempt_ref = attempt.id.clone();
        auth.with_database(move |db| {
            let store = PlanRunStore(db);
            assert!(!store.finish_text_attempt(
                &attempt,
                TextOutcome::Passed {
                    report: json!({"summary":"Late output"}),
                    verification: vec![],
                }
            )?);
            let view = store.get("owner", &run)?.unwrap();
            assert_eq!(view["paused"], false);
            assert_eq!(view["status"], "interrupted");
            assert_eq!(view["tasks"][0]["state"], "interrupted");
            assert!(view["tasks"][0]["result"].is_null());
            assert_eq!(view["tasks"][1]["state"], "pending");
            assert_eq!(view["tasks"][2]["state"], "ready");
            let AttemptHistory::Found(history) = store.attempts("owner", &run, "produce")? else {
                panic!("owner can inspect the original attempt");
            };
            assert_eq!(history.len(), 1);
            assert_eq!(history[0]["id"], attempt.id);
            assert_eq!(history[0]["state"], "interrupted");
            assert_eq!(history[0]["worktreeRef"], "/recorded-worktree");
            assert!(history[0]["result"].is_null());
            assert!(matches!(
                store.attempts("other", &run, "produce")?,
                AttemptHistory::RunMissing
            ));
            assert!(matches!(store.attempts("other", "foreign-run", "produce")?,
                AttemptHistory::Found(attempts) if attempts[0]["state"] == "running"));
            Ok(())
        })
        .await
        .unwrap();
        worker.active.lock().unwrap().remove(&attempt_ref);
        let independent = worker.claim().await.unwrap().0.unwrap();
        assert_eq!(independent.task.id, "independent");
        auth.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn plan_profile_restore_wakes_idle_admission() {
        let (db, _run, profile) = saved_worker_run();
        // Drain the independent task first, leaving only work for the paused profile.
        db.execute(
            "UPDATE orchestration_task_runs SET state = 'passed' WHERE task_id = 'independent'",
            [],
        )
        .unwrap();
        db.execute(
            "UPDATE persona_agents SET data = json_set(data, '$.paused', json('true')) WHERE id = 'reviewer'",
            [],
        )
        .unwrap();
        let auth = AuthState::new(db, KEY.into()).unwrap();
        let worker = worker(&auth, Arc::new(|_, _, _| {}));
        let routes = ThreadRoutes::new(auth.clone()).with_plan_worker(Some(worker.clone()));
        let (attempt, quota_wait) = worker.claim().await.unwrap();
        assert!(attempt.is_none() && !quota_wait);

        let restore = routes.persona_profile_tool(
            "owner",
            false,
            json!({"action":"update", "id":"reviewer", "profile":{"paused":profile["paused"]}}),
        );
        let (noticed, restored) = tokio::join!(
            tokio::time::timeout(Duration::from_secs(5), worker.ready.notified()),
            restore,
        );
        assert_eq!(restored.unwrap()["ok"], true);
        noticed.expect("the idle scheduler notification must be delivered");
        let resumed = worker.claim().await.unwrap().0.unwrap();
        assert_eq!(resumed.task.id, "produce");
        assert_eq!(resumed.number, 1);
        auth.shutdown().await.unwrap();
    }
}

pub struct PlanWorkerTask {
    worker: PlanWorker,
    task: JoinHandle<()>,
}

impl PlanWorkerTask {
    pub async fn shutdown(mut self) -> Result<(), tokio::task::JoinError> {
        self.worker.close();
        (&mut self.task).await
    }
}

impl Drop for PlanWorkerTask {
    fn drop(&mut self) {
        self.worker.close();
    }
}
