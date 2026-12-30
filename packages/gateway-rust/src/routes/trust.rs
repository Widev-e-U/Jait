//! Trust inspection/reset routes retain the server's authenticated origin boundary.
use super::auth::{self, AuthState, response};
use crate::{db::worker::DatabaseError, security::trust_worker::TrustWorker};
use axum::{
    Router,
    extract::{Request, State},
    response::Response,
    routing::{get, post},
};
use serde_json::json;
#[derive(Clone)]
pub struct TrustRoutes {
    pub auth: AuthState,
    pub trust: TrustWorker,
}
impl TrustRoutes {
    pub fn router(self) -> Router {
        Router::new()
            .route("/api/trust/levels", get(handle))
            .route("/api/trust/levels/{action}", get(handle))
            .route("/api/trust/levels/{action}/reset", post(handle))
            .with_state(self)
    }
}
async fn handle(State(state): State<TrustRoutes>, request: Request) -> Response {
    let headers = request.headers().clone();
    if let Err(error) = auth::require_user(&state.auth, &headers).await {
        return *error;
    }
    let method = request.method().clone();
    let path = request.uri().path().to_string();
    if let Err(error) = auth::parse_body_for_method(&method, request.into_body(), &headers).await {
        return *error;
    }
    if path == "/api/trust/levels" {
        return match state.trust.list().await {
            Ok(levels) => private_read(json!({"levels":levels})),
            Err(error) => failure(error),
        };
    }
    let action = path.trim_start_matches("/api/trust/levels/");
    let reset = action.ends_with("/reset");
    let action = if reset {
        action.strip_suffix("/reset").unwrap()
    } else {
        action
    };
    let action = percent_encoding::percent_decode_str(action)
        .decode_utf8_lossy()
        .into_owned();
    match if reset {
        state.trust.reset(action).await
    } else {
        state.trust.get(action).await
    } {
        Ok(level) if reset => response(200, json!(level)),
        Ok(level) => private_read(json!(level)),
        Err(error) => failure(error),
    }
}
fn private_read(body: serde_json::Value) -> Response {
    let mut result = response(200, body);
    result.headers_mut().insert(
        axum::http::header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("private, no-store"),
    );
    result
}
fn failure(error: DatabaseError) -> Response {
    auth::database_failure(&(Box::new(error) as auth::Error))
}
