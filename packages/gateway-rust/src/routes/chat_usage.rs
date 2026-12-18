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
    let mut period = None;
    let mut provider = None;
    let mut model = None;
    let mut end = None;
    let mut duplicate_filter = false;
    for (name, value) in
        url::form_urlencoded::parse(query.as_deref().unwrap_or_default().as_bytes())
    {
        let slot = match name.as_ref() {
            "period" => &mut period,
            "provider" => &mut provider,
            "model" => &mut model,
            "end" => &mut end,
            _ => continue,
        };
        if slot.replace(value.into_owned()).is_some() {
            if name == "period" {
                return response(400, json!({"error":"INVALID_PERIOD"}));
            }
            duplicate_filter = true;
        }
    }
    let period = match period.as_deref() {
        Some("week") => Period::Week,
        None | Some("month") => Period::Month,
        Some("quarter") => Period::Quarter,
        Some("year") => Period::Year,
        _ => return response(400, json!({"error":"INVALID_PERIOD"})),
    };
    if duplicate_filter {
        return response(400, json!({"error":"INVALID_FILTER"}));
    }
    let mut now = chrono::Utc::now();
    if let Some(end) = end {
        let Some(date) = end
            .parse::<chrono::NaiveDate>()
            .ok()
            .filter(|date| end.len() == 10 && date.to_string() == end && *date <= now.date_naive())
        else {
            return response(400, json!({"error":"INVALID_END_DATE"}));
        };
        now = now.min(date.and_hms_milli_opt(23, 59, 59, 999).unwrap().and_utc());
    }
    // Refresh one bounded batch first so recently seeded replies are visible;
    // the periodic sweep continues draining larger backlogs.
    match auth
        .worker()
        .run_mut(move |db| {
            chat_usage_history::refresh_batch(db)?;
            chat_usage_history::load(db, &user.id, period, now, provider, model)
        })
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
