use super::auth::{self, AuthState, response};
use crate::{
    db::worker::DatabaseError,
    services::chat_usage_history::{self, Period, Range},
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
    let mut start = None;
    let mut all = None;
    let mut end = None;
    let mut duplicate_filter = false;
    for (name, value) in
        url::form_urlencoded::parse(query.as_deref().unwrap_or_default().as_bytes())
    {
        let slot = match name.as_ref() {
            "period" => &mut period,
            "provider" => &mut provider,
            "model" => &mut model,
            "start" => &mut start,
            "all" => &mut all,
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
    let since = match start.as_deref() {
        Some(value) => match boundary(value, false) {
            Some(date) => Some(date),
            None => return response(400, json!({"error":"INVALID_START_DATE"})),
        },
        None => None,
    };
    if let Some(value) = &end {
        let Some(date) = boundary(value, true).filter(|date| {
            *date <= now || (value.len() == 10 && date.date_naive() == now.date_naive())
        }) else {
            return response(400, json!({"error":"INVALID_END_DATE"}));
        };
        now = now.min(date);
    }
    let range = match all.as_deref() {
        Some("true" | "1") if since.is_none() && end.is_none() => Range::All,
        None | Some("false" | "0") if since.is_none_or(|date| date <= now) => {
            since.map_or(Range::Preset, Range::From)
        }
        _ => return response(400, json!({"error":"INVALID_RANGE"})),
    };
    // Refresh one bounded batch first so recently seeded replies are visible;
    // the periodic sweep continues draining larger backlogs.
    match auth
        .worker()
        .run_mut(move |db| {
            chat_usage_history::refresh_batch(db)?;
            chat_usage_history::load(db, &user.id, period, now, range, provider, model)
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

fn boundary(value: &str, end: bool) -> Option<chrono::DateTime<chrono::Utc>> {
    if value.len() == 10 {
        let date = value.parse::<chrono::NaiveDate>().ok()?;
        if date.to_string() != value {
            return None;
        }
        return Some(
            if end {
                date.and_hms_milli_opt(23, 59, 59, 999)?
            } else {
                date.and_hms_opt(0, 0, 0)?
            }
            .and_utc(),
        );
    }
    let date = chrono::DateTime::parse_from_rfc3339(value).ok()?.to_utc();
    (date.date_naive().to_string().len() == 10).then_some(date)
}

#[test]
fn usage_range_boundaries() {
    assert_eq!(
        boundary("2026-01-03T00:59:59.999+01:00", true),
        boundary("2026-01-02", true)
    );
    assert_eq!(
        boundary("2026-01-02T00:00:00.000Z", false),
        boundary("2026-01-02", false)
    );
    assert!(boundary("2026-02-29", false).is_none());
}
