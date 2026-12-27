//! Offline comparison for the default API-key header after SDK conversion.
//! No vault access, dispatch, or authority to register tools.
use super::{digest, plain_template, valid_loader};
use serde_json::{Value, json};

pub(super) fn review(
    config: &Value,
    owner: &str,
    mut tool: Value,
    synthetic: &str,
) -> Option<String> {
    let template = &config["callTemplate"];
    let auth = template
        .get("auth_tools")
        .or_else(|| template.get("auth"))?;
    if !valid_loader(config)
        || config["ownerId"].as_str() != Some(owner)
        || config["applyApiKeyToTools"] != true
        || config["vaultVariables"]["JAIT_API_KEY"].as_str().is_none()
        || synthetic.is_empty()
        || auth
            != &json!({"auth_type":"api_key","api_key":"${JAIT_API_KEY}",
                            "var_name":"X-API-Key","location":"header"})
    {
        return None;
    }
    let mut source = template.clone();
    source.as_object_mut()?.remove("auth_tools");
    source.as_object_mut()?.remove("auth");
    if !plain_template(&source, false) {
        return None;
    }

    // Only the description carries an injected value in this comparison.
    let description = tool["description"]
        .as_str()?
        .replace(synthetic, "${JAIT_API_KEY}");
    tool["description"] = json!(description);
    let call = &mut tool["tool_call_template"];
    let mut fields = call.as_object_mut()?.remove("header_fields")?;
    if !plain_template(call, false) {
        return None;
    }
    let headers = fields.as_array_mut()?;
    let sensitive = |name: &str| name.eq_ignore_ascii_case("X-API-Key");
    // Restrict ordinary headers to the reviewed example.
    for field in headers.iter() {
        let name = field.as_str()?;
        if !sensitive(name) && name != "X-Region" {
            return None;
        }
    }
    if !headers.iter().any(|v| v.as_str().is_some_and(sensitive)) {
        return None;
    }
    headers.retain(|v| !v.as_str().is_some_and(sensitive));
    if !headers.is_empty() {
        call["header_fields"] = fields;
    }
    call["auth"] = auth.clone();
    let inputs = &mut tool["inputs"];
    inputs["properties"]
        .as_object_mut()?
        .retain(|k, _| !sensitive(k));
    inputs["required"]
        .as_array_mut()?
        .retain(|v| !v.as_str().is_some_and(sensitive));
    if serde_json::to_string(&tool).ok()?.contains(synthetic) {
        return None;
    }
    digest(&[tool])
}

#[test]
fn utcp_intake_shorthand_review() {
    let fixture: Value =
        serde_json::from_str(include_str!("../../../../tests/fixtures/utcp-header.json")).unwrap();
    let config = &fixture["config"];
    let owner = config["ownerId"].as_str().unwrap();
    for secret in ["synthetic-value-one", "synthetic-value-two"] {
        let mut tool = fixture["tool"].clone();
        tool["description"] = json!(format!("service {secret}"));
        let check = |row: &Value, user: &str| review(row, user, tool.clone(), secret);
        assert_eq!(
            check(config, owner).as_deref(),
            Some(fixture["digest"].as_str().unwrap())
        );
        assert_eq!(check(config, "other"), None);
        let mut invalid = config.clone();
        invalid["vaultVariables"] = json!({});
        assert_eq!(check(&invalid, owner), None);
        let mut invalid = config.clone();
        invalid["callTemplate"]
            .as_object_mut()
            .unwrap()
            .remove("auth_tools");
        assert_eq!(check(&invalid, owner), None);
    }
}
