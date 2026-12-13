//! Provider account and backend quota aggregation, preserving source order.
use serde_json::{Map, Value, json};
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|n| n != 0.0),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}
fn error(output: &mut Map<String, Value>, errors: &Value, account: &str) {
    if let Some(value) = errors.get(account) {
        output.insert("error".into(), value.clone());
    } else if account == "__proto__" {
        output.insert("error".into(), json!({}));
    } else if ![
        "constructor",
        "toString",
        "toLocaleString",
        "valueOf",
        "hasOwnProperty",
        "isPrototypeOf",
        "propertyIsEnumerable",
        "__defineGetter__",
        "__defineSetter__",
        "__lookupGetter__",
        "__lookupSetter__",
    ]
    .contains(&account)
    {
        output.insert("error".into(), Value::Null);
    }
}
fn provider_label(provider: &str, labels: &Value) -> String {
    let known = match provider {
        "claude-code" => Some("Claude Code"),
        "codex" => Some("Codex"),
        "antigravity-acp" => Some("Google Antigravity"),
        "muse" | "muse-code" => Some("Muse Code"),
        _ => None,
    };
    if let Some(label) = known.or_else(|| labels[provider].as_str()) {
        return label.to_owned();
    }

    let cleaned = if provider
        .as_bytes()
        .last_chunk::<4>()
        .is_some_and(|suffix| suffix.eq_ignore_ascii_case(b"-acp"))
    {
        &provider[..provider.len() - 4]
    } else {
        provider
    };
    let label = cleaned
        .split(['-', '_'])
        .filter(|word| !word.is_empty())
        .map(|word| {
            let mut chars = word.chars();
            let first = chars.next().expect("nonempty word");
            // The reference capitalizes one UTF-16 code unit.
            let mut capitalized = if first.len_utf16() == 1 {
                first.to_uppercase().collect::<String>()
            } else {
                first.to_string()
            };
            capitalized.push_str(chars.as_str());
            capitalized
        })
        .collect::<Vec<_>>()
        .join(" ");
    if label.is_empty() {
        provider.to_owned()
    } else {
        label
    }
}

/// Inputs follow UsageAccount/ProviderUsageSnapshot declarations. Quota objects
/// retain all provider fields; no quota or account label normalization is applied.
pub fn summarize_provider_usage(
    accounts: &[Value],
    quotas: &[Value],
    options: &Value,
    now: &str,
) -> Value {
    let mut profiles = vec![];
    for account in accounts {
        let mut account_quotas: Vec<_> = quotas
            .iter()
            .filter(|q| q["accountId"] == account["id"])
            .cloned()
            .collect();
        let provider = account["providerType"].as_str().unwrap_or("");
        let mut planned_quotas = account_quotas.iter().filter(|q| truthy(&q["planType"]));
        let plan = if provider == "codex" {
            // Legacy stores may contain windows for more than one plan.
            planned_quotas.reduce(|latest, candidate| {
                match (
                    candidate["updatedAt"].as_str(),
                    latest["updatedAt"].as_str(),
                ) {
                    (Some(candidate_at), Some(latest_at)) if candidate_at > latest_at => candidate,
                    _ => latest,
                }
            })
        } else {
            planned_quotas.next()
        }
        .map(|quota| quota["planType"].clone())
        .unwrap_or(Value::Null);
        if provider == "codex" && truthy(&plan) {
            account_quotas.retain(|quota| !truthy(&quota["planType"]) || quota["planType"] == plan);
        }
        let node_id = account["nodeId"].as_str().unwrap_or("");
        let (location, node_name) = if node_id == "gateway" {
            ("Gateway profile", "Gateway")
        } else {
            (
                "Remote profile",
                options["nodeNames"][node_id].as_str().unwrap_or(node_id),
            )
        };
        let label = if account_quotas
            .iter()
            .any(|q| q["providerType"] == "opencode-go")
        {
            "OpenCode Go".to_owned()
        } else {
            provider_label(provider, &options["providerTypeLabels"])
        };
        let usage_supported = options["usageSupportedTypes"]
            .as_array()
            .is_some_and(|types| types.iter().any(|entry| entry == provider));
        let mut output = json!({
            "id": account["id"],
            "providerType": provider,
            "providerLabel": label,
            "profileLabel": account["label"],
            "locationLabel": location,
            "nodeId": node_id,
            "nodeName": node_name,
            "planType": plan,
            "iconUrl": options["providerTypeIcons"][provider],
            "usageSupported": usage_supported,
            "quotas": account_quotas,
        })
        .as_object()
        .unwrap()
        .clone();
        error(
            &mut output,
            &options["quotaErrors"],
            account["id"].as_str().unwrap_or(""),
        );
        profiles.push(Value::Object(output));
    }
    for backend in options["jaitBackendProfiles"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let account = backend["quotaAccountId"].as_str().unwrap_or("");
        let provider = backend["providerType"].as_str().unwrap_or("");
        let quotas: Vec<_> = quotas
            .iter()
            .filter(|quota| quota["accountId"].as_str() == Some(account))
            .cloned()
            .collect();
        let mut output = json!({
            "id": backend["id"],
            "providerType": backend["providerType"],
            "providerLabel": backend["providerLabel"],
            "profileLabel": backend["profileLabel"],
            "locationLabel": "Jait backend",
            "nodeId": "gateway",
            "nodeName": "Gateway",
            "accountLabel": backend["accountLabel"],
            "planType": backend["planType"],
            "iconUrl": options["providerTypeIcons"][provider],
            "usageSupported": true,
            "quotas": quotas,
        })
        .as_object()
        .unwrap()
        .clone();
        error(&mut output, &options["quotaErrors"], account);
        profiles.push(Value::Object(output));
    }
    json!({"generatedAt":now,"profiles":profiles})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_antigravity_and_known_provider_labels() {
        let accounts = vec![
            json!({
                "id": "ag-1",
                "providerType": "antigravity-acp",
                "label": "Personal",
                "nodeId": "gateway",
            }),
            json!({
                "id": "cc-1",
                "providerType": "claude-code",
                "label": "Work",
                "nodeId": "gateway",
            }),
            json!({
                "id": "cx-1",
                "providerType": "codex",
                "label": "Plus",
                "nodeId": "remote-node",
            }),
            json!({
                "id": "oc-1",
                "providerType": "opencode",
                "label": "Go",
                "nodeId": "gateway",
            }),
            json!({
                "id": "custom-1",
                "providerType": "custom-acp",
                "label": "Custom",
                "nodeId": "gateway",
            }),
        ];
        let quotas = vec![
            json!({
                "accountId": "ag-1",
                "providerType": "antigravity-acp",
                "planType": "pro",
            }),
            json!({
                "accountId": "oc-1",
                "providerType": "opencode-go",
                "planType": "go",
            }),
        ];
        let summary = summarize_provider_usage(
            &accounts,
            &quotas,
            &json!({ "quotaErrors": {} }),
            "2026-12-02T17:00:00Z",
        );
        let profiles = summary["profiles"].as_array().expect("profiles array");
        assert_eq!(profiles.len(), 5);
        assert_eq!(profiles[0]["providerLabel"], "Google Antigravity");
        assert_eq!(profiles[0]["planType"], "pro");
        assert_eq!(profiles[0]["locationLabel"], "Gateway profile");
        assert_eq!(profiles[1]["providerLabel"], "Claude Code");
        assert_eq!(profiles[2]["providerLabel"], "Codex");
        assert_eq!(profiles[2]["locationLabel"], "Remote profile");
        assert_eq!(profiles[3]["providerLabel"], "OpenCode Go");
        assert_eq!(profiles[4]["providerLabel"], "Custom");
    }
}
