//! Validate verification definitions before adding them to a draft.
use super::{
    Issues, describe, is_integer, issue, model_error, resource_key, valid_task_id, valid_trimmed,
};
use serde_json::{Map, Value};
use std::collections::HashSet;

pub(super) fn validate(issues: &mut Issues, task: &str, raw: Option<&Value>) {
    if raw.is_none_or(|value| value.as_array().is_some_and(Vec::is_empty)) {
        issue(
            issues,
            "missing_verification",
            Some(task),
            "every task needs at least one verification gate",
        );
        return;
    }
    let mut invalid = |message| issue(issues, "invalid_verification", Some(task), message);
    let Some(entries) = raw
        .and_then(Value::as_array)
        .filter(|entries| entries.len() <= 20)
    else {
        invalid("verification must be an array of at most 20 gates".to_owned());
        return;
    };
    let mut seen = HashSet::new();
    for gate in entries {
        let Some(gate) = gate.as_object() else {
            invalid("each gate must be an object".to_owned());
            continue;
        };
        let Some(id) = gate
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| valid_task_id(id) && seen.insert(*id))
        else {
            invalid(format!(
                "gate id {} is invalid or duplicated",
                describe(gate.get("id"))
            ));
            continue;
        };
        if !valid_trimmed(gate.get("label"), 200) {
            invalid(format!("gate \"{id}\" needs a label of 1-200 characters"));
            continue;
        }
        if gate
            .get("required")
            .is_some_and(|required| !required.is_boolean())
        {
            invalid(format!("gate \"{id}\" required must be a boolean"));
            continue;
        }
        let result = gate
            .get("check")
            .and_then(Value::as_object)
            .ok_or_else(|| "check must be an object".to_owned())
            .and_then(check);
        if let Err(message) = result {
            // The timeout message uses the numeric-field form in the reference.
            let separator = if message.starts_with("timeoutSeconds") {
                " "
            } else {
                ": "
            };
            invalid(format!("gate \"{id}\"{separator}{message}"));
        }
    }
}

fn file_path(raw: Option<&Value>, allow_glob: bool) -> bool {
    raw.and_then(Value::as_str)
        .and_then(resource_key)
        .is_some_and(|path| {
            path != "." && !path.starts_with("name:") && (allow_glob || !path.contains(['*', '?']))
        })
}

fn check(raw: &Map<String, Value>) -> Result<(), String> {
    match raw.get("kind").and_then(Value::as_str) {
        Some("command") => {
            if !valid_trimmed(raw.get("command"), 2000) {
                return Err("command must be 1-2000 characters".into());
            }
            if raw
                .get("command")
                .and_then(Value::as_str)
                .is_some_and(|command| command.contains('\0'))
            {
                return Err("command cannot contain a NUL character".into());
            }
            if raw
                .get("timeoutSeconds")
                .is_some_and(|number| !is_integer(number, 1, 3600))
            {
                return Err("timeoutSeconds must be an integer from 1 to 3600".into());
            }
        }
        Some("artifact") => {
            if !file_path(raw.get("path"), true) {
                return Err("artifact path must be a project-relative file".into());
            }
        }
        Some("content") => content(raw)?,
        Some("json") => {
            if !file_path(raw.get("path"), false) {
                return Err("json path must be a project-relative file".into());
            }
            if let Some(schema) = raw.get("schema") {
                crate::services::plan_json::validate_schema(schema)?;
            }
        }
        Some("review") => review(raw)?,
        _ => {
            return Err(
                "kind must be \"command\", \"artifact\", \"content\", \"json\" or \"review\""
                    .into(),
            );
        }
    }
    Ok(())
}

fn content(raw: &Map<String, Value>) -> Result<(), String> {
    if !file_path(raw.get("path"), false) {
        return Err("content path must be a project-relative file".into());
    }
    let mut needles = false;
    for field in ["contains", "notContains"] {
        if let Some(value) = raw.get(field) {
            let Some(entries) = value.as_array().filter(|entries| {
                entries.len() <= 20
                    && entries.iter().all(|entry| {
                        entry.as_str().is_some_and(|entry| {
                            !entry.is_empty() && entry.encode_utf16().count() <= 1000
                        })
                    })
            }) else {
                return Err("contains and notContains must be arrays of at most 20 strings of 1-1000 characters".into());
            };
            needles |= !entries.is_empty();
        }
    }
    if let Some(pattern) = raw.get("matches") {
        let Some(pattern) = pattern
            .as_str()
            .filter(|pattern| !pattern.is_empty() && pattern.encode_utf16().count() <= 500)
        else {
            return Err("matches must be a regular expression of 1-500 characters".into());
        };
        if regress::Regex::with_flags(pattern, "m").is_err() {
            return Err("matches is not a valid regular expression".into());
        }
    }
    if raw
        .get("minBytes")
        .is_some_and(|value| !is_integer(value, 0, 10_000_000))
    {
        return Err("minBytes must be an integer from 0 to 10000000".into());
    }
    if !needles && !raw.contains_key("matches") && !raw.contains_key("minBytes") {
        return Err("content gates need contains, notContains, matches or minBytes".into());
    }
    Ok(())
}

fn review(raw: &Map<String, Value>) -> Result<(), String> {
    if !valid_trimmed(raw.get("criteria"), 2000) {
        return Err("review criteria must be 1-2000 characters".into());
    }
    if let Some(paths) = raw.get("paths") {
        let Some(paths) = paths
            .as_array()
            .filter(|paths| (1..=20).contains(&paths.len()))
        else {
            return Err("review paths must list 1-20 project-relative paths".into());
        };
        for path in paths {
            if !path
                .as_str()
                .and_then(resource_key)
                .is_some_and(|key| !key.starts_with("name:") && !key.contains(['*', '?']))
            {
                return Err(format!(
                    "review path {} is not a safe project path",
                    describe(Some(path))
                ));
            }
        }
    }
    model_error(raw.get("model"), raw.get("backend"), true).map_or(Ok(()), Err)
}
