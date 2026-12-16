//! Expose an allowlist of public options. Never return the API-key map.
use super::{
    Review, ToolResult, failed, refused,
    schema::{CONFIG, CREDENTIALS, INSTANCES},
};
use crate::{
    services::{
        jait_models::{
            JaitBackend, JaitBackendInstanceConfig, normalize_jait_backend_base_url,
            parse_jait_backend_instances,
        },
        users::{UserService, UserSettings, UserSettingsPatch},
    },
    text::js_trim,
};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashSet};

fn safe_url(raw: &str) -> bool {
    let normal = normalize_jait_backend_base_url(raw, None);
    !raw.chars().any(|c| c.is_control() || c == '\\')
        && url::Url::parse(&normal).is_ok_and(|url| {
            matches!(url.scheme(), "http" | "https")
                && url.host_str().is_some()
                && url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none()
        })
}

fn public_value(name: &str, value: Option<&String>) -> Value {
    value
        .filter(|v| !v.is_empty() && (!name.ends_with("_URL") || safe_url(v)))
        .map_or(Value::Null, |v| json!(v))
}
fn backends(keys: &BTreeMap<String, String>) -> Vec<JaitBackendInstanceConfig> {
    parse_jait_backend_instances(keys.get(INSTANCES).map(String::as_str))
}

pub(super) fn public(mut settings: UserSettings) -> Value {
    let keys = std::mem::take(&mut settings.api_keys);
    let mut result = json!(settings);
    let fields = result.as_object_mut().expect("settings object");
    fields.remove("userId");
    fields.remove("apiKeys");
    let config = CONFIG
        .iter()
        .map(|name| ((*name).to_owned(), public_value(name, keys.get(*name))))
        .collect::<Map<_, _>>();
    result["config"] = Value::Object(config);
    result["configuredCredentials"] = Value::Array(
        CREDENTIALS
            .iter()
            .filter(|name| keys.get(**name).is_some_and(|v| !v.is_empty()))
            .map(|name| json!(name))
            .collect(),
    );
    result["backendInstances"] = Value::Array(
        backends(&keys)
            .into_iter()
            .map(|mut backend| {
                let has = backend.api_key.take().is_some_and(|v| !v.is_empty());
                let mut row = json!(backend);
                row["baseUrl"] = public_value("BASE_URL", Some(&backend.base_url));
                row["hasCredential"] = json!(has);
                row
            })
            .collect(),
    );
    result
}

fn replacement(
    input: &Value,
    stored: &[JaitBackendInstanceConfig],
) -> Result<Vec<JaitBackendInstanceConfig>, ToolResult> {
    let invalid = || refused("Check backend IDs, URLs and options.");
    let mut instances: Vec<JaitBackendInstanceConfig> =
        serde_json::from_value(input.clone()).map_err(|_| invalid())?;
    let mut seen = HashSet::new();
    for b in &mut instances {
        if !seen.insert(b.id.clone())
            || b.api_key.is_some()
            || !safe_url(&b.base_url)
            || js_trim(&b.name).is_empty()
            || b.num_ctx
                .is_some_and(|n| b.backend != JaitBackend::Ollama || n < 2048. || n.fract() != 0.)
        {
            return Err(invalid());
        }
        b.base_url = normalize_jait_backend_base_url(&b.base_url, Some(b.backend));
        b.api_key = stored
            .iter()
            .find(|saved| {
                saved.id == b.id && saved.backend == b.backend && saved.base_url == b.base_url
            })
            .and_then(|saved| saved.api_key.clone());
    }
    Ok(instances)
}

fn associated_key(name: &str) -> Option<&'static str> {
    match name {
        "ANTHROPIC_BASE_URL" => Some("ANTHROPIC_API_KEY"),
        "GEMINI_BASE_URL" => Some("GEMINI_API_KEY"),
        "MOONSHOT_BASE_URL" | "KIMI_BASE_URL" => Some("MOONSHOT_API_KEY"),
        "OMNIROUTE_BASE_URL" => Some("OMNIROUTE_API_KEY"),
        "OPENAI_BASE_URL" => Some("OPENAI_API_KEY"),
        "XAI_BASE_URL" => Some("XAI_API_KEY"),
        "SYSTEM_ONE_BASE_URL" => Some("SYSTEM_ONE_API_KEY"),
        "HA_URL" => Some("HA_TOKEN"),
        "ELEVENLABS_STT_URL" => Some("ELEVENLABS_API_KEY"),
        _ => None,
    }
}
fn associated_url(name: &str) -> Option<&'static str> {
    CONFIG
        .iter()
        .copied()
        .find(|key| associated_key(key) == Some(name))
}
fn edited_keys(input: &Value) -> Vec<&str> {
    input["config"]
        .as_object()
        .into_iter()
        .flat_map(|map| map.keys().map(String::as_str))
        .chain(
            ["credential", "clearCredential"]
                .into_iter()
                .filter_map(|k| input[k].as_str()),
        )
        .collect()
}

pub(super) fn review(
    settings: &UserSettings,
    input: &Value,
    allowed: &HashSet<String>,
) -> Result<Review, ToolResult> {
    let keys = &settings.api_keys;
    let mut current = Map::new();
    let mut label = None;
    let mut destination = None;
    let snapshot = public(settings.clone());
    for name in input.as_object().ok_or_else(failed)?.keys() {
        match name.as_str() {
            "backendInstances" | "backendCredential" | "clearBackendCredential" => {
                let stored = backends(keys);
                current.insert(INSTANCES.into(), json!(keys.get(INSTANCES)));
                if name == "backendInstances" {
                    replacement(&input[name], &stored)?;
                } else {
                    let b = stored
                        .iter()
                        .find(|b| input[name] == b.id && safe_url(&b.base_url))
                        .ok_or_else(|| refused("Unknown backend instance or invalid endpoint."))?;
                    destination = Some(b.base_url.clone());
                    if name == "backendCredential" {
                        label = Some(format!("backend {}", b.id));
                    }
                }
            }
            "config" | "credential" | "clearCredential" => {}
            _ => {
                current.insert(name.clone(), snapshot[name].clone());
            }
        }
    }
    for key in edited_keys(input) {
        current.insert(key.to_owned(), json!(keys.get(key)));
        if let Some(raw) = input["config"].get(key)
            && key.ends_with("_URL")
        {
            let next = raw.as_str().map(js_trim).filter(|s| !s.is_empty());
            if next.is_some_and(|url| !safe_url(url)) {
                return Err(refused(
                    "Provide an HTTP(S) URL without credentials, query or fragment.",
                ));
            }
            if let Some(secret) = associated_key(key)
                && keys.get(key).map(String::as_str) != next
                && (keys.get(secret).is_some_and(|s| !s.is_empty())
                    || std::env::var_os(secret).is_some_and(|s| !s.is_empty()))
            {
                return Err(refused(
                    "Changing this endpoint would redirect an existing credential. Review it in Settings.",
                ));
            }
        }
        if input["credential"] == key {
            label = Some(key.to_owned());
            if let Some(field) = associated_url(key) {
                current.insert(field.into(), json!(keys.get(field)));
                if let Some(url) = keys.get(field).filter(|v| !v.is_empty()) {
                    if !safe_url(url) {
                        return Err(refused("Check the saved credential endpoint in Settings."));
                    }
                    destination = Some(url.clone());
                }
            }
        }
    }
    if input["disabledTools"].as_array().is_some_and(|values| {
        values
            .iter()
            .any(|value| value.as_str().is_none_or(|name| !allowed.contains(name)))
    }) {
        return Err(refused(
            "The disabledTools list contains an unknown or locked tool.",
        ));
    }
    Ok(Review::new(&Value::Object(current), label, destination))
}

pub(super) fn apply(
    users: &UserService<'_>,
    settings: UserSettings,
    input: &Value,
    secret: Option<String>,
) -> Result<ToolResult, ToolResult> {
    let mut fields = input.as_object().cloned().ok_or_else(failed)?;
    for name in [
        "config",
        "backendInstances",
        "credential",
        "clearCredential",
        "backendCredential",
        "clearBackendCredential",
    ] {
        fields.remove(name);
    }
    let mut changed: Vec<String> = fields.keys().cloned().collect();
    for name in [
        "selectedModel",
        "chatProvider",
        "projectPickerPath",
        "projectPickerNodeId",
    ] {
        if let Some(text) = fields.get(name).and_then(Value::as_str) {
            let text = js_trim(text);
            fields.insert(
                name.into(),
                if text.is_empty() {
                    Value::Null
                } else {
                    json!(text)
                },
            );
        }
    }
    for name in ["navigationOrder", "disabledTools"] {
        if let Some(list) = fields.get_mut(name).and_then(Value::as_array_mut) {
            let mut seen = HashSet::new();
            list.retain(|item| seen.insert(item.as_str().unwrap_or_default().to_owned()));
        }
    }
    let mut patch: UserSettingsPatch =
        serde_json::from_value(Value::Object(fields)).map_err(|_| failed())?;
    let mut keys = settings.api_keys;
    for key in edited_keys(input) {
        let value = if input["credential"] == key {
            secret.as_deref()
        } else {
            input["config"][key].as_str()
        };
        if let Some(value) = value.map(js_trim).filter(|s| !s.is_empty()) {
            keys.insert(key.into(), value.into());
        } else {
            keys.remove(key);
        }
        changed.push(key.into());
    }
    if input.get("backendInstances").is_some()
        || input.get("backendCredential").is_some()
        || input.get("clearBackendCredential").is_some()
    {
        let mut list = backends(&keys);
        if let Some(rows) = input.get("backendInstances") {
            list = replacement(rows, &list)?;
        } else {
            let id = input
                .get("backendCredential")
                .unwrap_or(&input["clearBackendCredential"]);
            let selected = list.iter_mut().find(|b| *id == b.id).ok_or_else(failed)?;
            selected.api_key = secret;
        }
        keys.insert(
            INSTANCES.into(),
            serde_json::to_string(&list).map_err(|_| failed())?,
        );
        changed.push(INSTANCES.into());
    }
    patch.api_keys = Some(keys);
    users
        .update_settings(&settings.user_id, patch)
        .map_err(|_| failed())?;
    Ok(super::saved(
        "Saved account settings",
        json!({"changed":changed}),
        json!({"href":"/settings","label":"Account settings"}),
    ))
}
