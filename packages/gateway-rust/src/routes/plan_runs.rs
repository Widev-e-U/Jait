//! Authenticated lifecycle and inspection routes for persisted plan runs.
use super::auth::{self, AuthState, Authenticated, ParsedBody, response};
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
    extract::{Path, State, rejection::JsonRejection},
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

impl AsRef<AuthState> for PlanRunRoutes {
    fn as_ref(&self) -> &AuthState {
        &self.auth
    }
}

const CHECKOUT_REQUIRED: &str =
    "Workflow integration requires an owned gateway-local Git checkout inside the project";
const MUTATION_BUSY: &str = "Workflow integration is busy";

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
            Some(IntegrationRepository::Unavailable) => Refused(CHECKOUT_REQUIRED),
        })
    }

    // Apply and cleanup validate their options before requesting login.
    async fn finished_checkout(
        &self,
        headers: &HeaderMap,
        id: String,
        partial: bool,
    ) -> Result<std::path::PathBuf, Box<Response>> {
        let owner = auth::require_user(&self.auth, headers).await?.id;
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
            .route_layer(axum::middleware::map_response(
                super::private_read::prevent_storage,
            ))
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
    Authenticated(user): Authenticated,
    ParsedBody(body): ParsedBody,
) -> Response {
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

async fn list_templates(_: Authenticated) -> Response {
    (
        [(header::CONTENT_TYPE, "application/json")],
        plan_templates::CATALOG_JSON,
    )
        .into_response()
}

async fn instantiate_template(
    State(state): State<PlanRunRoutes>,
    Path(id): Path<String>,
    headers: HeaderMap,
    ParsedBody(body): ParsedBody,
) -> Response {
    let params = match template_parameters(&body) {
        Ok(params) => params,
        Err(message) => return validation_error(message),
    };
    if let Err(error) = auth::require_user(&state.auth, &headers).await {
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

async fn list(State(state): State<PlanRunRoutes>, Authenticated(user): Authenticated) -> Response {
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
    Path(id): Path<String>,
    Authenticated(user): Authenticated,
) -> Response {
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
    Path(id): Path<String>,
    Authenticated(user): Authenticated,
) -> Response {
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
        Err(error) => integration_error(error, "Workflow integration inspection is busy"),
    }
}

fn integration_error(error: IntegrationError, busy: &str) -> Response {
    match error {
        IntegrationError::Unavailable => response(409, json!({"error":CHECKOUT_REQUIRED})),
        IntegrationError::Busy => response(503, json!({"error":busy})),
        IntegrationError::Conflict(message) => response(409, json!({"error":message})),
        IntegrationError::Git => internal_error(),
    }
}

// Both an omitted body and an empty object use the operation's serde defaults.
fn integration_options<T: serde::de::DeserializeOwned>(raw: Value) -> serde_json::Result<T> {
    serde_json::from_value(if raw.is_null() { json!({}) } else { raw })
}

#[derive(Deserialize)]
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

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CleanupBody {
    #[serde(default)]
    delete_merged_branches: bool,
}

async fn apply(
    State(state): State<PlanRunRoutes>,
    Path(id): Path<String>,
    headers: HeaderMap,
    ParsedBody(raw): ParsedBody,
) -> Response {
    let Ok(body) = integration_options::<ApplyBody>(raw) else {
        return validation_error("Invalid apply options");
    };
    let path = match state
        .finished_checkout(&headers, id.clone(), body.allow_partial)
        .await
    {
        Ok(path) => path,
        Err(response) => return *response,
    };
    match state.integration.apply(&id, &path, body.cleanup).await {
        Ok(applied) => response(200, json!({"applied": applied})),
        Err(error) => integration_error(error, MUTATION_BUSY),
    }
}

async fn cleanup(
    State(state): State<PlanRunRoutes>,
    Path(id): Path<String>,
    headers: HeaderMap,
    ParsedBody(raw): ParsedBody,
) -> Response {
    let Ok(body) = integration_options::<CleanupBody>(raw) else {
        return validation_error("Invalid cleanup options");
    };
    let repo = match state.finished_checkout(&headers, id.clone(), true).await {
        Ok(path) => path,
        Err(response) => return *response,
    };
    match state
        .integration
        .cleanup(&id, &repo, body.delete_merged_branches)
        .await
    {
        Ok(cleanup) => response(200, json!({"cleanup": cleanup})),
        Err(error) => integration_error(error, MUTATION_BUSY),
    }
}

async fn attempts(
    State(state): State<PlanRunRoutes>,
    Path((run, task)): Path<(String, String)>,
    Authenticated(user): Authenticated,
) -> Response {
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
    Path(id): Path<String>,
    Authenticated(user): Authenticated,
) -> Response {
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

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{body::Body, http::Request};
    use tower::ServiceExt;

    #[test]
    fn omitted_integration_options_use_the_same_defaults_as_an_empty_object() {
        for raw in [Value::Null, json!({})] {
            let apply = integration_options::<ApplyBody>(raw.clone()).unwrap();
            let cleanup = integration_options::<CleanupBody>(raw).unwrap();
            assert!(apply.cleanup && !apply.allow_partial);
            assert!(!cleanup.delete_merged_branches);
        }
    }

    #[tokio::test]
    async fn plan_routes_keep_validation_and_login_in_order() {
        let (auth, token) = auth::route_auth("plan-owner");
        let routes = PlanRunRoutes {
            auth: auth.clone(),
            worker: None,
            events: std::sync::Arc::new(|_, _, _| panic!("no run should change")),
            integration: PlanIntegration::new("unused".into(), std::path::Path::new("unused")),
            consent: None,
        }
        .router();
        let post = async |url: &str, body: &'static str, signed_in: bool| {
            let mut request = Request::post(url).header(header::CONTENT_TYPE, "application/json");
            if signed_in {
                request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
            }
            let request = request.body(Body::from(body)).unwrap();
            routes.clone().oneshot(request).await.unwrap().status()
        };
        let create = "/api/plans/missing/runs";
        assert_eq!(post(create, "{", false).await, 401);
        assert_eq!(post(create, "{", true).await, 400);
        for action in ["apply", "cleanup"] {
            let url = format!("/api/plan-runs/missing/{action}");
            assert_eq!(post(&url, r#"{"wrong":true}"#, false).await, 400);
            assert_eq!(post(&url, "{}", false).await, 401);
            assert_eq!(post(&url, "{}", true).await, 404);
        }
        auth.shutdown().await.unwrap();
    }
}
