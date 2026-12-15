//! The JSON verification subset shared by plan drafting and execution.
use serde_json::Value;

pub(super) fn validate_schema(schema: &Value) -> Result<(), String> {
    let mut nodes = 0;
    validate_node(schema, "schema", 0, &mut nodes)
}

fn validate_node(value: &Value, path: &str, depth: usize, nodes: &mut usize) -> Result<(), String> {
    *nodes += 1;
    if *nodes > 200 {
        return Err("schema has more than 200 nodes".into());
    }
    if depth > 8 {
        return Err("schema is nested deeper than 8 levels".into());
    }
    let fields = value
        .as_object()
        .ok_or_else(|| format!("{path} must be an object"))?;
    for (field, entry) in fields {
        match field.as_str() {
            "type" => {
                const TYPES: [&str; 7] = [
                    "object", "array", "string", "number", "integer", "boolean", "null",
                ];
                if !entry.as_str().is_some_and(|entry| TYPES.contains(&entry)) {
                    return Err(format!("{path}.type must be one of {}", TYPES.join(", ")));
                }
            }
            "required" => {
                if !entry.as_array().is_some_and(|names| {
                    names.len() <= 100
                        && names.iter().all(|name| {
                            name.as_str()
                                .is_some_and(|name| name.encode_utf16().count() <= 200)
                        })
                }) {
                    return Err(format!(
                        "{path}.required must be an array of at most 100 property names"
                    ));
                }
            }
            "properties" => {
                let properties = entry
                    .as_object()
                    .ok_or_else(|| format!("{path}.properties must be an object"))?;
                for (name, child) in properties {
                    validate_node(
                        child,
                        &format!("{path}.properties.{name}"),
                        depth + 1,
                        nodes,
                    )?;
                }
            }
            "items" => validate_node(entry, &format!("{path}.items"), depth + 1, nodes)?,
            "enum" => {
                if !entry.as_array().is_some_and(|entries| {
                    (1..=50).contains(&entries.len())
                        && entries
                            .iter()
                            .all(|entry| !entry.is_array() && !entry.is_object())
                }) {
                    return Err(format!(
                        "{path}.enum must list 1-50 strings, numbers, booleans or null"
                    ));
                }
            }
            "minItems" | "maxItems" | "minLength" | "maxLength" | "minimum" | "maximum" => {
                let Some(number) = entry.as_f64() else {
                    return Err(format!("{path}.{field} must be a number"));
                };
                if !matches!(field.as_str(), "minimum" | "maximum")
                    && (number < 0.0 || number.fract() != 0.0)
                {
                    return Err(format!("{path}.{field} must be a non-negative integer"));
                }
            }
            _ => return Err(format!("{path}.{field} is not a supported keyword")),
        }
    }
    Ok(())
}

#[cfg(any(target_os = "linux", windows))]
fn check_value(value: &Value, rule: &Value, path: &str, errors: &mut Vec<String>) {
    const MAX_ERRORS: usize = 20;
    if errors.len() >= MAX_ERRORS {
        return;
    }
    let mut add = |message| {
        if errors.len() < MAX_ERRORS {
            errors.push(message);
        }
    };
    let kind = match value {
        Value::Array(_) => "array",
        Value::Bool(_) => "boolean",
        Value::Null => "null",
        Value::Number(_) => "number",
        Value::Object(_) => "object",
        Value::String(_) => "string",
    };
    if let Some(expected) = rule["type"].as_str() {
        let matches = if expected == "integer" {
            value.as_f64().is_some_and(|number| number.fract() == 0.0)
        } else {
            expected == kind
        };
        if !matches {
            add(format!("{path} should be {expected}, found {kind}"));
            return;
        }
    }
    if let Some(options) = rule["enum"].as_array()
        && !options
            .iter()
            .any(|option| match (value.as_f64(), option.as_f64()) {
                (Some(value), Some(option)) => value == option,
                _ => option == value,
            })
    {
        add(format!("{path} is not one of the allowed values"));
    }
    let (observed, bounds) = match value {
        Value::String(text) => (
            text.encode_utf16().count() as f64,
            [
                ("minLength", "is shorter than", ""),
                ("maxLength", "is longer than", ""),
            ],
        ),
        Value::Number(number) => (
            number.as_f64().unwrap_or_default(),
            [("minimum", "is below", ""), ("maximum", "is above", "")],
        ),
        Value::Array(items) => (
            items.len() as f64,
            [
                ("minItems", "has fewer than", " items"),
                ("maxItems", "has more than", " items"),
            ],
        ),
        _ => (0.0, [("", "", ""); 2]),
    };
    for (index, (keyword, phrase, unit)) in bounds.into_iter().enumerate() {
        if let Some(limit) = rule[keyword].as_f64()
            && (index == 0 && observed < limit || index == 1 && observed > limit)
        {
            add(format!("{path} {phrase} {limit}{unit}"));
        }
    }
    if let Some(values) = value.as_object() {
        let mut seen = std::collections::HashSet::new();
        for name in rule["required"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if seen.insert(name) && !values.contains_key(name) {
                add(format!("{path}.{name} is required"));
            }
        }
        if let Some(properties) = rule["properties"].as_object() {
            for (name, child) in properties {
                if let Some(value) = values.get(name) {
                    check_value(value, child, &format!("{path}.{name}"), errors);
                }
            }
        }
    }
    if let Some(items) = value.as_array()
        && let Some(child) = rule.get("items")
    {
        for (index, item) in items.iter().enumerate() {
            if errors.len() >= MAX_ERRORS {
                break;
            }
            check_value(item, child, &format!("{path}[{index}]"), errors);
        }
    }
}

#[cfg(any(target_os = "linux", windows))]
pub(super) fn verify_file(
    root: &std::path::Path,
    path: &str,
    schema: Option<&Value>,
) -> Result<String, String> {
    use crate::security::scoped_file::ScopedFileRoot;
    use std::{fs, io::Read};

    const MAX_BYTES: usize = 4 * 1024 * 1024;
    let missing = |_| format!("{path} could not be found");
    let root = fs::canonicalize(root).map_err(missing)?;
    let file = fs::canonicalize(root.join(path)).map_err(missing)?;
    let relative = file
        .strip_prefix(&root)
        .ok()
        .filter(|relative| !relative.as_os_str().is_empty())
        .ok_or_else(|| "file resolves outside the repository".to_owned())?;
    #[cfg(target_os = "linux")]
    let scoped = ScopedFileRoot::open_canonical(&root);
    #[cfg(windows)]
    let scoped = ScopedFileRoot::open(&root);
    let scope = scoped.map_err(missing)?;
    let file = scope.open_regular(relative).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            missing(error)
        } else {
            format!("{path} must be a regular file inside the repository")
        }
    })?;
    let mut data = Vec::new();
    file.take((MAX_BYTES + 1) as u64)
        .read_to_end(&mut data)
        .map_err(missing)?;
    if data.len() > MAX_BYTES {
        return Err(format!(
            "{path} is larger than {MAX_BYTES} bytes, so json gates cannot check it"
        ));
    }
    let text = String::from_utf8_lossy(&data);
    let value = serde_json::from_str::<Value>(&text)
        .map_err(|error| format!("{path} is not valid JSON: {error}"))?;
    let Some(schema) = schema else {
        return Ok(format!("{path} is valid JSON"));
    };
    validate_schema(schema)?;
    let mut errors = Vec::new();
    check_value(&value, schema, "$", &mut errors);
    if errors.is_empty() {
        Ok(format!("{path} is valid JSON and satisfies the schema"))
    } else {
        Err(format!(
            "{path} does not satisfy the schema: {}",
            errors.join("; ")
        ))
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
pub(super) fn verify_file(
    _root: &std::path::Path,
    _path: &str,
    _schema: Option<&Value>,
) -> Result<String, String> {
    Err("JSON gates require scoped file access on the gateway".into())
}
