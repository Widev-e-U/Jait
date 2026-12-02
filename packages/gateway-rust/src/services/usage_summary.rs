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
        let account_quotas: Vec<_> = quotas
            .iter()
            .filter(|q| q["accountId"] == account["id"])
            .cloned()
            .collect();
        let provider = account["providerType"].as_str().unwrap_or("");
        let label = if account_quotas
            .iter()
            .any(|q| q["providerType"] == "opencode-go")
        {
            "OpenCode Go"
        } else {
            match provider {
                "claude-code" => "Claude Code",
                "codex" => "Codex",
                "antigravity-acp" => "Google Antigravity",
                other => other,
            }
        };
        let plan = account_quotas
            .iter()
            .find(|q| truthy(&q["planType"]))
            .map(|q| q["planType"].clone())
            .unwrap_or(Value::Null);
        let mut output=json!({"id":account["id"],"providerType":provider,"providerLabel":label,
            "profileLabel":account["label"],"locationLabel":if account["nodeId"]=="gateway" {"Gateway profile"} else {"Remote profile"},
            "planType":plan,"quotas":account_quotas}).as_object().unwrap().clone();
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
        let mut output=json!({"id":backend["id"],"providerType":backend["providerType"],
            "providerLabel":backend["providerLabel"],"profileLabel":backend["profileLabel"],
            "locationLabel":"Jait backend","accountLabel":backend["accountLabel"],
            "planType":backend["planType"],
            "quotas":quotas.iter().filter(|q|q["accountId"].as_str()==Some(account)).cloned().collect::<Vec<_>>()}).as_object().unwrap().clone();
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
        assert_eq!(profiles[4]["providerLabel"], "custom-acp");
    }
}
