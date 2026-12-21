//! Authenticated lifecycle and inspection routes for persisted plan runs.
use super::auth::{self, AuthState, response};
use crate::runtime::plan_integration::{IntegrationError, PlanIntegration};
use crate::security::control_access::owns_workflow_consent_session;
use crate::services::{
    agent_control::DEFAULT_HALTED_MESSAGE,
    plan_runs::{
        AttemptHistory, CancelRun, CreateRun, InspectionDecision, IntegrationRepository,
        PlanRunStore, ResumeRun,
    },
    plan_templates,
    plan_worker::{PlanRunEvents, PlanWorker},
};
use axum::{
    Json, Router,
    extract::{Path, Request, State, rejection::JsonRejection},
    http::{HeaderMap, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Map, Value, json};

#[derive(Clone)]
pub struct PlanRunRoutes {
    pub auth: AuthState,
    pub worker: Option<PlanWorker>,
    pub(crate) events: PlanRunEvents,
    pub(crate) integration: PlanIntegration,
    pub consent: Option<crate::security::consent_manager::ConsentManager>,
}

pub(crate) enum IntegrationAdmission {
    Ready(std::path::PathBuf),
    Unknown,
    Refused(&'static str),
}

impl PlanRunRoutes {
    /// Cancellation is durable before all active worker handles have drained.
    /// Both conditions must hold before touching any workflow worktree or ref.
    pub(crate) fn authorize_integration(
        &self,
        db: &rusqlite::Connection,
        owner: &str,
        run: &str,
        partial: bool,
    ) -> rusqlite::Result<IntegrationAdmission> {
        use IntegrationAdmission::{Ready, Refused, Unknown};
        use rusqlite::OptionalExtension;
        let row=db.query_row("SELECT status, paused,
            EXISTS(SELECT 1 FROM orchestration_attempts WHERE run_id=r.id AND state IN ('running','verifying')),
            EXISTS(SELECT 1 FROM orchestration_task_runs WHERE run_id=r.id AND state IN ('running','verifying','ready','interrupted','pending'))
            FROM orchestration_runs r WHERE r.user_id=?1 AND r.id=?2",rusqlite::params![owner,run],
            |r|Ok((r.get::<_,String>(0)?,r.get::<_,bool>(1)?,r.get::<_,bool>(2)?,r.get::<_,bool>(3)?))).optional()?;
        let Some((status, paused, busy, unfinished)) = row else {
            return Ok(Unknown);
        };
        if !matches!(
            status.as_str(),
            "passed" | "completed" | "failed" | "cancelled" | "blocked"
        ) || (paused && status != "cancelled")
            || busy
            || unfinished
            || self
                .worker
                .as_ref()
                .is_some_and(|worker| worker.has_active_attempt(owner, run))
        {
            return Ok(Refused(
                "Wait for the run and its workers to finish before applying or cleaning up.",
            ));
        }
        if !partial && !matches!(status.as_str(), "completed" | "passed") {
            return Ok(Refused(
                "This run did not pass. Applying partial results requires allowPartial.",
            ));
        }
        Ok(match PlanRunStore(db).integration_repository(owner, run)? {
            None => Unknown,
            Some(IntegrationRepository::Local(path)) => Ready(path),
            Some(IntegrationRepository::Unavailable) => Refused(
                "Workflow integration requires an owned gateway-local Git checkout inside the project",
            ),
        })
    }

    async fn finished_checkout(
        &self,
        owner: String,
        id: String,
        partial: bool,
    ) -> Result<std::path::PathBuf, Box<Response>> {
        let service = self.clone();
        match self
            .auth
            .worker()
            .run(move |db| Ok(service.authorize_integration(db, &owner, &id, partial)?))
            .await
        {
            Ok(IntegrationAdmission::Ready(path)) => Ok(path),
            Ok(IntegrationAdmission::Unknown) => {
                Err(Box::new(response(404, json!({"error":"run not found"}))))
            }
            Ok(IntegrationAdmission::Refused(message)) => {
                Err(Box::new(response(409, json!({"error":message}))))
            }
            Err(_) => Err(Box::new(internal_error())),
        }
    }

    pub fn router(self) -> Router {
        Router::new()
            .route("/api/plans/{id}/runs", post(create))
            .route("/api/plan-runs", get(list))
            .route("/api/plan-templates", get(list_templates))
            .route(
                "/api/plan-templates/{id}/instantiate",
                post(instantiate_template),
            )
            .route("/api/plan-runs/{runId}", get(get_run))
            .route("/api/plan-runs/{runId}/integration", get(integration))
            .route("/api/plan-runs/{runId}/apply", post(apply))
            .route("/api/plan-runs/{runId}/cleanup", post(cleanup))
            .route(
                "/api/plan-runs/{runId}/tasks/{taskId}/attempts",
                get(attempts),
            )
            .route("/api/plan-runs/{runId}/cancel", post(cancel))
            .route("/api/plan-runs/{runId}/resume", post(resume))
            .with_state(self)
    }
}

fn internal_error() -> Response {
    response(500, json!({"error":"Internal Server Error"}))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ResumeBody {
    #[serde(default)]
    decisions: Vec<InspectionDecision>,
}

async fn resume(
    State(state): State<PlanRunRoutes>,
    headers: HeaderMap,
    Path(run): Path<String>,
    body: Result<Json<ResumeBody>, JsonRejection>,
) -> Response {
    // Fastify validates the schema before the handler authenticates.
    let Ok(Json(body)) = body else {
        return validation_error("body must be object");
    };
    if body.decisions.len() > 200 {
        return validation_error("body/decisions must NOT have more than 200 items");
    }
    if let Some(message) = body
        .decisions
        .iter()
        .enumerate()
        .find_map(|(index, decision)| decision.validation_message(index))
    {
        return validation_error(message);
    }
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    let Some(worker) = state.worker else {
        return response(501, json!({"error":"Native plan workers are unavailable"}));
    };
    let result = state
        .auth
        .with_database(move |db| {
            if !worker.accepting() {
                return Ok(None);
            }
            let result = PlanRunStore(db).resume_text_run(&user.id, &run, &body.decisions)?;
            if let ResumeRun::Resumed(view) = &result {
                (state.events)(&user.id, &run, view["planId"].as_str());
                worker.wake();
            }
            Ok(Some(result))
        })
        .await;
    match result {
        Ok(Some(ResumeRun::Resumed(run))) => response(200, json!({"run":run})),
        Ok(Some(ResumeRun::Missing)) => response(404, json!({"error":"run not found"})),
        Ok(Some(ResumeRun::Halted)) => response(409, json!({"error":DEFAULT_HALTED_MESSAGE})),
        Ok(Some(ResumeRun::Conflict(error))) => response(409, json!({"error":error})),
        Ok(Some(ResumeRun::Unsupported)) => response(
            501,
            json!({"error":"This run needs a worker, workspace or verification gate unavailable in the native queue"}),
        ),
        Ok(Some(ResumeRun::Full)) => response(503, json!({"error":"The plan run queue is full"})),
        Ok(None) => response(503, json!({"error":"Native plan worker is shutting down"})),
        Err(_) => internal_error(),
    }
}

async fn create(
    State(state): State<PlanRunRoutes>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    let (parts, body) = request.into_parts();
    // The reference authenticates /api/* in a global onRequest hook,
    // before body parsing and schema validation.
    let user = match auth::require_user(&state.auth, &parts.headers).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    let body = match auth::parse_body(body, &parts.headers).await {
        Ok(body) => body,
        Err(error) => return *error,
    };
    let max_workers = match create_run_workers(&body) {
        Ok(workers) => workers,
        Err(message) => return validation_error(message),
    };
    let Some(worker) = state.worker else {
        return response(501, json!({"error":"Native plan workers are unavailable"}));
    };
    let result = state
        .auth
        .with_database(move |db| {
            if !worker.accepting() {
                return Ok(None);
            }
            let result =
                PlanRunStore(db).create_text_run(&worker.providers, &user.id, &id, max_workers)?;
            // Notify on the committing job even if the client disconnected.
            if let CreateRun::Created(run) = &result {
                if let Some(run_id) = run["id"].as_str() {
                    (state.events)(&user.id, run_id, Some(&id));
                }
                worker.wake();
            }
            Ok(Some(result))
        })
        .await;
    match result {
        Ok(Some(CreateRun::Created(run))) => response(201, json!({"run":run})),
        Ok(Some(CreateRun::Missing)) => response(404, json!({"error":"plan not found"})),
        Ok(Some(CreateRun::Halted)) => response(409, json!({"error":DEFAULT_HALTED_MESSAGE})),
        Ok(Some(CreateRun::Invalid(issues))) => {
            let message = issues
                .iter()
                .filter_map(|issue| issue["message"].as_str())
                .collect::<Vec<_>>()
                .join("; ");
            response(400, json!({"error":message,"issues":issues}))
        }
        Ok(Some(CreateRun::Unsupported)) => response(
            501,
            json!({"error":"This plan needs a worker, tool or verification gate unavailable in the native queue"}),
        ),
        Ok(Some(CreateRun::Full)) => response(503, json!({"error":"The plan run queue is full"})),
        Ok(None) => response(409, json!({"error":"orchestration is shutting down"})),
        Err(_) => internal_error(),
    }
}

fn create_run_workers(body: &Value) -> Result<Option<u8>, &'static str> {
    let fields = body.as_object().ok_or("body must be object")?;
    let Some(value) = fields.get("maxWorkers") else {
        return Ok(Some(2));
    };
    let value = match value.as_array().map(Vec::as_slice) {
        Some([item]) => item,
        _ => value,
    };
    let number = match value {
        Value::Number(number) => number.as_f64().unwrap_or(f64::NAN),
        Value::String(text) if !text.is_empty() => crate::text::parse_js_number_string(text),
        Value::Bool(flag) => f64::from(u8::from(*flag)),
        Value::Null => 0.0,
        _ => f64::NAN,
    };
    // Fastify lets coerced infinities through to orchestration validation.
    if number.is_infinite() {
        return Ok(None);
    }
    if number.fract() != 0.0 {
        return Err("body/maxWorkers must be integer");
    }
    if number < 1.0 {
        return Err("body/maxWorkers must be >= 1");
    }
    if number > 8.0 {
        return Err("body/maxWorkers must be <= 8");
    }
    Ok(Some(number as u8))
}

fn validation_error(message: impl AsRef<str>) -> Response {
    response(
        400,
        json!({
            "statusCode": 400, "code": "FST_ERR_VALIDATION", "error": "Bad Request", "message": message.as_ref(),
        }),
    )
}

async fn list_templates(State(state): State<PlanRunRoutes>, headers: HeaderMap) -> Response {
    if let Err(response) = auth::require_user(&state.auth, &headers).await {
        return *response;
    }
    (
        [(header::CONTENT_TYPE, "application/json")],
        plan_templates::CATALOG_JSON,
    )
        .into_response()
}

async fn instantiate_template(
    State(state): State<PlanRunRoutes>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    let (parts, body) = request.into_parts();
    let body = match auth::parse_body(body, &parts.headers).await {
        Ok(body) => body,
        Err(error) => return *error,
    };
    let params = match template_parameters(&body) {
        Ok(params) => params,
        Err(message) => return validation_error(message),
    };
    if let Err(error) = auth::require_user(&state.auth, &parts.headers).await {
        return *error;
    }
    match plan_templates::instantiate(&id, &params) {
        Ok(plan) => response(200, plan),
        Err(error) => response(400, error),
    }
}

fn template_parameters(body: &Value) -> Result<Map<String, Value>, String> {
    if !body.is_object() {
        return Err("body must be object".into());
    }
    let Some(params) = body.get("params") else {
        return Ok(Map::new());
    };
    let params = params.as_object().ok_or("body/params must be object")?;
    if params.len() > 50 {
        return Err("body/params must NOT have more than 50 properties".into());
    }
    params
        .iter()
        .map(|(key, value)| {
            // Fastify uses Ajv's scalar and single-item array coercions here.
            let value = match value.as_array().map(Vec::as_slice) {
                Some([item]) => item,
                _ => value,
            };
            let field = key.replace('~', "~0").replace('/', "~1");
            let text = match value {
                Value::Null => String::new(),
                Value::String(text) => text.clone(),
                Value::Bool(_) | Value::Number(_) => crate::services::calendar::js_text(value),
                _ => return Err(format!("body/params/{field} must be string")),
            };
            let limit = plan_templates::MAX_PARAMETER_LENGTH;
            if text.chars().count() > limit {
                return Err(format!(
                    "body/params/{field} must NOT have more than {limit} characters"
                ));
            }
            Ok((key.clone(), Value::String(text)))
        })
        .collect()
}

pub(crate) fn attach_pending_approvals(
    db: &rusqlite::Connection,
    owner: &str,
    consent: Option<&crate::security::consent_manager::ConsentManager>,
    run: &mut Value,
) -> rusqlite::Result<()> {
    let (Some(consent), Some(worker_session)) = (consent, run["workerSessionId"].as_str()) else {
        return Ok(());
    };
    if !owns_workflow_consent_session(db, worker_session, owner)? {
        return Ok(());
    }
    let approvals = consent
        .list_pending(Some(worker_session))
        .into_iter()
        .map(|req| {
            let req = req.snapshot();
            json!({
                "id": req.id,
                "toolName": req.tool_name,
                "summary": req.summary,
                "createdAt": req.created_at,
            })
        })
        .collect();
    run["pendingApprovals"] = Value::Array(approvals);
    Ok(())
}

async fn list(State(state): State<PlanRunRoutes>, headers: HeaderMap) -> Response {
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    let consent = state.consent;
    match state
        .auth
        .worker()
        .run(move |db| {
            let mut runs = PlanRunStore(db).list(&user.id)?;
            for run in &mut runs {
                attach_pending_approvals(db, &user.id, consent.as_ref(), run)?;
            }
            Ok(runs)
        })
        .await
    {
        Ok(runs) => response(200, json!({"runs":runs})),
        Err(_) => internal_error(),
    }
}

async fn get_run(
    State(state): State<PlanRunRoutes>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    let consent = state.consent;
    match state
        .auth
        .worker()
        .run(move |db| {
            let mut run = PlanRunStore(db).get(&user.id, &id)?;
            if let Some(run) = &mut run {
                attach_pending_approvals(db, &user.id, consent.as_ref(), run)?;
            }
            Ok(run)
        })
        .await
    {
        Ok(Some(run)) => response(200, json!({"run":run})),
        Ok(None) => response(404, json!({"error":"run not found"})),
        Err(_) => internal_error(),
    }
}

async fn integration(
    State(state): State<PlanRunRoutes>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    let run = id.clone();
    let repository = state
        .auth
        .worker()
        .run(move |db| Ok(PlanRunStore(db).integration_repository(&user.id, &run)?))
        .await;
    let result = match repository {
        Ok(Some(IntegrationRepository::Local(path))) => state.integration.status(&id, &path).await,
        Ok(Some(IntegrationRepository::Unavailable)) => Err(IntegrationError::Unavailable),
        Ok(None) => return response(404, json!({"error":"run not found"})),
        Err(_) => return internal_error(),
    };
    match result {
        Ok(integration) => response(200, json!({"integration":integration})),
        Err(IntegrationError::Unavailable) => response(
            409,
            json!({"error":
                "Workflow integration requires an owned gateway-local Git checkout inside the project"
            }),
        ),
        Err(IntegrationError::Busy) => response(
            503,
            json!({"error":"Workflow integration inspection is busy"}),
        ),
        Err(IntegrationError::Conflict(error)) => response(409, json!({"error": error})),
        Err(IntegrationError::Git) => internal_error(),
    }
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ApplyBody {
    #[serde(default)]
    allow_partial: bool,
    #[serde(default = "default_true")]
    cleanup: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CleanupBody {
    #[serde(default)]
    delete_merged_branches: bool,
}

async fn apply(
    State(state): State<PlanRunRoutes>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    let headers = request.headers().clone();
    // Fastify validates the schema before the handler authenticates.
    let raw = match auth::parse_body(request.into_body(), &headers).await {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let body: ApplyBody = if raw.is_null() {
        ApplyBody {
            allow_partial: false,
            cleanup: true,
        }
    } else {
        match serde_json::from_value(raw) {
            Ok(v) => v,
            Err(_) => return validation_error("Invalid apply options"),
        }
    };
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    let path = match state
        .finished_checkout(user.id, id.clone(), body.allow_partial)
        .await
    {
        Ok(path) => path,
        Err(response) => return *response,
    };
    match state.integration.apply(&id, &path, body.cleanup).await {
        Ok(applied) => response(200, json!({"applied": applied})),
        Err(IntegrationError::Unavailable) => response(
            409,
            json!({"error":
                "Workflow integration requires an owned gateway-local Git checkout inside the project"
            }),
        ),
        Err(IntegrationError::Busy) => {
            response(503, json!({"error": "Workflow integration is busy"}))
        }
        Err(IntegrationError::Conflict(error)) => response(409, json!({"error": error})),
        Err(IntegrationError::Git) => internal_error(),
    }
}

async fn cleanup(
    State(state): State<PlanRunRoutes>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    let headers = request.headers().clone();
    // Fastify validates the schema before the handler authenticates.
    let raw = match auth::parse_body(request.into_body(), &headers).await {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let body: CleanupBody = if raw.is_null() {
        CleanupBody::default()
    } else {
        match serde_json::from_value(raw) {
            Ok(v) => v,
            Err(_) => return validation_error("Invalid cleanup options"),
        }
    };
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    let repo = match state.finished_checkout(user.id, id.clone(), true).await {
        Ok(path) => path,
        Err(response) => return *response,
    };
    match state
        .integration
        .cleanup(&id, &repo, body.delete_merged_branches)
        .await
    {
        Ok(cleanup) => response(200, json!({"cleanup": cleanup})),
        Err(IntegrationError::Unavailable) => response(
            409,
            json!({"error":
                "Workflow integration requires an owned gateway-local Git checkout inside the project"
            }),
        ),
        Err(IntegrationError::Busy) => {
            response(503, json!({"error": "Workflow integration is busy"}))
        }
        Err(IntegrationError::Conflict(error)) => response(409, json!({"error": error})),
        Err(IntegrationError::Git) => internal_error(),
    }
}

async fn attempts(
    State(state): State<PlanRunRoutes>,
    headers: HeaderMap,
    Path((run, task)): Path<(String, String)>,
) -> Response {
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    match state
        .auth
        .worker()
        .run(move |db| Ok(PlanRunStore(db).attempts(&user.id, &run, &task)?))
        .await
    {
        Ok(AttemptHistory::Found(attempts)) => response(200, json!({"attempts":attempts})),
        Ok(AttemptHistory::RunMissing) => response(404, json!({"error":"run not found"})),
        Ok(AttemptHistory::TaskMissing) => response(404, json!({"error":"task not found"})),
        Err(_) => internal_error(),
    }
}

async fn cancel(
    State(state): State<PlanRunRoutes>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let worker = state.worker;
    match state
        .auth
        .with_database(move |db| {
            let result = PlanRunStore(db).cancel(&user.id, &id, &now)?;
            if let CancelRun::Found { run, changed } = &result {
                if *changed {
                    (state.events)(&user.id, &id, run["planId"].as_str());
                }
                if let Some(worker) = worker {
                    worker.cancel_run(&user.id, &id);
                }
            }
            Ok(result)
        })
        .await
    {
        Ok(CancelRun::Found { run, .. }) => response(200, json!({"run":run})),
        Ok(CancelRun::Missing) => response(404, json!({"error":"run not found"})),
        Ok(CancelRun::Final(status)) => response(
            409,
            json!({"error":format!("run is {status} and cannot be cancelled")}),
        ),
        Err(_) => internal_error(),
    }
}
