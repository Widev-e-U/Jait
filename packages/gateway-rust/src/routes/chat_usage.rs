use super::auth::{self, AuthState, response};
use crate::{
    db::worker::DatabaseError,
    services::chat_usage_history::{self, Period},
};
use axum::{
    Router,
    extract::{RawQuery, State},
    http::{HeaderMap, HeaderValue, header},
    response::Response,
    routing::get,
};
use serde_json::json;

pub(crate) fn router(auth: AuthState) -> Router {
    Router::new()
        .route("/api/chat/usage", get(history))
        .with_state(auth)
}

async fn history(
    State(auth): State<AuthState>,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
) -> Response {
    let user = match auth::require_user(&auth, &headers).await {
        Ok(user) => user,
        Err(error) => return *error,
    };
    let mut periods = url::form_urlencoded::parse(query.as_deref().unwrap_or_default().as_bytes())
        .filter_map(|(name, value)| (name == "period").then_some(value));
    let period = match (periods.next().as_deref(), periods.next()) {
        (None | Some("month"), None) => Period::Month,
        (Some("year"), None) => Period::Year,
        _ => return response(400, json!({"error":"INVALID_PERIOD"})),
    };
    let now = chrono::Utc::now();
    match auth
        .worker()
        .run(move |db| chat_usage_history::load(db, &user.id, period, now))
        .await
    {
        Ok(history) => {
            let mut result = response(200, json!(history));
            result.headers_mut().insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static("private, no-store"),
            );
            result
        }
        Err(DatabaseError::Closed | DatabaseError::WorkerUnavailable) => {
            response(503, json!({"error":"DATABASE_UNAVAILABLE"}))
        }
        Err(_) => response(500, json!({"error":"Internal Server Error"})),
    }
}
