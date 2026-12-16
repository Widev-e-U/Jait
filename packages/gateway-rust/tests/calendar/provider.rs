//! Google calendar authorization through the real routes with an isolated provider.
use super::Gateway;
use axum::{
    Json, Router,
    extract::State,
    http::{HeaderMap, Method, StatusCode, Uri},
    response::{IntoResponse, Response},
    routing::any,
};
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use std::time::Duration;

#[derive(Default, Clone)]
struct Mock {
    exchanges: Arc<AtomicUsize>,
    refreshes: Arc<AtomicUsize>,
    unexpected: Arc<AtomicUsize>,
    events: Arc<AtomicUsize>,
    active: Arc<AtomicUsize>,
    peak: Arc<AtomicUsize>,
    redirect: Arc<AtomicUsize>,
}
async fn provider(
    State(mock): State<Mock>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: String,
) -> Response {
    let path = uri.path();
    if path == "/oauth2.googleapis.com/token" && method == Method::POST {
        assert!(!headers.contains_key("authorization"));
        let args: std::collections::HashMap<_, _> = url::form_urlencoded::parse(body.as_bytes())
            .into_owned()
            .collect();
        return match args["grant_type"].as_str() {
            "authorization_code" => {
                assert_eq!(args["code"], "fixture");
                assert!(args.contains_key("code_verifier"));
                mock.exchanges.fetch_add(1, Ordering::SeqCst);
                Json(json!({"access_token":"initial","refresh_token":"rotating","expires_in":2}))
                    .into_response()
            }
            "refresh_token" => {
                assert_eq!(args["refresh_token"], "rotating");
                mock.refreshes.fetch_add(1, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(100)).await;
                Json(json!({"access_token":"refreshed","expires_in":3600})).into_response()
            }
            _ => StatusCode::BAD_REQUEST.into_response(),
        };
    }
    let bearer = headers.get("authorization").and_then(|v| v.to_str().ok());
    if method == Method::GET
        && path == "/www.googleapis.com/oauth2/v2/userinfo"
        && bearer == Some("Bearer initial")
    {
        return Json(json!({"email":"owner@example.test"})).into_response();
    }
    if method == Method::GET && bearer == Some("Bearer refreshed") {
        if path == "/www.googleapis.com/calendar/v3/users/me/calendarList" {
            if mock.redirect.load(Ordering::SeqCst) > 0 {
                return (
                    StatusCode::TEMPORARY_REDIRECT,
                    [("location", "/unexpected")],
                )
                    .into_response();
            }
            let items = (0..12)
                .map(|i| json!({"id":format!("source-{i}"),"summary":format!("Source {i}")}))
                .collect::<Vec<_>>();
            return Json(json!({"items":items})).into_response();
        }
        if let Some(id) = path
            .strip_prefix("/www.googleapis.com/calendar/v3/calendars/")
            .and_then(|p| p.strip_suffix("/events"))
        {
            let count = mock.active.fetch_add(1, Ordering::SeqCst) + 1;
            mock.peak.fetch_max(count, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(15)).await;
            mock.active.fetch_sub(1, Ordering::SeqCst);
            mock.events.fetch_add(1, Ordering::SeqCst);
            return Json(json!({"items":[{"id":id,"summary":id,"start":{"dateTime":"2028-07-07T10:00:00Z"},"end":{"dateTime":"2028-07-07T11:00:00Z"}}]})).into_response();
        }
    }
    mock.unexpected.fetch_add(1, Ordering::SeqCst);
    StatusCode::NOT_FOUND.into_response()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn calendar_provider_reuses_one_refresh_orders_parallel_reads_and_stops_redirects() {
    let mock = Mock::default();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let app = Router::new()
        .route("/{*path}", any(provider))
        .with_state(mock.clone());
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    let gateway = Gateway::with_provider(&base);
    let http = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(18))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}/api/{path}", gateway.base);
    let auth = http
        .post(url("auth/register"))
        .json(&json!({"username":"calendar-owner","password":"calendar-pass-132"}))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let token = auth["access_token"].as_str().unwrap();
    let get = |path: &str| http.get(url(path)).bearer_auth(token);
    let status = http
        .post(url("calendar/config/google"))
        .bearer_auth(token)
        .json(&json!({"clientId":"local-test","clientSecret":"fixture-app"}))
        .send()
        .await
        .unwrap();
    assert!(status.status().is_success());
    for deny in [true, false] {
        let flow = get("calendar/connect/google")
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        let start = url::Url::parse(flow["authUrl"].as_str().unwrap()).unwrap();
        let state = start
            .query_pairs()
            .find(|p| p.0 == "state")
            .unwrap()
            .1
            .to_string();
        let callback = |key: &str, value: &str| {
            let mut target = url::Url::parse(&url("calendar/oauth/callback")).unwrap();
            target
                .query_pairs_mut()
                .append_pair("state", &state)
                .append_pair(key, value);
            target
        };
        if deny {
            let denied = http
                .get(callback("error", "access_denied"))
                .send()
                .await
                .unwrap();
            assert!(denied.text().await.unwrap().contains("Connection failed"));
        }
        for i in 0..2 {
            let body = http
                .get(callback("code", "fixture"))
                .send()
                .await
                .unwrap()
                .text()
                .await
                .unwrap();
            assert_eq!(body.contains("Calendar connected"), !deny && i == 0);
            assert!(!body.contains("rotating"));
            assert!(!body.contains("fixture-app"));
        }
        assert_eq!(mock.exchanges.load(Ordering::SeqCst), usize::from(!deny));
    }
    let (a, b) = tokio::join!(
        get("calendar/calendars").send(),
        get("calendar/calendars").send()
    );
    for response in [a, b] {
        let body = response.unwrap().json::<Value>().await.unwrap();
        assert_eq!(body["account"]["email"], "owner@example.test", "{body}");
        assert_eq!(body["calendars"].as_array().unwrap().len(), 12);
    }
    assert_eq!(mock.refreshes.load(Ordering::SeqCst), 1);
    let events =
        get("calendar/events?timeMin=2028-07-01T00%3A00%3A00Z&timeMax=2028-07-09T00%3A00%3A00Z")
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
    let entries = events["events"]
        .as_array()
        .unwrap_or_else(|| panic!("{events}"));
    assert_eq!(entries.len(), 12);
    for (i, event) in entries.iter().enumerate() {
        assert_eq!(event["id"], format!("source-{i}"));
    }
    assert_eq!(mock.events.load(Ordering::SeqCst), 12);
    assert!((1..=4).contains(&mock.peak.load(Ordering::SeqCst)));
    mock.redirect.store(1, Ordering::SeqCst);
    let failure = get("calendar/calendars").send().await.unwrap();
    assert_eq!(failure.status(), StatusCode::BAD_REQUEST);
    assert!(!failure.text().await.unwrap().contains("refreshed"));
    assert_eq!(mock.unexpected.load(Ordering::SeqCst), 0);
    server.abort();
    let _ = server.await;
}
