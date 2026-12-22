use crate::text::{js_trim, utf16_truncate};
use regex::Regex;
use serde_json::{Value, json};
use std::{collections::HashSet, sync::LazyLock};
use uuid::Uuid;

const TEAMS_LABEL: &str = "Microsoft Teams";
const REAUTH_HINT: &str = "Teams-Sitzung ist abgelaufen. Führe den Reauth-Befehl aus und aktualisiere danach diesen Status.";
const MAX_TENANTS: usize = 200;
const MAX_TENANT_TEXT: usize = 200;

pub(super) fn from_probe(stdout: &[u8]) -> Value {
    match serde_json::from_slice::<Value>(stdout) {
        Ok(probe) if probe.is_object() => normalize(&probe),
        Ok(_) => fallback("unknown", "Bridge probe returned non-object payload."),
        Err(_) => fallback("error", "Bridge probe returned invalid JSON."),
    }
}

pub(super) fn fallback(state: &str, detail: &str) -> Value {
    let mut status = status(TEAMS_LABEL, state);
    status["detail"] = json!(detail);
    status
}

fn status(label: &str, state: &str) -> Value {
    let mut value = json!({
        "platform": "teams",
        "label": label,
        "state": state,
        "checkedAt": super::now_iso(),
    });
    if state != "connected" {
        value["reauth"] = json!({"hint": REAUTH_HINT});
    }
    value
}

fn normalize(probe: &Value) -> Value {
    let label = probe["label"]
        .as_str()
        .map(js_trim)
        .filter(|label| !label.is_empty())
        .unwrap_or(TEAMS_LABEL);
    let mut value = status(label, bridge_state(&probe["state"]));
    copy_status_text(&mut value, probe);
    if let Some(accounts) = probe["accounts"].as_array() {
        value["accounts"] = Value::Array(accounts.iter().filter_map(account).collect());
    }
    value
}

fn bridge_state(value: &Value) -> &'static str {
    match value.as_str() {
        Some("connected") => "connected",
        Some("expired") => "expired",
        Some("error") => "error",
        _ => "unknown",
    }
}

fn copy_status_text(destination: &mut Value, source: &Value) {
    for key in ["detail", "expiresAt"] {
        if let Some(text) = source[key].as_str() {
            destination[key] = json!(text);
        }
    }
}

fn account(entry: &Value) -> Option<Value> {
    let id = entry["id"].as_str().filter(|id| !id.is_empty())?;
    let label = entry["name"].as_str().filter(|name| !name.is_empty());
    let mut value = json!({
        "id": id,
        "name": label.unwrap_or(id),
        "state": bridge_state(&entry["state"]),
    });
    if let Some(email) = [entry["signInEmail"].as_str(), label]
        .into_iter()
        .flatten()
        .find(|email| is_valid_teams_email(email))
    {
        value["signInEmail"] = json!(email);
    }
    copy_status_text(&mut value, entry);
    if let Some(error) = entry["tenantError"].as_str() {
        value["tenantError"] = json!(utf16_truncate(error, MAX_TENANT_TEXT));
    }
    if let Some(tenants) = entry["tenants"].as_array() {
        value["tenants"] = json!(normalize_tenants(tenants));
    }
    Some(value)
}

fn normalize_tenants(tenants: &[Value]) -> Vec<Value> {
    let mut seen = HashSet::new();
    tenants
        .iter()
        .take(MAX_TENANTS)
        .filter_map(|entry| {
            let id = entry["id"].as_str().filter(|id| id.len() == 36)?;
            let id = Uuid::try_parse(id).ok()?.hyphenated().to_string();
            let name = entry["name"].as_str()?;
            let trimmed = js_trim(name);
            if trimmed.is_empty() || name.encode_utf16().count() > MAX_TENANT_TEXT {
                return None;
            }
            if !seen.insert(id.clone()) {
                return None;
            }
            let state = entry.get("state").map(|state| match state.as_str() {
                Some("disconnected") => "disconnected",
                _ => bridge_state(state),
            });
            let connected = state.map_or(entry["connected"] == true, |state| state == "connected");
            let mut tenant = json!({"id": id, "name": trimmed, "connected": connected});
            if let Some(state) = state {
                tenant["state"] = json!(state);
            }
            Some(tenant)
        })
        .collect()
}

pub(super) fn is_valid_teams_email(value: &str) -> bool {
    static EMAIL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^[A-Za-z0-9_'+.-]*[A-Za-z0-9_+-]@(?:[A-Za-z0-9][A-Za-z0-9-]*\.)+[A-Za-z]{2,}$")
            .expect("Teams email regex")
    });
    value.len() <= 254 && !value.starts_with('.') && !value.contains("..") && EMAIL.is_match(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn teams_status_projects_accounts_and_preserves_explicit_tenant_states() {
        let probe = json!({
            "platform": "spoofed", "label": "  Teams Bridge  ", "checkedAt": "stale",
            "state": "unrecognized", "expiresAt": 10, "detail": "probe detail",
            "reauth": {"command": "probe field"}, "otherProperty": "extra",
            "accounts": [
                {},
                {"id":"first","name":"Sam","signInEmail":"sam@example.com","state":"connected",
                 "tenantError":"x".repeat(220), "tenants":[
                    {"id":"AAAAAAAA-AAAA-AAAA-AAAA-AAAAAAAAAAAA", "name":" Expired ", "state":"expired", "connected":true},
                    {"id":"aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa", "name":"Duplicate", "state":"connected"},
                    {"id":"22222222-2222-2222-2222-222222222222", "name":"Unknown", "state":"new", "connected":true},
                    {"id":"33333333-3333-3333-3333-333333333333", "name":"Legacy", "connected":true},
                    {"id":"44444444-4444-4444-4444-444444444444", "name":"Disconnected", "state":"disconnected", "connected":true},
                    {"id":"invalid", "name":"Ignored"}
                 ]},
                {"id":"second","name":"legacy@example.com","signInEmail":"bad@"},
                {"id":"third","signInEmail":"sam_example.com#EXT#@tenant.onmicrosoft.com"}
            ]
        });
        let status = from_probe(probe.to_string().as_bytes());
        assert_eq!(status["platform"], "teams");
        assert_eq!(status["label"], "Teams Bridge");
        assert_eq!(status["state"], "unknown");
        assert_eq!(status["detail"], "probe detail");
        chrono::DateTime::parse_from_rfc3339(status["checkedAt"].as_str().unwrap()).unwrap();
        assert_eq!(status["reauth"], json!({"hint": REAUTH_HINT}));
        assert!(status.get("expiresAt").is_none());
        assert!(status.get("otherProperty").is_none());
        assert_eq!(
            status["accounts"],
            json!([
                {"id":"first", "name":"Sam", "signInEmail":"sam@example.com", "state":"connected",
                 "tenantError":"x".repeat(200), "tenants":[
                    {"id":"aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa", "name":"Expired", "state":"expired", "connected":false},
                    {"id":"22222222-2222-2222-2222-222222222222", "name":"Unknown", "state":"unknown", "connected":false},
                    {"id":"33333333-3333-3333-3333-333333333333", "name":"Legacy", "connected":true},
                    {"id":"44444444-4444-4444-4444-444444444444", "name":"Disconnected", "state":"disconnected", "connected":false}
                 ]},
                {"id":"second", "name":"legacy@example.com", "signInEmail":"legacy@example.com", "state":"unknown"},
                {"id":"third", "name":"third", "state":"unknown"}
            ])
        );
    }

    #[test]
    fn teams_status_falls_back_on_unsuitable_probe_output() {
        assert_eq!(from_probe(b"[]")["state"], "unknown");
        assert_eq!(from_probe(b"invalid")["state"], "error");
        let connected = from_probe(br#"{"label":" ","state":"connected","accounts":[]}"#);
        assert_eq!(connected["label"], TEAMS_LABEL);
        assert_eq!(connected["accounts"], json!([]));
        assert!(connected.get("reauth").is_none());
    }
}
