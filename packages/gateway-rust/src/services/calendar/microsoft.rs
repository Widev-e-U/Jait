//! Microsoft Teams / Outlook Calendar OAuth and Graph client (mirrors `services/calendar/microsoft.ts`).

use super::{Request, Transport, oauth::CalendarOAuthCredentials};
use crate::{
    services::provider_reset_windows::parse_iso,
    text::js_trim,
    time::{Clock, iso},
};
use serde_json::{Map, Value, json};

pub const MICROSOFT_AUTHORITY: &str = "https://login.microsoftonline.com/common/oauth2/v2.0";
pub const MICROSOFT_SCOPE: &str = "offline_access User.Read Calendars.Read";
pub const MICROSOFT_GRAPH: &str = "https://graph.microsoft.com/v1.0/me";

pub fn teams_calendar_info() -> Value {
    json!({
        "id": "primary",
        "name": "Microsoft Teams",
        "description": "",
        "timeZone": "UTC",
        "primary": true,
        "selected": true,
        "accessRole": "reader",
    })
}

pub fn authorize_microsoft(
    client_id: &str,
    redirect_uri: &str,
    state: &str,
    challenge: &str,
) -> String {
    let mut query = url::form_urlencoded::Serializer::new(String::new());
    query
        .append_pair("client_id", client_id)
        .append_pair("redirect_uri", redirect_uri)
        .append_pair("state", state)
        .append_pair("response_type", "code")
        .append_pair("scope", MICROSOFT_SCOPE)
        .append_pair("code_challenge_method", "S256")
        .append_pair("code_challenge", challenge);
    format!("{MICROSOFT_AUTHORITY}/authorize?{}", query.finish())
}

pub enum MicrosoftTokenGrant<'a> {
    AuthorizationCode {
        code: &'a str,
        redirect_uri: &'a str,
        code_verifier: &'a str,
    },
    RefreshToken {
        refresh_token: &'a str,
    },
}

pub async fn microsoft_tokens(
    http: &Transport,
    clock: &Clock,
    credentials: &CalendarOAuthCredentials,
    grant: MicrosoftTokenGrant<'_>,
) -> Result<Value, String> {
    let body = {
        let mut form = url::form_urlencoded::Serializer::new(String::new());
        form.append_pair("client_id", &credentials.client_id)
            .append_pair("client_secret", &credentials.client_secret)
            .append_pair("scope", MICROSOFT_SCOPE);
        match grant {
            MicrosoftTokenGrant::AuthorizationCode {
                code,
                redirect_uri,
                code_verifier,
            } => {
                form.append_pair("grant_type", "authorization_code")
                    .append_pair("code", code)
                    .append_pair("redirect_uri", redirect_uri)
                    .append_pair("code_verifier", code_verifier);
            }
            MicrosoftTokenGrant::RefreshToken { refresh_token } => {
                form.append_pair("grant_type", "refresh_token")
                    .append_pair("refresh_token", refresh_token);
            }
        }
        form.finish()
    };
    let prior_refresh = match grant {
        MicrosoftTokenGrant::AuthorizationCode { .. } => None,
        MicrosoftTokenGrant::RefreshToken { refresh_token } => Some(refresh_token),
    };
    let mut headers = Map::new();
    headers.insert(
        "content-type".into(),
        Value::String("application/x-www-form-urlencoded".into()),
    );
    let response = http(Request {
        url: format!("{MICROSOFT_AUTHORITY}/token"),
        method: "POST".into(),
        headers,
        body: Some(body),
    })
    .await?;
    if !(200..300).contains(&response.status) {
        return Err("Microsoft calendar authorization failed. Sign in again in Messenger.".into());
    }
    let data = response.data?;
    let access_token = data["access_token"].as_str().filter(|s| !s.is_empty());
    let refresh_token = data["refresh_token"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or(prior_refresh);
    let (Some(access_token), Some(refresh_token)) = (access_token, refresh_token) else {
        return Err("Microsoft did not grant ongoing calendar access.".into());
    };
    let expires_in = data["expires_in"].as_f64().unwrap_or(0.0);
    let expires_at = (clock)() as f64 + expires_in * 1000.0;
    Ok(json!({
        "accessToken": access_token,
        "refreshToken": refresh_token,
        "expiresAt": expires_at,
    }))
}

async fn graph_get(http: &Transport, url: &str, token: &str) -> Result<Value, String> {
    if !url.starts_with(&format!("{MICROSOFT_GRAPH}/"))
        && !url.starts_with(&format!("{MICROSOFT_GRAPH}?"))
    {
        return Err("Invalid calendar page.".into());
    }
    let mut headers = Map::new();
    headers.insert(
        "Authorization".into(),
        Value::String(format!("Bearer {token}")),
    );
    headers.insert(
        "Prefer".into(),
        Value::String("outlook.timezone=\"UTC\"".into()),
    );
    let response = http(Request {
        url: url.to_owned(),
        method: "GET".into(),
        headers,
        body: None,
    })
    .await?;
    if !(200..300).contains(&response.status) {
        return Err(format!(
            "Microsoft calendar request failed ({}).",
            response.status
        ));
    }
    response.data
}

pub async fn microsoft_email(http: &Transport, token: &str) -> Result<String, String> {
    let profile = graph_get(
        http,
        &format!("{MICROSOFT_GRAPH}?$select=mail,userPrincipalName"),
        token,
    )
    .await?;
    let raw = profile["mail"]
        .as_str()
        .filter(|s| !js_trim(s).is_empty())
        .or_else(|| {
            profile["userPrincipalName"]
                .as_str()
                .filter(|s| !js_trim(s).is_empty())
        })
        .ok_or_else(|| "Missing Microsoft account email.".to_owned())?;
    let email = js_trim(raw).to_lowercase();
    if email.is_empty() {
        return Err("Missing Microsoft account email.".into());
    }
    let _ = graph_get(
        http,
        &format!("{MICROSOFT_GRAPH}/calendar?$select=id"),
        token,
    )
    .await?;
    Ok(email)
}

fn person_identity(person: Option<&Value>) -> String {
    let Some(email_address) = person.and_then(|p| p.get("emailAddress")) else {
        return String::new();
    };
    email_address["name"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| email_address["address"].as_str().filter(|s| !s.is_empty()))
        .unwrap_or("")
        .to_owned()
}

fn has_tz_suffix(value: &str) -> bool {
    if value.ends_with('Z') {
        return true;
    }
    let bytes = value.as_bytes();
    bytes.len() >= 6
        && matches!(bytes[bytes.len() - 6], b'+' | b'-')
        && bytes[bytes.len() - 5].is_ascii_digit()
        && bytes[bytes.len() - 4].is_ascii_digit()
        && bytes[bytes.len() - 3] == b':'
        && bytes[bytes.len() - 2].is_ascii_digit()
        && bytes[bytes.len() - 1].is_ascii_digit()
}

fn format_ms_date(value: &str, all_day: bool) -> Result<String, String> {
    if all_day {
        return Ok(value.chars().take(10).collect());
    }
    let normalized = if has_tz_suffix(value) {
        value.to_owned()
    } else {
        format!("{value}Z")
    };
    let ms = parse_iso(&normalized).ok_or_else(|| format!("Invalid date: {value}"))?;
    iso(ms)
}

pub async fn microsoft_events(
    http: &Transport,
    token: &str,
    start_date_time: &str,
    end_date_time: &str,
    limit: usize,
    query: Option<&str>,
) -> Result<Vec<Value>, String> {
    let first_query = {
        let mut params = url::form_urlencoded::Serializer::new(String::new());
        params
            .append_pair("startDateTime", start_date_time)
            .append_pair("endDateTime", end_date_time)
            .append_pair("$orderby", "start/dateTime")
            .append_pair("$top", "250")
            .append_pair(
                "$select",
                "id,subject,bodyPreview,location,start,end,isAllDay,isCancelled,organizer,attendees,webLink",
            );
        params.finish()
    };
    let mut next_url = Some(format!("{MICROSOFT_GRAPH}/calendarView?{first_query}"));
    let search = query
        .map(js_trim)
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase);
    let mut events = Vec::new();
    for _ in 0..20 {
        let Some(url) = next_url.take() else {
            break;
        };
        let data = graph_get(http, &url, token).await?;
        let items = data["value"]
            .as_array()
            .ok_or_else(|| "Invalid Microsoft calendar response.".to_owned())?;
        for item in items {
            if item["isCancelled"].as_bool() == Some(true) {
                continue;
            }
            let title = item["subject"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or("(No title)");
            let description = item["bodyPreview"].as_str().unwrap_or("");
            let location = item["location"]["displayName"].as_str().unwrap_or("");
            if let Some(ref needle) = search
                && !format!("{title} {description} {location}")
                    .to_lowercase()
                    .contains(needle)
            {
                continue;
            }
            let all_day = item["isAllDay"].as_bool().unwrap_or(false);
            let start = format_ms_date(item["start"]["dateTime"].as_str().unwrap_or(""), all_day)?;
            let end = format_ms_date(item["end"]["dateTime"].as_str().unwrap_or(""), all_day)?;
            let attendees: Vec<String> = item["attendees"]
                .as_array()
                .map(|list| list.iter().map(|a| person_identity(Some(a))).collect())
                .unwrap_or_default();
            let mut event = json!({
                "id": item["id"].as_str().unwrap_or(""),
                "calendarId": "primary",
                "calendarName": "Microsoft Teams",
                "title": title,
                "description": description,
                "location": location,
                "start": start,
                "end": end,
                "allDay": all_day,
                "status": "confirmed",
                "organizer": person_identity(item.get("organizer")),
                "attendees": attendees,
            });
            if let Some(link) = item["webLink"].as_str() {
                event["htmlLink"] = Value::String(link.to_owned());
            }
            events.push(event);
            if events.len() >= limit {
                return Ok(events);
            }
        }
        next_url = data["@odata.nextLink"].as_str().map(str::to_owned);
    }
    Ok(events)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::calendar::Response;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    #[test]
    fn builds_microsoft_authorize_url_with_pkce_and_calendar_scope() {
        let url = authorize_microsoft(
            "ms-client",
            "https://jait.test/api/email/oauth/callback",
            "teams-calendar.state123",
            "challenge123",
        );
        assert!(url.starts_with("https://login.microsoftonline.com/common/oauth2/v2.0/authorize?"));
        assert!(url.contains("client_id=ms-client"));
        assert!(url.contains("code_challenge_method=S256"));
        assert!(url.contains("code_challenge=challenge123"));
        assert!(url.contains("Calendars.Read"));
    }

    #[tokio::test]
    async fn exchanges_tokens_fetches_email_and_rejects_foreign_next_link() {
        let calls = Arc::new(AtomicUsize::new(0));
        let calls_for_http = calls.clone();
        let http: Transport = Arc::new(move |req| {
            let n = calls_for_http.fetch_add(1, Ordering::AcqRel);
            Box::pin(async move {
                match n {
                    0 => {
                        assert_eq!(req.method, "POST");
                        assert!(req.url.ends_with("/oauth2/v2.0/token"));
                        Ok(Response {
                            status: 200,
                            data: Ok(json!({
                                "access_token": "tok-1",
                                "refresh_token": "ref-1",
                                "expires_in": 3600
                            })),
                        })
                    }
                    1 => Ok(Response {
                        status: 200,
                        data: Ok(json!({"mail": "  Alice@Example.COM "})),
                    }),
                    2 => Ok(Response {
                        status: 200,
                        data: Ok(json!({"id": "cal-1"})),
                    }),
                    3 => Ok(Response {
                        status: 200,
                        data: Ok(json!({
                            "value": [
                                {
                                    "id": "e1",
                                    "subject": "Cancelled Sync",
                                    "isCancelled": true,
                                    "isAllDay": false,
                                    "start": {"dateTime": "2026-01-01T10:00:00"},
                                    "end": {"dateTime": "2026-01-01T11:00:00"}
                                },
                                {
                                    "id": "e2",
                                    "subject": "Standup",
                                    "bodyPreview": "Daily check-in",
                                    "location": {"displayName": "Teams"},
                                    "isCancelled": false,
                                    "isAllDay": false,
                                    "start": {"dateTime": "2026-01-01T10:00:00"},
                                    "end": {"dateTime": "2026-01-01T10:30:00"},
                                    "organizer": {"emailAddress": {"name": "Alice"}},
                                    "attendees": [{"emailAddress": {"address": "bob@example.com"}}],
                                    "webLink": "https://teams.microsoft.com/e2"
                                }
                            ],
                            "@odata.nextLink": "https://evil.example/steal-token"
                        })),
                    }),
                    _ => unreachable!("unexpected call {n}"),
                }
            })
        });
        let clock: Clock = Arc::new(|| 1_700_000_000_000);
        let creds = CalendarOAuthCredentials {
            client_id: "cid".into(),
            client_secret: "csec".into(),
        };
        let tokens = microsoft_tokens(
            &http,
            &clock,
            &creds,
            MicrosoftTokenGrant::AuthorizationCode {
                code: "code-1",
                redirect_uri: "https://jait.test/api/email/oauth/callback",
                code_verifier: "ver-1",
            },
        )
        .await
        .unwrap();
        assert_eq!(tokens["accessToken"], "tok-1");
        assert_eq!(tokens["refreshToken"], "ref-1");

        let email = microsoft_email(&http, "tok-1").await.unwrap();
        assert_eq!(email, "alice@example.com");

        // Foreign @odata.nextLink must fail closed with Invalid calendar page.
        let err = microsoft_events(
            &http,
            "tok-1",
            "2026-01-01T00:00:00Z",
            "2026-01-02T00:00:00Z",
            10,
            None,
        )
        .await
        .unwrap_err();
        assert_eq!(err, "Invalid calendar page.");
    }
}
