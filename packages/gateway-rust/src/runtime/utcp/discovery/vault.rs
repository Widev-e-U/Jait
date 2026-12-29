//! Noninteractive discovery with an injected database. No global or environment fallback.
use super::valid_loader;
use crate::services::user_secrets::UserSecretService;
use rusqlite::Connection;
use serde_json::Value;

fn resolve(
    db: &Connection,
    vault: &UserSecretService,
    config: &Value,
    owner: &str,
    effective: &str,
) -> Option<String> {
    if !valid_loader(config)
        || config["ownerId"].as_str() != Some(owner)
        || config.get("enabled").is_some_and(|v| v != true)
    {
        return None;
    }
    let prefix = format!("{}_", config["id"].as_str()?.replace('_', "__"));
    let short = effective.strip_prefix(&prefix).unwrap_or(effective);
    let variables = config["vaultVariables"].as_object()?;
    // Choose a mapping once. A missing credential never changes that choice.
    let key = variables
        .get(effective)
        .or_else(|| variables.get(short))?
        .as_str()?;
    vault
        .get_value(db, Some(owner), "api-key", key)
        .ok()?
        .filter(|v| !v.is_empty())
}

pub(in super::super) fn header_available(
    db: &Connection,
    vault: &UserSecretService,
    config: &Value,
    owner: &str,
) -> bool {
    header_key(db, vault, config, owner).is_some()
}

pub(in super::super) fn header_key(
    db: &Connection,
    vault: &UserSecretService,
    config: &Value,
    owner: &str,
) -> Option<String> {
    let id = config["id"].as_str()?;
    let effective = format!("{}_JAIT_API_KEY", id.replace('_', "__"));
    resolve(db, vault, config, owner, &effective)
}

/// Redact an echoed key in JSON values. Withhold an object that uses the key
/// in a member name, since rewriting names may merge unrelated fields.
pub(in super::super) fn redact_response(value: &mut Value, key: &str) -> bool {
    fn redact(value: &mut Value, key: &str, marker: &str, depth: usize) -> bool {
        if depth > 32 {
            return false;
        }
        match value {
            Value::String(text) => {
                if text.contains(key) {
                    *text = text.replace(key, marker);
                    return !text.contains(key);
                }
                true
            }
            Value::Array(values) => values
                .iter_mut()
                .all(|item| redact(item, key, marker, depth + 1)),
            Value::Object(fields) => fields
                .iter_mut()
                .all(|(name, item)| !name.contains(key) && redact(item, key, marker, depth + 1)),
            _ => true,
        }
    }

    let marker = if "[redacted]".contains(key) {
        ""
    } else {
        "[redacted]"
    };
    !key.is_empty() && redact(value, key, marker, 0)
}

#[test]
fn utcp_response_redaction_rejects_reformed_credentials() {
    use serde_json::json;

    let mut ordinary = json!({"values": ["prefix synthetic-key suffix", 5]});
    assert!(redact_response(&mut ordinary, "synthetic-key"));
    assert_eq!(ordinary, json!({"values": ["prefix [redacted] suffix", 5]}));

    let mut credential_in_name = json!({"nested": [{"synthetic-key": "unchanged"}]});
    assert!(!redact_response(&mut credential_in_name, "synthetic-key"));

    // Removing the original match must not create another across the join.
    let mut joined = json!({"nested": ["[[rr"]});
    assert!(!redact_response(&mut joined, "[r"));
}

#[test]
fn utcp_intake_owner_vault() {
    use crate::services::user_secrets::SaveSecretParams;
    use crate::services::users::UserService;
    use serde_json::json;
    let db = Connection::open_in_memory().unwrap();
    crate::db::migrate_database(&db).unwrap();
    let users = UserService::new(&db);
    let owner = users
        .create_user_with_hash("utcp-owner", "hash")
        .unwrap()
        .id;
    let other = users
        .create_user_with_hash("utcp-other", "hash")
        .unwrap()
        .id;
    let vault = UserSecretService::new("synthetic-vault-test");
    let save = |user: Option<&str>, kind: &str, key: &str, value: &str| {
        vault
            .save(
                &db,
                SaveSecretParams {
                    user_id: user.map(str::to_owned),
                    r#type: kind.into(),
                    key: key.into(),
                    label: key.into(),
                    value: value.into(),
                },
            )
            .unwrap();
    };
    let fixture: Value =
        serde_json::from_str(include_str!("../../../../tests/fixtures/utcp-header.json")).unwrap();
    let mut config = fixture["config"].clone();
    config["ownerId"] = json!(owner);
    config["id"] = json!("my_fixture");
    config["callTemplate"]["name"] = json!("my_fixture");
    let effective = "my__fixture_JAIT_API_KEY";
    config["vaultVariables"] =
        json!({"JAIT_API_KEY":"short", (effective):"exact", "OTHER":"short"});
    save(Some(&owner), "api-key", "short", "synthetic-short");
    save(None, "api-key", "exact", "synthetic-global");
    save(Some(&other), "api-key", "exact", "synthetic-other");
    save(Some(&owner), "forge-token", "exact", "synthetic-wrong-kind");
    let lookup = |user: &str, key: &str| resolve(&db, &vault, &config, user, key);
    assert!(lookup(&owner, effective).is_none());
    assert!(lookup(&other, effective).is_none());
    assert!(lookup(&owner, "UNKNOWN").is_none());
    assert!(lookup(&owner, "my__fixture_OTHER").as_deref() == Some("synthetic-short"));
    save(Some(&owner), "api-key", "exact", "synthetic-exact");
    let value = lookup(&owner, effective).unwrap();
    let mut tool = fixture["tool"].clone();
    tool["description"] = json!("service synthetic-exact");
    assert_eq!(
        super::shorthand::review(&config, &owner, tool, &value).as_deref(),
        fixture["digest"].as_str()
    );
    config["enabled"] = json!(false);
    assert!(resolve(&db, &vault, &config, &owner, effective).is_none());
}
