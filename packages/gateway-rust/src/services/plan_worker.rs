//! Supervised dispatch for saved workflow tasks and verification gates.
mod agent;
use super::{
    plan_runs::{
        NativeWorker, PlanRunStore, TextAttempt, TextOutcome, VerificationCheck,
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
const WORKER_STOPPED: &str = "attempt halted; outcome unknown";
const WORKER_TIMED_OUT: &str = "attempt timed out; outcome unknown";

struct ActiveAttempt {
    provider_key: String,
    owner: String,
    run: String,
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
        self.cancel_active(|active| active.owner == owner && active.run == run);
    }

    /// Aborts the owner's active attempts and returns whether any were stopped.
    pub fn cancel_owner(&self, owner: &str) -> bool {
        self.cancel_active(|active| active.owner == owner)
    }

    fn cancel_active(&self, matches: impl Fn(&ActiveAttempt) -> bool) -> bool {
        let active = self
            .active
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let mut stopped = false;
        for attempt in active.values().filter(|attempt| matches(attempt)) {
            if !attempt.stopped.is_cancelled() {
                attempt.stopped.cancel();
                stopped = true;
            }
        }
        stopped
    }

    pub fn close(&self) {
        self.stop.cancel();
        self.cancel_active(|_| true);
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
        let active = self
            .active
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .values()
            .map(|a| (a.owner.clone(), a.provider_key.clone()))
            .collect();
        let worker = self.clone();
        self.database
            .run(move |db| {
                if !worker.accepting() {
                    return Ok((None, false));
                }
                let mut budget = super::plan_runs::quota::DispatchBudget::new(active);
                let attempt = PlanRunStore(db).claim_text_attempt(&mut budget)?;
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
                provider_key: attempt.provider_key.clone(),
                owner: attempt.owner.clone(),
                run: attempt.run.clone(),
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
        let (_, mut executor) = chat_tools::project_tools_with_policy(
            &attempt.owner,
            &session_id,
            self.consent.clone(),
            None,
            disabled.into_iter().collect(),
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
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReportArtifact {
    path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    kind: Option<String>,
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
    #[serde(default)]
    artifacts: Vec<ReportArtifact>,
    #[serde(default)]
    follow_ups: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

fn clean(value: &str, maximum: usize, key: &str) -> String {
    let value = if key.is_empty() {
        value.to_owned()
    } else {
        value.replace(key, "[redacted]")
    };
    static SECRETS: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(concat!(
            r"(?s:-----BEGIN [A-Z ]*PRIVATE KEY-----.*?-----END [A-Z ]*PRIVATE KEY-----)",
            r"|\b(?:github_pat_[A-Za-z0-9_]{20,}|gh[pousr]_[A-Za-z0-9]{20,}|AKIA[0-9A-Z]{16})\b",
            r"|(?i:\b(?:password|passwd|secret|token|api[_-]?key)\s*[:=]\s*\S+)",
        ))
        .expect("static report redaction rules")
    });
    let redacted = SECRETS.replace_all(value.trim(), "[redacted]");
    redact_text(&redacted).chars().take(maximum).collect()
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
    let text = text.trim();
    let parsed = serde_json::from_str::<ModelReport>(text).or_else(|_| {
        let start = text.find('{').unwrap_or_default();
        let end = text.rfind('}').map_or(text.len(), |end| end + 1);
        serde_json::from_str(text.get(start..end).unwrap_or_default())
    });
    let Ok(mut report) = parsed else {
        return rejected();
    };
    if report.task_id != attempt.task.id
        || report.attempt_id != attempt.id
        || report.follow_ups.len() > 20
    {
        return rejected();
    }
    if report.changed_files.len() > 500 || report.artifacts.len() > 50 {
        return rejected();
    }
    let writable = attempt
        .workspace
        .as_ref()
        .is_some_and(|workspace| workspace.writing);
    if !writable && !report.changed_files.is_empty() {
        return rejected();
    }
    let normalized = |path: &str| {
        super::plan_runs::workflow_path(path).filter(|s| s != "." && clean(s, 240, key) == *s)
    };
    let mut changes = Vec::new();
    for file in report.changed_files {
        let Some(path) = normalized(&file) else {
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
        let Some(path) = normalized(&artifact.path) else {
            return rejected();
        };
        artifact.path = path;
        artifact.kind = artifact
            .kind
            .take()
            .map(|kind| clean(&kind, 64, key))
            .filter(|kind| !kind.is_empty());
    }
    report.summary = clean(&report.summary, 4000, key);
    if report.summary.is_empty() {
        return rejected();
    }
    report.follow_ups = report
        .follow_ups
        .iter()
        .map(|value| clean(value, 500, key))
        .filter(|value| !value.is_empty())
        .collect();
    report.error = report.error.map(|error| clean(&error, 2000, key));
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
