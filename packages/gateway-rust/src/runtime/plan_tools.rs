//! Owner-scoped plan run controls shared by the API and consent-aware tool registry.
use super::plan_integration::{
    ApplyView, CleanupView, IntegrationError, IntegrationView, PlanIntegration,
};
use crate::{
    db::worker::{DatabaseError, DatabaseWorker},
    execution::process_runner::ProcessCancellation,
    routes::repositories::RepositoryEventSink,
    security::{
        consent_executor::ToolExecutionContext, consent_manager::ConsentManager,
        control_access::owns_workflow_consent_session,
    },
    services::{
        agent_control::DEFAULT_HALTED_MESSAGE,
        plan_runs::{
            AttemptHistory, CancelRun, CreateRun, InspectionDecision, IntegrationRepository,
            PlanRunStore, ResumeRun,
        },
        plan_templates::CATALOG_JSON,
        plan_worker::{PlanRunEvents, PlanWorker},
    },
    text::js_trim,
};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::sync::LazyLock;

pub(crate) fn definitions() -> &'static [Value] {
    static DEFINITIONS: LazyLock<Vec<Value>> = LazyLock::new(|| {
        serde_json::from_str(include_str!("plan-run-tools.json"))
            .expect("embedded plan inspection tool definitions")
    });
    &DEFINITIONS
}

#[derive(Clone)]
pub(crate) struct PlanRunTools {
    db: DatabaseWorker,
    consent: ConsentManager,
    integration: PlanIntegration,
    worker: Option<PlanWorker>,
    events: PlanRunEvents,
    repository_events: RepositoryEventSink,
}

const INTERNAL_ERROR: &str = "Internal Server Error";
const INVALID_DECISIONS: &str = "Invalid inspection decisions";
const CHECKOUT_REQUIRED: &str =
    "Workflow integration requires an owned gateway-local Git checkout inside the project";

#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ApplyOptions {
    allow_partial: bool,
    cleanup: bool,
}

impl Default for ApplyOptions {
    fn default() -> Self {
        Self {
            allow_partial: false,
            cleanup: true,
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct CleanupOptions {
    delete_merged_branches: bool,
}

pub(crate) struct PlanRunMutationError {
    pub(crate) status: u16,
    pub(crate) message: String,
    pub(crate) issues: Option<Vec<Value>>,
}

impl PlanRunMutationError {
    fn new(status: u16, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
            issues: None,
        }
    }

    fn cancelled() -> Self {
        Self::new(409, "Tool execution cancelled")
    }

    fn integration(error: IntegrationError) -> Self {
        match error {
            IntegrationError::Unavailable => Self::new(409, CHECKOUT_REQUIRED),
            IntegrationError::Busy => Self::new(503, "Workflow integration is busy"),
            IntegrationError::Conflict(message) => Self::new(409, message),
            IntegrationError::Cancelled => Self::cancelled(),
            IntegrationError::Git => Self::new(500, INTERNAL_ERROR),
        }
    }
}

impl PlanRunTools {
    pub(crate) fn new(
        db: DatabaseWorker,
        consent: ConsentManager,
        integration: PlanIntegration,
        worker: Option<PlanWorker>,
        events: PlanRunEvents,
        repository_events: RepositoryEventSink,
    ) -> Self {
        Self {
            db,
            consent,
            integration,
            worker,
            events,
            repository_events,
        }
    }

    pub(crate) async fn list(&self, owner: String) -> Result<Vec<Value>, DatabaseError> {
        let consent = self.consent.clone();
        self.db
            .run(move |db| {
                let mut runs = PlanRunStore(db).list(&owner)?;
                for run in &mut runs {
                    attach_pending_approvals(db, &owner, &consent, run)?;
                }
                Ok(runs)
            })
            .await
    }

    pub(crate) async fn get(
        &self,
        owner: String,
        run: String,
    ) -> Result<Option<Value>, DatabaseError> {
        let consent = self.consent.clone();
        self.db
            .run(move |db| {
                let mut run = PlanRunStore(db).get(&owner, &run)?;
                if let Some(run) = &mut run {
                    attach_pending_approvals(db, &owner, &consent, run)?;
                }
                Ok(run)
            })
            .await
    }

    pub(crate) async fn attempts(
        &self,
        owner: String,
        run: String,
        task: String,
    ) -> Result<AttemptHistory, DatabaseError> {
        self.db
            .run(move |db| Ok(PlanRunStore(db).attempts(&owner, &run, &task)?))
            .await
    }

    pub(crate) async fn integration(
        &self,
        owner: String,
        run: String,
    ) -> Result<Option<IntegrationView>, IntegrationError> {
        let lookup = run.clone();
        let repository = self
            .db
            .run(move |db| Ok(PlanRunStore(db).integration_repository(&owner, &lookup)?))
            .await
            .map_err(|_| IntegrationError::Git)?;
        match repository {
            Some(IntegrationRepository::Local(path)) => {
                self.integration.status(&run, &path).await.map(Some)
            }
            Some(IntegrationRepository::Unavailable) => Err(IntegrationError::Unavailable),
            None => Ok(None),
        }
    }

    async fn integration_run(
        &self,
        owner: String,
        run: String,
    ) -> Result<(String, IntegrationRepository), PlanRunMutationError> {
        self.db
            .run(move |db| Ok(PlanRunStore(db).integration_run(&owner, &run)?))
            .await
            .map_err(|_| PlanRunMutationError::new(500, INTERNAL_ERROR))?
            .ok_or_else(|| PlanRunMutationError::new(404, "run not found"))
    }

    fn can_integrate(&self, owner: &str, run: &str, status: &str) -> bool {
        matches!(status, "passed" | "failed" | "cancelled" | "completed")
            && self
                .worker
                .as_ref()
                .is_none_or(|worker| !worker.has_active_attempts(owner, run))
    }

    pub(crate) async fn apply(
        &self,
        owner: String,
        run: String,
        options: ApplyOptions,
        cancellation: &ProcessCancellation,
    ) -> Result<ApplyView, PlanRunMutationError> {
        let (status, repository) = self.integration_run(owner.clone(), run.clone()).await?;
        if !self.can_integrate(&owner, &run, &status) {
            return Err(PlanRunMutationError::new(
                409,
                format!("run is {status}; wait for it to finish before applying"),
            ));
        }
        if !matches!(status.as_str(), "completed" | "passed") && !options.allow_partial {
            return Err(PlanRunMutationError::new(
                409,
                format!("run finished with status {status}; pass allowPartial to apply"),
            ));
        }
        let IntegrationRepository::Local(path) = repository else {
            return Err(PlanRunMutationError::new(409, CHECKOUT_REQUIRED));
        };
        self.integration
            .apply(&run, &path, options.cleanup, cancellation)
            .await
            .map_err(PlanRunMutationError::integration)
    }

    pub(crate) async fn cleanup(
        &self,
        owner: String,
        run: String,
        options: CleanupOptions,
        cancellation: &ProcessCancellation,
    ) -> Result<CleanupView, PlanRunMutationError> {
        let (status, repository) = self.integration_run(owner.clone(), run.clone()).await?;
        if !self.can_integrate(&owner, &run, &status) {
            return Err(PlanRunMutationError::new(
                409,
                format!("run is {status}; clean it up once it has finished or been cancelled"),
            ));
        }
        let IntegrationRepository::Local(path) = repository else {
            return Err(PlanRunMutationError::new(409, CHECKOUT_REQUIRED));
        };
        self.integration
            .cleanup(&run, &path, options.delete_merged_branches, cancellation)
            .await
            .map_err(PlanRunMutationError::integration)
    }

    pub(crate) async fn start(
        &self,
        owner: String,
        plan: String,
        max_workers: Option<u8>,
        origin_session: Option<String>,
        cancellation: ProcessCancellation,
    ) -> Result<Value, PlanRunMutationError> {
        let worker = self
            .worker
            .clone()
            .ok_or_else(|| PlanRunMutationError::new(501, "Native plan workers are unavailable"))?;
        let events = self.events.clone();
        let result = self
            .db
            .run(move |db| {
                if cancellation.is_cancelled() {
                    return Ok(Err(PlanRunMutationError::cancelled()));
                }
                if !worker.accepting() {
                    return Ok(Err(PlanRunMutationError::new(
                        409,
                        "orchestration is shutting down",
                    )));
                }
                let result = PlanRunStore(db).create_text_run(
                    &owner,
                    &plan,
                    max_workers,
                    origin_session.as_deref(),
                )?;
                // Publish and wake on the committing job even if the caller disconnects.
                if let CreateRun::Created(run) = &result {
                    if let Some(run_id) = run["id"].as_str() {
                        events(&owner, run_id, Some(&plan));
                    }
                    worker.wake();
                }
                Ok(Ok(result))
            })
            .await
            .map_err(|_| PlanRunMutationError::new(500, INTERNAL_ERROR))??;
        match result {
            CreateRun::Created(run) => Ok(run),
            CreateRun::Missing => Err(PlanRunMutationError::new(404, "plan not found")),
            CreateRun::Halted => Err(PlanRunMutationError::new(409, DEFAULT_HALTED_MESSAGE)),
            CreateRun::Invalid(issues) => {
                let message = issues
                    .iter()
                    .filter_map(|issue| issue["message"].as_str())
                    .collect::<Vec<_>>()
                    .join("; ");
                Err(PlanRunMutationError {
                    status: 400,
                    message,
                    issues: Some(issues),
                })
            }
            CreateRun::Unsupported => Err(PlanRunMutationError::new(
                501,
                "Native plan execution supports text-only Jait and saved Jait workers, and check-only workers",
            )),
            CreateRun::Full => Err(PlanRunMutationError::new(503, "The plan run queue is full")),
        }
    }

    pub(crate) async fn cancel(
        &self,
        owner: String,
        run: String,
        reason: Option<String>,
        cancellation: ProcessCancellation,
    ) -> Result<Value, PlanRunMutationError> {
        let worker = self.worker.clone();
        let events = self.events.clone();
        let result = self
            .db
            .run(move |db| {
                if cancellation.is_cancelled() {
                    return Ok(None);
                }
                let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
                let store = PlanRunStore(db);
                let result = match reason {
                    Some(reason) => store.cancel_with_reason(&owner, &run, &now, &reason)?,
                    None => store.cancel(&owner, &run, &now)?,
                };
                if let CancelRun::Found { run: view, changed } = &result {
                    if *changed {
                        events(&owner, &run, view["planId"].as_str());
                    }
                    if let Some(worker) = worker {
                        worker.cancel_run(&owner, &run);
                    }
                }
                Ok(Some(result))
            })
            .await
            .map_err(|_| PlanRunMutationError::new(500, INTERNAL_ERROR))?;
        match result {
            Some(CancelRun::Found { run, .. }) => Ok(run),
            Some(CancelRun::Missing) => Err(PlanRunMutationError::new(404, "run not found")),
            Some(CancelRun::Final(status)) => Err(PlanRunMutationError::new(
                409,
                format!("run is {status} and cannot be cancelled"),
            )),
            None => Err(PlanRunMutationError::cancelled()),
        }
    }

    pub(crate) async fn resume(
        &self,
        owner: String,
        run: String,
        decisions: Vec<InspectionDecision>,
        cancellation: ProcessCancellation,
    ) -> Result<Value, PlanRunMutationError> {
        if decisions.len() > 200 || !decisions.iter().all(InspectionDecision::valid) {
            return Err(PlanRunMutationError::new(400, INVALID_DECISIONS));
        }
        let worker = self
            .worker
            .clone()
            .ok_or_else(|| PlanRunMutationError::new(501, "Native plan workers are unavailable"))?;
        let events = self.events.clone();
        let result = self
            .db
            .run(move |db| {
                if cancellation.is_cancelled() {
                    return Ok(Err(PlanRunMutationError::cancelled()));
                }
                if !worker.accepting() {
                    return Ok(Err(PlanRunMutationError::new(
                        503,
                        "Native plan worker is shutting down",
                    )));
                }
                let result = PlanRunStore(db).resume_text_run(&owner, &run, &decisions)?;
                if let ResumeRun::Resumed(view) = &result {
                    events(&owner, &run, view["planId"].as_str());
                    worker.wake();
                }
                Ok(Ok(result))
            })
            .await
            .map_err(|_| PlanRunMutationError::new(500, INTERNAL_ERROR))??;
        match result {
            ResumeRun::Resumed(run) => Ok(run),
            ResumeRun::Missing => Err(PlanRunMutationError::new(404, "run not found")),
            ResumeRun::Halted => Err(PlanRunMutationError::new(409, DEFAULT_HALTED_MESSAGE)),
            ResumeRun::Conflict(error) => Err(PlanRunMutationError::new(409, error)),
            ResumeRun::Unsupported => Err(PlanRunMutationError::new(
                501,
                "Native resume supports runs created by the text-only worker",
            )),
            ResumeRun::Full => Err(PlanRunMutationError::new(503, "The plan run queue is full")),
        }
    }

    pub(crate) async fn execute(
        &self,
        name: &str,
        input: Value,
        execution: &ToolExecutionContext,
    ) -> Value {
        if name == "plan.create" {
            return super::plan_draft::create(
                &self.db,
                self.repository_events.clone(),
                execution,
                input,
            )
            .await;
        }
        let owner = execution.user_id.clone();
        let cancellation = execution.cancellation.clone();
        let in_result =
            |message, data: Value| json!({"ok": true, "message": message, "data": data});
        let failure = |message: &str| json!({"ok": false, "message": message});
        match name {
            "plan.template.list" => {
                static CATALOG: LazyLock<Value> = LazyLock::new(|| {
                    serde_json::from_str(CATALOG_JSON).expect("embedded plan templates")
                });
                return in_result("Plan templates", CATALOG["templates"].clone());
            }
            "plan.run.list" => {
                return match self.list(owner).await {
                    Ok(runs) => in_result("Plan runs", json!(runs)),
                    Err(_) => failure(INTERNAL_ERROR),
                };
            }
            _ => {}
        }
        let Value::Object(mut args) = input else {
            return failure("Invalid plan run arguments");
        };
        if name == "plan.run.start" {
            let Some(plan) = read_tool_id(&args, "planId") else {
                return failure("A valid planId is required");
            };
            if args
                .keys()
                .any(|key| !matches!(key.as_str(), "planId" | "maxWorkers"))
            {
                return failure("Invalid plan run arguments");
            }
            let max_workers = match args.get("maxWorkers") {
                None => 2,
                Some(raw) => {
                    let Some(number) = raw
                        .as_f64()
                        .filter(|n| n.fract() == 0.0 && (1.0..=8.0).contains(n))
                    else {
                        return failure("maxWorkers must be an integer from 1 to 8");
                    };
                    number as u8
                }
            };
            let session = js_trim(&execution.session_id);
            let origin = (!session.is_empty()).then(|| session.to_owned());
            return match self
                .start(owner, plan, Some(max_workers), origin, cancellation)
                .await
            {
                Ok(run) => in_result("Plan run started", run),
                Err(error) => failure(&error.message),
            };
        }
        let Some(run) = read_tool_id(&args, "runId") else {
            return failure("A valid runId is required");
        };
        if name == "plan.run.apply" {
            args.remove("runId");
            let Ok(options) = serde_json::from_value(Value::Object(args)) else {
                return failure("Invalid apply options");
            };
            return match self.apply(owner, run, options, &cancellation).await {
                Ok(view) => in_result("Review branch applied", json!(view)),
                Err(error) => failure(&error.message),
            };
        }
        if name == "plan.run.cleanup" {
            args.remove("runId");
            let Ok(options) = serde_json::from_value(Value::Object(args)) else {
                return failure("Invalid cleanup options");
            };
            return match self.cleanup(owner, run, options, &cancellation).await {
                Ok(view) => in_result("Run worktrees cleaned up", json!(view)),
                Err(error) => failure(&error.message),
            };
        }
        let extra = match name {
            "plan.run.attempts" => Some("taskId"),
            "plan.run.cancel" => Some("reason"),
            "plan.run.resume" => Some("decisions"),
            _ => None,
        };
        if args
            .keys()
            .any(|key| key != "runId" && Some(key.as_str()) != extra)
            || (name == "plan.run.attempts" && !args.contains_key("taskId"))
        {
            return failure("Invalid plan run arguments");
        }
        match name {
            "plan.run.status" => match self.get(owner, run).await {
                Ok(Some(run)) => in_result("Plan run", run),
                Ok(None) => failure("run not found"),
                Err(_) => failure(INTERNAL_ERROR),
            },
            "plan.run.attempts" => {
                let Some(task) = read_tool_id(&args, "taskId") else {
                    return failure("A valid taskId is required");
                };
                match self.attempts(owner, run, task).await {
                    Ok(AttemptHistory::Found(attempts)) => {
                        in_result("Task attempts", json!(attempts))
                    }
                    Ok(AttemptHistory::RunMissing) => failure("run not found"),
                    Ok(AttemptHistory::TaskMissing) => failure("task not found"),
                    Err(_) => failure(INTERNAL_ERROR),
                }
            }
            "plan.run.integration" => match self.integration(owner, run).await {
                Ok(Some(view)) => in_result("Review branch", json!(view)),
                Ok(None) => failure("run not found"),
                Err(IntegrationError::Unavailable) => failure(CHECKOUT_REQUIRED),
                Err(IntegrationError::Busy) => failure("Workflow integration inspection is busy"),
                Err(IntegrationError::Conflict(message)) => failure(&message),
                Err(IntegrationError::Git) => failure(INTERNAL_ERROR),
                Err(IntegrationError::Cancelled) => failure("Tool execution cancelled"),
            },
            "plan.run.cancel" => {
                let reason =
                    match args.get("reason") {
                        None => "cancelled from chat",
                        Some(reason) => {
                            let Some(reason) = reason.as_str().map(js_trim).filter(|s| {
                                (1..=500).contains(&s.encode_utf16().take(501).count())
                            }) else {
                                return failure("Invalid cancellation reason");
                            };
                            reason
                        }
                    };
                match self
                    .cancel(owner, run, Some(reason.into()), cancellation)
                    .await
                {
                    Ok(view) => in_result("Plan run cancelled", view),
                    Err(error) => failure(&error.message),
                }
            }
            "plan.run.resume" => {
                let decisions = match args.get("decisions") {
                    None => Vec::new(),
                    Some(decisions) => {
                        let Ok(decisions) =
                            serde_json::from_value::<Vec<InspectionDecision>>(decisions.clone())
                        else {
                            return failure(INVALID_DECISIONS);
                        };
                        if !decisions.iter().all(InspectionDecision::valid_tool_input) {
                            return failure(INVALID_DECISIONS);
                        }
                        decisions
                    }
                };
                match self.resume(owner, run, decisions, cancellation).await {
                    Ok(view) => in_result("Plan run resumed", view),
                    Err(error) => failure(&error.message),
                }
            }
            _ => failure("Unknown plan run tool"),
        }
    }
}

fn read_tool_id(args: &Map<String, Value>, key: &str) -> Option<String> {
    args.get(key)
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty() && id.encode_utf16().take(201).count() <= 200)
        .map(str::to_owned)
}

fn attach_pending_approvals(
    db: &rusqlite::Connection,
    owner: &str,
    consent: &ConsentManager,
    run: &mut Value,
) -> rusqlite::Result<()> {
    let Some(worker_session) = run["workerSessionId"].as_str() else {
        return Ok(());
    };
    if !owns_workflow_consent_session(db, worker_session, owner)? {
        return Ok(());
    }
    let approvals = consent.list_pending(Some(worker_session)).into_iter().map(|request| {
        let request = request.snapshot();
        json!({"id": request.id, "toolName": request.tool_name, "summary": request.summary, "createdAt": request.created_at})
    }).collect();
    run["pendingApprovals"] = Value::Array(approvals);
    Ok(())
}
