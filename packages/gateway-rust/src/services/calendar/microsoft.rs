//! Microsoft Graph calendar OAuth and event client for Teams calendar authorization.
//! Mirrors `packages/gateway/src/services/calendar/microsoft.ts`.
#[cfg(test)]
mod tests;
use super::{Request, Transport, oauth::CalendarOAuthCredentials};
use crate::time::Clock;
use serde_json::{Map, Value, json};

const AUTHORITY: &str = "https://login.microsoftonline.com/common/oauth2/v2.0";
const SCOPE: &str = "offline_access User.Read Calendars.Read";
const GRAPH: &str = "https://graph.microsoft.com/v1.0/me";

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
    let mut url = url::Url::parse(&format!("{AUTHORITY}/authorize")).expect("constant URL");
    url.query_pairs_mut()
        .append_pair("client_id", client_id)
        .append_pair("redirect_uri", redirect_uri)
        .append_pair("state", state)
        .append_pair("response_type", "code")
        .append_pair("scope", SCOPE)
        .append_pair("code_challenge_method", "S256")
        .append_pair("code_challenge", challenge);
    url.to_string()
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
    transport: &Transport,
    clock: &Clock,
    credentials: &CalendarOAuthCredentials,
    grant: MicrosoftTokenGrant<'_>,
) -> Result<Value, String> {
    let (body, fallback_refresh) = {
        let mut serializer = url::form_urlencoded::Serializer::new(String::new());
        serializer
            .append_pair("client_id", &credentials.client_id)
            .append_pair("client_secret", &credentials.client_secret)
            .append_pair("scope", SCOPE);
        let fallback_refresh = match grant {
            MicrosoftTokenGrant::AuthorizationCode {
                code,
                redirect_uri,
                code_verifier,
            } => {
                serializer
                    .append_pair("grant_type", "authorization_code")
                    .append_pair("code", code)
                    .append_pair("redirect_uri", redirect_uri)
                    .append_pair("code_verifier", code_verifier);
                None
            }
            MicrosoftTokenGrant::RefreshToken { refresh_token } => {
                serializer
                    .append_pair("grant_type", "refresh_token")
                    .append_pair("refresh_token", refresh_token);
                Some(refresh_token)
            }
        };
        (serializer.finish(), fallback_refresh)
    };
    let mut headers = Map::new();
    headers.insert(
        "Content-Type".into(),
        Value::String("application/x-www-form-urlencoded".into()),
    );
    let response = transport(Request {
        url: format!("{AUTHORITY}/token"),
        method: "POST".into(),
        headers,
        body: Some(body),
    })
    .await?;
    if !(200..300).contains(&response.status) {
        return Err("Microsoft calendar authorization failed. Sign in again in Messenger.".into());
    }
    let data = response
        .data
        .map_err(|_| "Microsoft calendar authorization failed. Sign in again in Messenger.")?;
    let access_token = data["access_token"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("Microsoft did not grant ongoing calendar access.")?;
    let refresh_token = data["refresh_token"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or(fallback_refresh)
        .ok_or("Microsoft did not grant ongoing calendar access.")?;
    let expires_in = data["expires_in"].as_f64().or_else(|| {
        data["expires_in"]
            .as_str()
            .and_then(|seconds| crate::text::js_trim(seconds).parse::<f64>().ok())
    });
    let expires_at = expires_in
        .map(|seconds| (clock)() as f64 + seconds * 1000.0)
        .filter(|expires_at| expires_at.is_finite());
    Ok(json!({
        "accessToken": access_token,
        "refreshToken": refresh_token,
        "expiresAt": expires_at,
    }))
}

async fn graph_get(transport: &Transport, url: &str, token: &str) -> Result<Value, String> {
    let allowed = ["", "/calendar", "/calendarView"]
        .iter()
        .any(|path| url.starts_with(&format!("{GRAPH}{path}?")));
    if !allowed || url.len() > 16_384 || url.contains('#') || url.chars().any(char::is_control) {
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
    let response = transport(Request {
        url: url.into(),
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

pub async fn microsoft_email(transport: &Transport, token: &str) -> Result<String, String> {
    let profile = graph_get(
        transport,
        &format!("{GRAPH}?$select=mail,userPrincipalName"),
        token,
    )
    .await?;
    let email = profile["mail"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            profile["userPrincipalName"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
        })
        .map(|s| s.trim().to_ascii_lowercase())
        .ok_or("Missing Microsoft account email.")?;
    let _ = graph_get(transport, &format!("{GRAPH}/calendar?$select=id"), token).await?;
    Ok(email)
}

fn identity(person: &Value) -> String {
    let addr = &person["emailAddress"];
    addr["name"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| addr["address"].as_str().filter(|s| !s.is_empty()))
        .unwrap_or("")
        .to_owned()
}

fn format_ms_date(value: &str, all_day: bool) -> Result<String, String> {
    const INVALID: &str = "Invalid Microsoft calendar event date.";
    if all_day {
        let date = value.get(..10).ok_or(INVALID)?;
        chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").map_err(|_| INVALID)?;
        return Ok(date.to_owned());
    }
    let with_tz = if value.ends_with('Z')
        || value
            .as_bytes()
            .get(value.len().saturating_sub(6))
            .is_some_and(|b| *b == b'+' || *b == b'-')
    {
        value.to_owned()
    } else {
        format!("{value}Z")
    };
    chrono::DateTime::parse_from_rfc3339(&with_tz)
        .map(|dt| {
            dt.with_timezone(&chrono::Utc)
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
        })
        .map_err(|_| INVALID.to_owned())
}

pub async fn microsoft_events(
    transport: &Transport,
    token: &str,
    start_date_time: &str,
    end_date_time: &str,
    limit: usize,
    query: Option<&str>,
) -> Result<Vec<Value>, String> {
    let mut url = url::Url::parse(&format!("{GRAPH}/calendarView")).expect("constant URL");
    url.query_pairs_mut()
        .append_pair("startDateTime", start_date_time)
        .append_pair("endDateTime", end_date_time)
        .append_pair("$orderby", "start/dateTime")
        .append_pair("$top", "250")
        .append_pair(
            "$select",
            "id,subject,bodyPreview,location,start,end,isAllDay,isCancelled,organizer,attendees,webLink",
        );
    if limit == 0 {
        return Ok(Vec::new());
    }
    let mut next_url = Some(url.to_string());
    let mut events = Vec::new();
    let search = query
        .map(crate::text::js_trim)
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase);
    let cal = teams_calendar_info();
    for _ in 0..20 {
        let Some(current_url) = next_url.take() else {
            break;
        };
        if !current_url.starts_with(&format!("{GRAPH}/calendarView?")) {
            return Err("Invalid calendar page.".into());
        }
        let data = graph_get(transport, &current_url, token).await?;
        let items = data["value"]
            .as_array()
            .ok_or("Invalid Microsoft calendar events.")?;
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
            if let Some(ref needle) = search {
                let haystack = format!("{title} {description} {location}").to_lowercase();
                if !haystack.contains(needle) {
                    continue;
                }
            }
            let all_day = item["isAllDay"].as_bool().unwrap_or(false);
            let attendees: Vec<String> = item["attendees"]
                .as_array()
                .map(|arr| arr.iter().map(identity).collect())
                .unwrap_or_default();
            let id = item["id"]
                .as_str()
                .filter(|id| !id.is_empty())
                .ok_or("Invalid Microsoft calendar event id.")?;
            let mut event = json!({
                "id":id,
                "calendarId": cal["id"],
                "calendarName": cal["name"],
                "title": title,
                "description": description,
                "location": location,
                "start": format_ms_date(item["start"]["dateTime"].as_str().unwrap_or(""), all_day)?,
                "end": format_ms_date(item["end"]["dateTime"].as_str().unwrap_or(""), all_day)?,
                "allDay": all_day,
                "status": "confirmed",
                "organizer": identity(&item["organizer"]),
                "attendees": attendees,
            });
            if let Some(link) = item["webLink"].as_str() {
                event["htmlLink"] = json!(link);
            }
            events.push(event);
            if events.len() >= limit {
                return Ok(events);
            }
        }
        next_url = match data.get("@odata.nextLink") {
            None | Some(Value::Null) => None,
            Some(Value::String(cursor)) if !cursor.is_empty() => Some(cursor.clone()),
            _ => return Err("Invalid calendar page.".into()),
        };
    }
    Ok(events)
}
