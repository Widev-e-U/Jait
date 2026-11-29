//! Authenticated inspection and cancellation of plan runs persisted in the gateway database.
use super::auth::{self, AuthState, response};
use crate::services::plan_runs::{AttemptHistory, CancelRun, PlanRunStore};
use axum::{
    Router,
    extract::{Path, State},
    http::HeaderMap,
    response::Response,
    routing::{get, post},
};
use serde_json::json;

#[derive(Clone)]
pub struct PlanRunRoutes {
    pub auth: AuthState,
}

impl PlanRunRoutes {
    pub fn router(self) -> Router {
        Router::new()
            .route("/api/plan-runs", get(list))
            .route("/api/plan-runs/{runId}", get(get_run))
            .route(
                "/api/plan-runs/{runId}/tasks/{taskId}/attempts",
                get(attempts),
            )
            .route("/api/plan-runs/{runId}/cancel", post(cancel))
            .with_state(self)
    }
}

fn internal_error() -> Response {
    response(500, json!({"error":"Internal Server Error"}))
}

async fn list(State(state): State<PlanRunRoutes>, headers: HeaderMap) -> Response {
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    match state
        .auth
        .worker()
        .run(move |db| Ok(PlanRunStore(db).list(&user.id)?))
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
    match state
        .auth
        .worker()
        .run(move |db| Ok(PlanRunStore(db).get(&user.id, &id)?))
        .await
    {
        Ok(Some(run)) => response(200, json!({"run":run})),
        Ok(None) => response(404, json!({"error":"run not found"})),
        Err(_) => internal_error(),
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
    match state
        .auth
        .with_database(move |db| Ok(PlanRunStore(db).cancel(&user.id, &id, &now)?))
        .await
    {
        Ok(CancelRun::Found(run)) => response(200, json!({"run":run})),
        Ok(CancelRun::Missing) => response(404, json!({"error":"run not found"})),
        Ok(CancelRun::Final(status)) => response(
            409,
            json!({"error":format!("run is {status} and cannot be cancelled")}),
        ),
        Err(_) => internal_error(),
    }
}
