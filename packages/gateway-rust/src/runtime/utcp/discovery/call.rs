//! Pre-open checks only. Opening a manual does not grant consent to run a tool.
use super::Discovery;
use serde_json::{Value, json};

struct Caller<'a> {
    user_id: Option<&'a str>,
    mcp: bool,
    settings_access: bool,
}

fn open_for_review<T>(
    slot: Option<&Discovery<'_>>,
    caller: Caller<'_>,
    open: impl FnOnce(&Value) -> Result<T, &'static str>,
) -> Result<T, &'static str> {
    // Discovery admits only enabled configurations.
    let slot = slot.ok_or("UTCP manual is missing or disabled")?;
    let config = slot.config;
    if caller.user_id.is_none() || caller.user_id != config["ownerId"].as_str() {
        return Err("This UTCP manual belongs to a different Jait user");
    }
    if caller.mcp && !caller.settings_access {
        return Err("UTCP vault access requires an authenticated Jait settings context");
    }
    if config["approvedToolDigest"]
        .as_str()
        .is_none_or(str::is_empty)
    {
        return Err("UTCP tool definitions require review");
    }
    if slot.current.is_some() {
        return Err("UTCP manual is reconnecting; retry after it finishes");
    }
    open(config)
}

#[test]
fn utcp_intake_call_guards() {
    let cases: Vec<Value> =
        serde_json::from_str(include_str!("../../../../tests/fixtures/utcp-call.json")).unwrap();
    for case in cases {
        let state = case["state"].as_str().unwrap();
        let mut config = json!({"id":"fixture","name":"fixture","ownerId":"owner",
            "vaultVariables":{}, "enabled":state != "disabled",
            "callTemplate":{"name":"fixture","call_template_type":"http","url":"https://example.org/ping"}});
        if state != "unapproved" {
            config["approvedToolDigest"] =
                json!("79fd15110c7997b4f1d13e721bc13e8e39c3ff82449ac2d0372e78edaa0b1be8");
        }
        let mut slot = if state == "missing" {
            None
        } else {
            Discovery::new(&config)
        };
        if state == "pending" {
            slot.as_mut().unwrap().begin("owner").unwrap();
        }
        let caller = Caller {
            user_id: case["userId"].as_str(),
            mcp: case["requestedBy"] == "mcp-client",
            settings_access: case["settingsAccess"] == true,
        };
        let mut opens = 0;
        let result = open_for_review(slot.as_ref(), caller, |manual| {
            assert_eq!(manual, &config);
            opens += 1;
            Err::<(), _>("fixture opened")
        });
        assert_eq!(
            result.unwrap_err(),
            case["message"].as_str().unwrap(),
            "{case}"
        );
        assert_eq!(opens, case["opens"].as_u64().unwrap_or_default(), "{case}");
    }
}
