//! Calendar providers use fixed HTTPS endpoints. A local test origin can replace
//! their network destination, but never changes which provider URLs are valid.
use super::{Request, Response, Transport};
use crate::services::provider_http::{bounded, client, loopback_base};
use reqwest::{Method, Url};
use std::sync::Arc;
use tokio::sync::Semaphore;

const DENIED: &str = "Calendar HTTP destination is not authorized.";
const TOO_LARGE: &str = "Calendar response is too large.";
const MAX_BYTES: usize = 16 * 1024 * 1024;

fn endpoint(method: &Method, url: &Url) -> bool {
    if url.scheme() != "https"
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return false;
    }
    match (url.host_str(), url.path()) {
        (Some("login.microsoftonline.com"), "/common/oauth2/v2.0/token")
        | (Some("oauth2.googleapis.com"), "/token") => {
            method == Method::POST && url.query().is_none()
        }
        (
            Some("graph.microsoft.com"),
            "/v1.0/me" | "/v1.0/me/calendar" | "/v1.0/me/calendarView",
        )
        | (
            Some("www.googleapis.com"),
            "/oauth2/v2/userinfo" | "/calendar/v3/users/me/calendarList",
        ) => method == Method::GET,
        (Some("www.googleapis.com"), path) => {
            method == Method::GET
                && path
                    .strip_prefix("/calendar/v3/calendars/")
                    .and_then(|s| s.strip_suffix("/events"))
                    .is_some_and(|id| !id.is_empty() && !id.contains('/'))
        }
        _ => false,
    }
}

fn local_read(request: &Request, url: &Url) -> bool {
    request.method == "GET"
        && request.headers.is_empty()
        && request.body.is_none()
        && url.scheme() == "http"
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
        && matches!(url.host_str(), Some("127.0.0.1" | "[::1]"))
}

pub fn native_transport() -> Result<Transport, String> {
    transport(None)
}

pub(crate) fn configured_transport() -> Result<Transport, String> {
    match std::env::var("JAIT_CALENDAR_API_BASE") {
        Ok(raw) if !raw.trim().is_empty() => {
            transport(Some(loopback_base(&raw, "JAIT_CALENDAR_API_BASE")?))
        }
        _ => native_transport(),
    }
}

fn transport(base: Option<String>) -> Result<Transport, String> {
    let http = client()?;
    let capacity = Arc::new(Semaphore::new(8));
    Ok(Arc::new(move |request| {
        let capacity = capacity.clone();
        let http = http.clone();
        let base = base.clone();
        Box::pin(async move {
            let _slot = capacity
                .try_acquire_owned()
                .map_err(|_| "Calendar HTTP capacity exhausted.")?;
            if request.url.len() > 16384
                || request.url.chars().any(|c| c.is_control() || c == '\\')
                || request.body.as_ref().is_some_and(|s| s.len() > 128 * 1024)
            {
                return Err(DENIED.into());
            }
            let url = Url::parse(&request.url).map_err(|_| DENIED)?;
            let method = Method::from_bytes(request.method.as_bytes()).map_err(|_| DENIED)?;
            // Anonymous loopback health reads may follow same-origin locations.
            // Provider requests and test requests with credentials never redirect.
            let local = base.is_none() && local_read(&request, &url);
            if !local && !endpoint(&method, &url) {
                return Err(DENIED.into());
            }
            let target = if let Some(base) = base {
                let mut target = Url::parse(&format!(
                    "{base}/{}{}",
                    url.host_str().ok_or(DENIED)?,
                    url.path()
                ))
                .map_err(|_| DENIED)?;
                target.set_query(url.query());
                target
            } else {
                url.clone()
            };
            let mut query = http.request(method.clone(), target);
            for (key, value) in &request.headers {
                if !matches!(
                    key.to_ascii_lowercase().as_str(),
                    "authorization" | "prefer" | "content-type"
                ) {
                    return Err(DENIED.into());
                }
                query = query.header(key, value.as_str().ok_or("Invalid calendar header.")?);
            }
            if let Some(body) = request.body.as_ref() {
                if method != Method::POST {
                    return Err(DENIED.into());
                }
                query = query.body(body.clone());
            }
            let mut response = query
                .send()
                .await
                .map_err(|_| "Calendar HTTP request failed.")?;
            if local {
                for _ in 0..4 {
                    if !response.status().is_redirection() {
                        break;
                    }
                    let location = response
                        .headers()
                        .get(reqwest::header::LOCATION)
                        .and_then(|v| v.to_str().ok())
                        .ok_or(DENIED)?;
                    let next = response.url().join(location).map_err(|_| DENIED)?;
                    if next.origin() != url.origin() || !local_read(&request, &next) {
                        return Err(DENIED.into());
                    }
                    response = http
                        .get(next)
                        .send()
                        .await
                        .map_err(|_| "Calendar HTTP request failed.")?;
                }
            }
            if response.status().is_redirection() {
                return Err(DENIED.into());
            }
            let status = response.status().as_u16();
            let bytes = bounded(response, MAX_BYTES).await.map_err(|e| match e {
                crate::services::provider_http::ReadError::TooLarge => TOO_LARGE,
                crate::services::provider_http::ReadError::Read => "Calendar response read failed.",
            })?;
            let data = serde_json::from_slice(&bytes)
                .map_err(|_| "Invalid calendar provider JSON.".to_owned());
            Ok(Response { status, data })
        })
    }))
}
