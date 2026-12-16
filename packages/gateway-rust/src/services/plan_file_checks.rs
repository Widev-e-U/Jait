//! Bound verification work to an owned repository and to the documented
//! workflow JSON vocabulary. A verdict never includes bytes from the file.
use super::plan_runs::normalize_gate_path;
use crate::contracts::schema::lengths_match;
use crate::{security::consent_executor::ToolResult, text::js_trim};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;

const MAX_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Clone, Deserialize, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub(super) enum FileCheck {
    Content {
        path: String,
        #[serde(default)]
        contains: Vec<String>,
        #[serde(default)]
        not_contains: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        matches: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min_bytes: Option<u64>,
    },
    Json {
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        schema: Option<Value>,
    },
}

pub(super) fn verification_path(raw: &str) -> Option<String> {
    let path = normalize_gate_path(js_trim(raw))?;
    if path.contains(['*', '?'])
        || path.split('/').any(|entry| {
            matches!(
                entry,
                ".git" | ".ssh" | ".gnupg" | ".aws" | ".azure" | ".env"
            ) || entry.starts_with(".env.")
        })
    {
        return None;
    }
    Some(path)
}

fn expression(pattern: &str) -> Result<regex::Regex, String> {
    if pattern.is_empty()
        || pattern.encode_utf16().count() > 500
        || regress::Regex::with_flags(pattern, "m").is_err()
    {
        return Err("matches must be a regular expression of 1-500 characters".into());
    }
    // A worker must not be monopolized by a backtracking expression.
    regex::RegexBuilder::new(pattern)
        .multi_line(true)
        .size_limit(1024 * 1024)
        .build()
        .map_err(|_| "matches must be supported by the bounded expression engine".into())
}

fn schema_for_validation(raw: &Value, depth: usize, nodes: &mut usize) -> Result<Value, String> {
    *nodes += 1;
    if depth > 8 || *nodes > 200 {
        return Err("schema must have at most 200 nodes and 8 levels of nesting".into());
    }
    let mut rule = raw.as_object().cloned().ok_or("schema must be an object")?;
    for (name, item) in &mut rule {
        let valid = match name.as_str() {
            "type" => matches!(
                item.as_str(),
                Some("object" | "array" | "string" | "number" | "integer" | "boolean" | "null")
            ),
            "required" => {
                if let Some(items) = item.as_array_mut() {
                    if items.len() > 100
                        || items
                            .iter()
                            .any(|v| v.as_str().is_none_or(|s| s.encode_utf16().count() > 200))
                    {
                        false
                    } else {
                        let mut seen = std::collections::HashSet::new();
                        items.retain(|v| seen.insert(v.as_str().unwrap_or_default().to_owned()));
                        true
                    }
                } else {
                    false
                }
            }
            "properties" => {
                if let Some(children) = item.as_object_mut() {
                    for child in children.values_mut() {
                        *child = schema_for_validation(child, depth + 1, nodes)?;
                    }
                    true
                } else {
                    false
                }
            }
            "items" => {
                *item = schema_for_validation(item, depth + 1, nodes)?;
                true
            }
            "enum" => item.as_array().is_some_and(|a| {
                (1..=50).contains(&a.len()) && a.iter().all(|v| !v.is_array() && !v.is_object())
            }),
            "minItems" | "maxItems" | "minLength" | "maxLength" => item.as_u64().is_some(),
            "minimum" | "maximum" => item.is_number(),
            _ => false,
        };
        if !valid {
            return Err(format!("unsupported or invalid schema field {name}"));
        }
    }
    // Node's workflow format measures strings in UTF-16 code units. JSON
    // Schema counts Unicode scalar values. Handle these two limits below.
    rule.remove("minLength");
    rule.remove("maxLength");
    Ok(Value::Object(rule))
}

fn compiled(raw: &Value) -> Result<jsonschema::Validator, String> {
    let rule = schema_for_validation(raw, 0, &mut 0)?;
    jsonschema::draft7::options()
        .offline()
        .build(&rule)
        .map_err(|_| "invalid workflow JSON schema".into())
}
impl FileCheck {
    pub(super) fn parse(raw: &Value) -> Result<Self, String> {
        if raw
            .as_object()
            .is_none_or(|fields| fields.values().any(Value::is_null))
        {
            return Err("invalid file check".into());
        }
        let mut check: Self =
            serde_json::from_value(raw.clone()).map_err(|_| "invalid file check fields")?;
        let path = match &mut check {
            Self::Content {
                path,
                contains,
                not_contains,
                matches,
                min_bytes,
            } => {
                if contains.is_empty()
                    && not_contains.is_empty()
                    && matches.is_none()
                    && min_bytes.is_none()
                {
                    return Err(
                        "content gates need contains, notContains, matches or minBytes".into(),
                    );
                }
                if contains.len() > 20
                    || not_contains.len() > 20
                    || contains
                        .iter()
                        .chain(not_contains.iter())
                        .any(|s| s.is_empty() || s.encode_utf16().count() > 1000)
                {
                    return Err(
                        "contains and notContains allow up to 20 strings of 1-1000 characters"
                            .into(),
                    );
                }
                if let Some(pattern) = matches {
                    expression(pattern)?;
                }
                if min_bytes.is_some_and(|min| min > 10_000_000) {
                    return Err("minBytes must be an integer from 0 to 10000000".into());
                }
                path
            }
            Self::Json { path, schema } => {
                if let Some(raw) = schema {
                    compiled(raw)?;
                }
                path
            }
        };
        *path = verification_path(path).ok_or("gate path must be a repository-relative file")?;
        Ok(check)
    }
    fn path(&self) -> &str {
        match self {
            Self::Content { path, .. } | Self::Json { path, .. } => path,
        }
    }

    fn verify(&self, bytes: &[u8], size: u64, truncated: bool) -> Result<ToolResult, String> {
        let path = self.path();
        match self {
            Self::Content {
                contains,
                not_contains,
                matches,
                min_bytes,
                ..
            } => {
                let text = String::from_utf8_lossy(bytes);
                let pattern = matches.as_deref().map(expression).transpose()?;
                let passed = min_bytes.is_none_or(|min| size >= min)
                    && contains.iter().all(|s| text.contains(s))
                    && not_contains.iter().all(|s| !text.contains(s))
                    && pattern.is_none_or(|regex| regex.is_match(&text));
                let verdict = if passed {
                    "satisfies"
                } else {
                    "does not satisfy"
                };
                let suffix = if truncated {
                    " (only the first 4194304 bytes were checked)"
                } else {
                    ""
                };
                Ok(ToolResult::message(
                    passed,
                    format!("{path} {verdict} the content checks{suffix}"),
                ))
            }
            Self::Json { schema, .. } => {
                if truncated {
                    return Err(format!(
                        "{path} is larger than {MAX_BYTES} bytes, so json gates cannot check it"
                    ));
                }
                let value: Value = serde_json::from_slice(bytes)
                    .map_err(|_| format!("{path} is not valid JSON"))?;
                if let Some(rule) = schema {
                    if !compiled(rule)?.is_valid(&value) || !lengths_match(rule, &value) {
                        return Err(format!("{path} does not satisfy the schema"));
                    }
                    Ok(ToolResult::message(
                        true,
                        format!("{path} is valid JSON and satisfies the schema"),
                    ))
                } else {
                    Ok(ToolResult::message(true, format!("{path} is valid JSON")))
                }
            }
        }
    }

    #[cfg(target_os = "linux")]
    pub(super) fn run(&self, root: &Path) -> Result<ToolResult, String> {
        use crate::security::{path_guard::PathGuard, scoped_file::ScopedFileRoot};
        use std::io::Read;
        let unavailable = |_| "artifact could not be verified".to_owned();
        let path = verification_path(self.path()).ok_or("invalid file path")?;
        PathGuard::new(root, &[".git".into(), ".env".into()], true)
            .ok()
            .and_then(|guard| guard.validate(&path).ok())
            .ok_or("file path is not available for verification")?;
        let pinned = ScopedFileRoot::open_canonical(root).map_err(unavailable)?;
        let file = pinned.open_regular(Path::new(&path)).map_err(unavailable)?;
        let size = file.metadata().map_err(unavailable)?.len();
        let mut bytes = Vec::new();
        file.take(MAX_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(unavailable)?;
        let truncated = bytes.len() > MAX_BYTES as usize;
        bytes.truncate(MAX_BYTES as usize);
        self.verify(&bytes, size, truncated)
    }

    #[cfg(not(target_os = "linux"))]
    pub(super) fn run(&self, _root: &Path) -> Result<ToolResult, String> {
        Err("Content and JSON gates require descriptor-scoped file access on Linux".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn schema_does_not_allow_reference_resolution_or_excess_nesting() {
        for raw in [
            json!({"$ref":"file:///hidden"}),
            json!({"$ref":"http://127.0.0.1/"}),
            json!({"items":{"type":"url"}}),
            json!({"properties":{"name":{"format":"email"}}}),
            json!({"enum":[]}),
            json!({"required":[true]}),
            json!({"minimum":"1"}),
            json!({"maxItems":-1}),
            json!({"enum":[{"a":1}]}),
            json!({"enum":vec![1;51]}),
        ] {
            assert!(compiled(&raw).is_err(), "{raw}");
        }
        let mut deep = json!({"type":"integer"});
        for _ in 0..8 {
            deep = json!({"items":deep});
        }
        assert!(compiled(&deep).is_ok());
        assert!(compiled(&json!({"items":deep})).is_err());
        let keys = (0..200)
            .map(|id| (id.to_string(), json!({})))
            .collect::<serde_json::Map<_, _>>();
        assert!(compiled(&json!({"properties":keys})).is_err());
    }

    #[test]
    fn json_checks_use_javascript_lengths_and_keep_private_values_out_of_verdicts() {
        let check=FileCheck::parse(&json!({"kind":"json","path":"out.json","schema":{
        "type":"object","required":["rows","rows"],"properties":{
          "rows":{"type":"array","minItems":1,"items":{"type":"object","required":["name","score"],"properties":{
              "name":{"type":"string","minLength":2,"maxLength":2},
              "score":{"type":"integer","minimum":2,"enum":[2,4,6]}}}}
    }}})).unwrap();
        let valid = r#"{"rows":[{"name":"🍁","score":4}]}"#.as_bytes();
        assert!(check.verify(valid, 0, false).unwrap().ok);
        for invalid in [
            r#"{"rows":[{"name":"x","score":4}]}"#,
            r#"{"rows":[{"name":"🍁","score":3}]}"#,
            r#"{"rows":[]}"#,
            r#"{"rows":[{"name":"hidden-private-value","score":2}]}"#,
            "{",
        ] {
            let Err(message) = check.verify(invalid.as_bytes(), 0, false) else {
                panic!("invalid artifact accepted")
            };
            assert!(!message.contains("hidden-private-value"));
        }
        assert!(check.verify(valid, 0, true).is_err());
    }

    #[test]
    fn content_rules_are_bounded_and_file_paths_are_relative() {
        for name in [
            ".env",
            ".git/config",
            "sub/.aws/key",
            "sub/.env.local",
            "**/key",
            "../out",
            "out?",
        ] {
            assert!(
                FileCheck::parse(&json!({"kind":"json","path":name})).is_err(),
                "{name}"
            );
        }
        for path in [
            "..",
            "../out",
            "/outside",
            "name:lock",
            "./",
            "C:\\file",
            "a//../x",
        ] {
            assert!(FileCheck::parse(&json!({"kind":"json","path":path})).is_err());
        }
        for fields in [
            json!({}),
            json!({"minBytes":10_000_001}),
            json!({"matches":"["}),
            json!({"contains":[""]}),
            json!({"notContains":vec!["x";21]}),
        ] {
            let mut raw = fields;
            raw["kind"] = json!("content");
            raw["path"] = json!("out");
            assert!(FileCheck::parse(&raw).is_err());
        }
        let check=FileCheck::parse(&json!({"kind":"content","path":"./out","minBytes":8,"contains":["one","two"],"matches":"^two$","notContains":["hidden"]})).unwrap();
        assert!(check.verify(b"one\ntwo\n", 8, false).unwrap().ok);
        assert!(!check.verify(b"one\ntwo\nhidden", 14, false).unwrap().ok);
        assert!(!check.verify(b"one\ntwo\n", 6, false).unwrap().ok);
        assert!(
            check
                .verify(b"one\ntwo\n", MAX_BYTES + 1, true)
                .unwrap()
                .message
                .contains("first")
        );
    }
}
