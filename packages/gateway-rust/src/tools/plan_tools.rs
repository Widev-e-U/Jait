//! Native port of `packages/gateway/src/tools/plan-tools.ts`, built-in plan
//! templates (`services/orchestration/templates.ts`), and deterministic plan
//! graph validation (`services/orchestration/dag.ts`).
//!
//! Drafts validated dependency-ordered plans owned by a signed-in user with
//! every task strictly stored as `proposed`.

use crate::services::{
    plans::{CreatePlan, PlanRecord, PlanService},
    repositories::RepositoryService,
};
use regex::Regex;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::LazyLock,
};

const AUTHORED_TASK_FIELDS: &[&str] = &[
    "id",
    "title",
    "description",
    "dependsOn",
    "resources",
    "worker",
    "tools",
    "maxAttempts",
    "timeoutSeconds",
    "priority",
    "verification",
];

const JAIT_BACKENDS: &[&str] = &[
    "openai",
    "openrouter",
    "ollama",
    "omniroute",
    "gemini",
    "anthropic",
    "grok",
    "perplexity",
    "moonshot",
    "kimi",
    "vllm",
    "opencode-go",
];

const WORKFLOW_TOOL_NAMES: &[&str] = &[
    "file.read",
    "file.list",
    "file.stat",
    "search",
    "file.write",
    "file.patch",
    "terminal.run",
    "web.search",
    "web.fetch",
    "codegraph.query",
    "codegraph.path",
];

const PATH_READ_TOOLS: &[&str] = &["file.read", "file.list", "file.stat", "search"];
const PATH_WRITE_TOOLS: &[&str] = &["file.write", "file.patch", "terminal.run"];

const TEST_PROTECT_GLOBS: &[&str] = &[
    "**/*.test.*",
    "**/*.spec.*",
    "**/*_test.*",
    "**/test_*.*",
    "**/__tests__",
    "**/tests",
    "**/test",
    "**/spec",
    "**/testdata",
    "**/fixtures",
    "**/vitest.config.*",
    "**/vitest.workspace.*",
    "**/jest.config.*",
    "**/playwright.config.*",
    "**/karma.conf.*",
    "**/pytest.ini",
    "**/conftest.py",
    "**/tox.ini",
    "**/phpunit.xml*",
    "**/.mocharc*",
];

const PROJECT_ROOT_KEY: &str = ".";
const MAX_TASKS: usize = 200;
const MAX_TITLE: usize = 200;
const MAX_DESCRIPTION: usize = 4000;
const MAX_RESOURCE_ENTRIES: usize = 100;
const MAX_PROTECT_ENTRIES: usize = 50;
const MAX_KEY_LENGTH: usize = 240;
const MAX_GATES: usize = 20;
const MAX_COMMAND: usize = 2000;
const MAX_GATE_TIMEOUT_SECONDS: i64 = 3600;
const MAX_CONTENT_NEEDLES: usize = 20;
const MAX_NEEDLE: usize = 1000;
const MAX_PATTERN: usize = 500;
const MAX_CRITERIA: usize = 2000;
const MAX_REVIEW_PATHS: usize = 20;
const MAX_WORKER_MODEL: usize = 200;
const MAX_TEMPLATE_PARAM_VALUE: usize = 2000;
const MAX_SCHEMA_DEPTH: usize = 8;
const MAX_SCHEMA_NODES: usize = 200;
const MAX_SCHEMA_ENUM: usize = 50;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanGraphIssue {
    pub code: String,
    pub task_id: Option<String>,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanGraphValidation {
    pub order: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanTemplateError {
    pub message: String,
    pub issues: Vec<PlanGraphIssue>,
}

#[derive(Clone, Debug, Default)]
pub struct PlanToolContext {
    pub user_id: Option<String>,
    pub project_root: String,
}

pub fn metadata() -> &'static Value {
    static METADATA: LazyLock<Value> = LazyLock::new(|| {
        serde_json::from_str(include_str!("plan-tools-metadata.json"))
            .expect("embedded plan tool metadata")
    });
    &METADATA
}

pub fn plan_templates() -> &'static Value {
    static TEMPLATES: LazyLock<Value> = LazyLock::new(|| {
        serde_json::from_str(include_str!("plan-templates.json")).expect("embedded plan templates")
    });
    &TEMPLATES
}

fn add_issue(issues: &mut Vec<PlanGraphIssue>, code: &str, task_id: Option<&str>, message: String) {
    issues.push(PlanGraphIssue {
        code: code.to_owned(),
        task_id: task_id.map(str::to_owned),
        message,
    });
}

fn describe_entry(value: &Value) -> String {
    match value {
        Value::String(s) => serde_json::to_string(&s.chars().take(80).collect::<String>())
            .unwrap_or_else(|_| "\"\"".to_owned()),
        Value::Null => "null".to_owned(),
        Value::Bool(_) => "boolean".to_owned(),
        Value::Number(_) => "number".to_owned(),
        Value::Array(_) | Value::Object(_) => "object".to_owned(),
    }
}

fn valid_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 64
        && bytes[0].is_ascii_alphanumeric()
        && bytes[1..]
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

fn valid_agent_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 100
        && bytes[0].is_ascii_alphanumeric()
        && bytes[1..]
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'-'))
}

fn valid_worker_model(model: &str) -> bool {
    !model.is_empty()
        && model.encode_utf16().count() <= MAX_WORKER_MODEL
        && model.bytes().all(|b| (0x21..=0x7E).contains(&b))
}

fn is_named_resource(key: &str) -> bool {
    key.starts_with("name:")
}

fn is_glob_key(key: &str) -> bool {
    key.contains('*') || key.contains('?')
}

fn normalize_resource_key(raw: &Value) -> Option<String> {
    let text = raw.as_str()?.trim();
    if text.is_empty() || text.encode_utf16().count() > MAX_KEY_LENGTH {
        return None;
    }
    if let Some(rest) = text.strip_prefix("name:") {
        return valid_id(rest).then(|| text.to_owned());
    }
    if text.starts_with('/') || text.contains('\\') || text.contains(':') {
        return None;
    }
    if text.chars().any(|c| (c as u32) < 32) {
        return None;
    }
    let mut segments = Vec::new();
    for segment in text.split('/') {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." {
            return None;
        }
        segments.push(segment);
    }
    if segments.is_empty() {
        Some(PROJECT_ROOT_KEY.to_owned())
    } else {
        Some(segments.join("/"))
    }
}

fn read_file_path(raw: Option<&Value>) -> Option<String> {
    let path = normalize_resource_key(raw?)?;
    if path == PROJECT_ROOT_KEY || is_named_resource(&path) || is_glob_key(&path) {
        None
    } else {
        Some(path)
    }
}

fn read_integer(
    issues: &mut Vec<PlanGraphIssue>,
    task_id: &str,
    raw: Option<&Value>,
    fallback: i64,
    min: i64,
    max: i64,
    code: &str,
    label: &str,
) -> i64 {
    let Some(val) = raw else {
        return fallback;
    };
    if let Some(n) = val.as_i64()
        && (min..=max).contains(&n)
    {
        return n;
    }
    add_issue(
        issues,
        code,
        Some(task_id),
        format!("{label} must be an integer from {min} to {max}"),
    );
    fallback
}

fn read_json_schema(raw: &Value) -> Result<(), String> {
    const TYPES: &[&str] = &[
        "object", "array", "string", "number", "integer", "boolean", "null",
    ];
    const KEYWORDS: &[&str] = &[
        "type",
        "required",
        "properties",
        "items",
        "enum",
        "minItems",
        "maxItems",
        "minLength",
        "maxLength",
        "minimum",
        "maximum",
    ];

    fn visit(value: &Value, path: &str, depth: usize, nodes: &mut usize) -> Result<(), String> {
        *nodes += 1;
        if *nodes > MAX_SCHEMA_NODES {
            return Err(format!("schema has more than {MAX_SCHEMA_NODES} nodes"));
        }
        if depth > MAX_SCHEMA_DEPTH {
            return Err(format!(
                "schema is nested deeper than {MAX_SCHEMA_DEPTH} levels"
            ));
        }
        let Some(obj) = value.as_object() else {
            return Err(format!("{path} must be an object"));
        };
        for (key, entry) in obj {
            if !KEYWORDS.contains(&key.as_str()) {
                return Err(format!("{path}.{key} is not a supported keyword"));
            }
            match key.as_str() {
                "type" => {
                    if !entry.as_str().is_some_and(|t| TYPES.contains(&t)) {
                        return Err(format!("{path}.type must be one of {}", TYPES.join(", ")));
                    }
                }
                "required" => {
                    let Some(items) = entry.as_array() else {
                        return Err(format!(
                            "{path}.required must be an array of at most 100 property names"
                        ));
                    };
                    if items.len() > 100
                        || items
                            .iter()
                            .any(|n| n.as_str().is_none_or(|s| s.encode_utf16().count() > 200))
                    {
                        return Err(format!(
                            "{path}.required must be an array of at most 100 property names"
                        ));
                    }
                }
                "properties" => {
                    let Some(props) = entry.as_object() else {
                        return Err(format!("{path}.properties must be an object"));
                    };
                    for (name, child) in props {
                        visit(
                            child,
                            &format!("{path}.properties.{name}"),
                            depth + 1,
                            nodes,
                        )?;
                    }
                }
                "items" => {
                    visit(entry, &format!("{path}.items"), depth + 1, nodes)?;
                }
                "enum" => {
                    let Some(items) = entry.as_array() else {
                        return Err(format!(
                            "{path}.enum must list 1-{MAX_SCHEMA_ENUM} strings, numbers, booleans or null"
                        ));
                    };
                    if items.is_empty()
                        || items.len() > MAX_SCHEMA_ENUM
                        || items.iter().any(|item| {
                            !matches!(
                                item,
                                Value::Null | Value::String(_) | Value::Number(_) | Value::Bool(_)
                            )
                        })
                    {
                        return Err(format!(
                            "{path}.enum must list 1-{MAX_SCHEMA_ENUM} strings, numbers, booleans or null"
                        ));
                    }
                }
                _ => {
                    let Some(num) = entry.as_f64().filter(|n| n.is_finite()) else {
                        return Err(format!("{path}.{key} must be a number"));
                    };
                    if key != "minimum" && key != "maximum" && (num.fract() != 0.0 || num < 0.0) {
                        return Err(format!("{path}.{key} must be a non-negative integer"));
                    }
                }
            }
        }
        Ok(())
    }

    let mut nodes = 0;
    visit(raw, "schema", 0, &mut nodes)
}

fn read_needles(raw: Option<&Value>) -> Option<Vec<String>> {
    let Some(val) = raw else {
        return Some(Vec::new());
    };
    let arr = val.as_array()?;
    if arr.len() > MAX_CONTENT_NEEDLES {
        return None;
    }
    let mut out = Vec::with_capacity(arr.len());
    for entry in arr {
        let s = entry.as_str()?;
        let len = s.encode_utf16().count();
        if len == 0 || len > MAX_NEEDLE {
            return None;
        }
        out.push(s.to_owned());
    }
    Some(out)
}

fn validate_check(
    issues: &mut Vec<PlanGraphIssue>,
    task_id: &str,
    gate_id: &str,
    raw: Option<&Value>,
) {
    let mut invalid = |reason: String| {
        add_issue(
            issues,
            "invalid_verification",
            Some(task_id),
            format!("gate \"{gate_id}\": {reason}"),
        );
    };
    let Some(obj) = raw.and_then(Value::as_object) else {
        invalid("check must be an object".into());
        return;
    };
    match obj.get("kind").and_then(Value::as_str) {
        Some("command") => {
            let cmd = obj
                .get("command")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            if cmd.is_empty() || cmd.encode_utf16().count() > MAX_COMMAND {
                invalid(format!("command must be 1-{MAX_COMMAND} characters"));
                return;
            }
            if let Some(ts) = obj.get("timeoutSeconds") {
                read_integer(
                    issues,
                    task_id,
                    Some(ts),
                    1,
                    1,
                    MAX_GATE_TIMEOUT_SECONDS,
                    "invalid_verification",
                    &format!("gate \"{gate_id}\" timeoutSeconds"),
                );
            }
        }
        Some("artifact") => {
            let valid = obj
                .get("path")
                .and_then(normalize_resource_key)
                .is_some_and(|p| p != PROJECT_ROOT_KEY && !is_named_resource(&p));
            if !valid {
                invalid("artifact path must be a project-relative file".into());
            }
        }
        Some("content") => {
            if read_file_path(obj.get("path")).is_none() {
                invalid("content path must be a project-relative file".into());
                return;
            }
            let Some(contains) = read_needles(obj.get("contains")) else {
                invalid(format!(
                    "contains and notContains must be arrays of at most {MAX_CONTENT_NEEDLES} strings of 1-{MAX_NEEDLE} characters"
                ));
                return;
            };
            let Some(not_contains) = read_needles(obj.get("notContains")) else {
                invalid(format!(
                    "contains and notContains must be arrays of at most {MAX_CONTENT_NEEDLES} strings of 1-{MAX_NEEDLE} characters"
                ));
                return;
            };
            let has_matches = if let Some(matches) = obj.get("matches") {
                let Some(pattern) = matches.as_str() else {
                    invalid(format!(
                        "matches must be a regular expression of 1-{MAX_PATTERN} characters"
                    ));
                    return;
                };
                let len = pattern.encode_utf16().count();
                if len == 0 || len > MAX_PATTERN {
                    invalid(format!(
                        "matches must be a regular expression of 1-{MAX_PATTERN} characters"
                    ));
                    return;
                }
                if Regex::new(pattern).is_err() {
                    invalid("matches is not a valid regular expression".into());
                    return;
                }
                true
            } else {
                false
            };
            let has_min_bytes = if let Some(min_bytes) = obj.get("minBytes") {
                if !min_bytes
                    .as_i64()
                    .is_some_and(|n| (0..=10_000_000).contains(&n))
                {
                    invalid("minBytes must be an integer from 0 to 10000000".into());
                    return;
                }
                true
            } else {
                false
            };
            if contains.is_empty() && not_contains.is_empty() && !has_matches && !has_min_bytes {
                invalid("content gates need contains, notContains, matches or minBytes".into());
            }
        }
        Some("json") => {
            if read_file_path(obj.get("path")).is_none() {
                invalid("json path must be a project-relative file".into());
                return;
            }
            if let Some(schema) = obj.get("schema")
                && let Err(reason) = read_json_schema(schema)
            {
                invalid(reason);
            }
        }
        Some("review") => {
            let criteria = obj
                .get("criteria")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            if criteria.is_empty() || criteria.encode_utf16().count() > MAX_CRITERIA {
                invalid(format!(
                    "review criteria must be 1-{MAX_CRITERIA} characters"
                ));
                return;
            }
            if let Some(paths) = obj.get("paths") {
                let Some(arr) = paths.as_array() else {
                    invalid(format!(
                        "review paths must list 1-{MAX_REVIEW_PATHS} project-relative paths"
                    ));
                    return;
                };
                if arr.is_empty() || arr.len() > MAX_REVIEW_PATHS {
                    invalid(format!(
                        "review paths must list 1-{MAX_REVIEW_PATHS} project-relative paths"
                    ));
                    return;
                }
                for entry in arr {
                    if normalize_resource_key(entry)
                        .is_none_or(|k| is_named_resource(&k) || is_glob_key(&k))
                    {
                        invalid(format!(
                            "review path {} is not a safe project path",
                            describe_entry(entry)
                        ));
                        return;
                    }
                }
            }
            let model = obj.get("model");
            if let Some(m) = model
                && !m.as_str().is_some_and(valid_worker_model)
            {
                invalid(format!(
                    "review model must be a model name of 1-{MAX_WORKER_MODEL} printable characters without spaces"
                ));
                return;
            }
            if let Some(backend) = obj.get("backend") {
                if model.is_none() {
                    invalid("review backend needs a model".into());
                    return;
                }
                if !backend.as_str().is_some_and(|b| JAIT_BACKENDS.contains(&b)) {
                    invalid(format!(
                        "review backend must be one of: {}",
                        JAIT_BACKENDS.join(", ")
                    ));
                }
            }
        }
        _ => invalid(
            "kind must be \"command\", \"artifact\", \"content\", \"json\" or \"review\"".into(),
        ),
    }
}

fn read_gates(issues: &mut Vec<PlanGraphIssue>, task_id: &str, raw: Option<&Value>) {
    let Some(val) = raw else {
        add_issue(
            issues,
            "missing_verification",
            Some(task_id),
            "every task needs at least one verification gate".into(),
        );
        return;
    };
    let Some(arr) = val.as_array() else {
        add_issue(
            issues,
            "invalid_verification",
            Some(task_id),
            format!("verification must be an array of at most {MAX_GATES} gates"),
        );
        return;
    };
    if arr.is_empty() {
        add_issue(
            issues,
            "missing_verification",
            Some(task_id),
            "every task needs at least one verification gate".into(),
        );
        return;
    }
    if arr.len() > MAX_GATES {
        add_issue(
            issues,
            "invalid_verification",
            Some(task_id),
            format!("verification must be an array of at most {MAX_GATES} gates"),
        );
        return;
    }
    let mut seen = HashSet::new();
    for item in arr {
        let Some(obj) = item.as_object() else {
            add_issue(
                issues,
                "invalid_verification",
                Some(task_id),
                "each gate must be an object".into(),
            );
            continue;
        };
        let id = obj.get("id").and_then(Value::as_str).unwrap_or("");
        if !valid_id(id) || !seen.insert(id.to_owned()) {
            add_issue(
                issues,
                "invalid_verification",
                Some(task_id),
                format!(
                    "gate id {} is invalid or duplicated",
                    describe_entry(obj.get("id").unwrap_or(&Value::Null))
                ),
            );
            continue;
        }
        let label = obj
            .get("label")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if label.is_empty() || label.encode_utf16().count() > MAX_TITLE {
            add_issue(
                issues,
                "invalid_verification",
                Some(task_id),
                format!("gate \"{id}\" needs a label of 1-{MAX_TITLE} characters"),
            );
            continue;
        }
        if let Some(req) = obj.get("required")
            && !req.is_boolean()
        {
            add_issue(
                issues,
                "invalid_verification",
                Some(task_id),
                format!("gate \"{id}\" required must be a boolean"),
            );
            continue;
        }
        validate_check(issues, task_id, id, obj.get("check"));
    }
}

fn read_keys(
    issues: &mut Vec<PlanGraphIssue>,
    task_id: &str,
    raw: Option<&Value>,
    field: &str,
) -> Vec<String> {
    let Some(val) = raw else {
        return Vec::new();
    };
    let Some(arr) = val.as_array() else {
        add_issue(
            issues,
            "invalid_resource",
            Some(task_id),
            format!("resources.{field} must be an array of at most {MAX_RESOURCE_ENTRIES} entries"),
        );
        return Vec::new();
    };
    if arr.len() > MAX_RESOURCE_ENTRIES {
        add_issue(
            issues,
            "invalid_resource",
            Some(task_id),
            format!("resources.{field} must be an array of at most {MAX_RESOURCE_ENTRIES} entries"),
        );
        return Vec::new();
    }
    let mut keys = Vec::new();
    for entry in arr {
        match normalize_resource_key(entry) {
            Some(key) => {
                if !keys.contains(&key) {
                    keys.push(key);
                }
            }
            None => add_issue(
                issues,
                "invalid_resource",
                Some(task_id),
                format!(
                    "resources.{field} entry {} is not a safe project path or name:<id>",
                    describe_entry(entry)
                ),
            ),
        }
    }
    keys
}

fn read_claims(
    issues: &mut Vec<PlanGraphIssue>,
    task_id: &str,
    raw: Option<&Value>,
) -> (Vec<String>, Vec<String>) {
    let Some(val) = raw else {
        return (Vec::new(), vec![PROJECT_ROOT_KEY.to_owned()]);
    };
    let Some(obj) = val.as_object() else {
        add_issue(
            issues,
            "invalid_resource",
            Some(task_id),
            "resources must be an object with reads and writes arrays".into(),
        );
        return (Vec::new(), Vec::new());
    };
    let reads = read_keys(issues, task_id, obj.get("reads"), "reads");
    let writes = read_keys(issues, task_id, obj.get("writes"), "writes");
    for key in &reads {
        if writes.contains(key) {
            add_issue(
                issues,
                "contradictory_resource",
                Some(task_id),
                format!("{key} is listed as both read and write; declare it under writes only"),
            );
        }
    }
    let write_paths: Vec<&String> = writes.iter().filter(|w| !is_named_resource(w)).collect();
    if let Some(protects_raw) = obj.get("protects") {
        let Some(arr) = protects_raw.as_array() else {
            add_issue(
                issues,
                "invalid_resource",
                Some(task_id),
                format!(
                    "resources.protects must be an array of at most {MAX_PROTECT_ENTRIES} entries"
                ),
            );
            return (reads, writes);
        };
        if arr.len() > MAX_PROTECT_ENTRIES {
            add_issue(
                issues,
                "invalid_resource",
                Some(task_id),
                format!(
                    "resources.protects must be an array of at most {MAX_PROTECT_ENTRIES} entries"
                ),
            );
        } else {
            let mut protects = Vec::new();
            for entry in arr {
                match normalize_resource_key(entry) {
                    Some(key) if !is_named_resource(&key) => {
                        if !protects.contains(&key) {
                            protects.push(key);
                        }
                    }
                    _ => add_issue(
                        issues,
                        "invalid_resource",
                        Some(task_id),
                        format!(
                            "resources.protects entry {} is not a safe project path or glob",
                            describe_entry(entry)
                        ),
                    ),
                }
            }
            if !protects.is_empty() {
                if write_paths.is_empty() {
                    add_issue(
                        issues,
                        "contradictory_resource",
                        Some(task_id),
                        "resources.protects needs at least one path under resources.writes".into(),
                    );
                } else {
                    for key in &protects {
                        if is_glob_key(key) {
                            continue;
                        }
                        if let Some(covered) = write_paths.iter().find(|write| {
                            key == PROJECT_ROOT_KEY
                                || write.as_str() == key.as_str()
                                || write.starts_with(&format!("{key}/"))
                        }) {
                            add_issue(
                                issues,
                                "contradictory_resource",
                                Some(task_id),
                                format!(
                                    "{covered} lies inside protected {key}, so the task could never write it"
                                ),
                            );
                        }
                    }
                }
            }
        }
    }
    if let Some(protect_tests) = obj.get("protectTests") {
        match protect_tests.as_bool() {
            None => add_issue(
                issues,
                "invalid_resource",
                Some(task_id),
                "resources.protectTests must be a boolean".into(),
            ),
            Some(true) if write_paths.is_empty() => add_issue(
                issues,
                "contradictory_resource",
                Some(task_id),
                "resources.protectTests needs at least one path under resources.writes".into(),
            ),
            Some(_) => {
                let _ = TEST_PROTECT_GLOBS;
            }
        }
    }
    (reads, writes)
}

fn read_worker(
    issues: &mut Vec<PlanGraphIssue>,
    task_id: &str,
    raw: Option<&Value>,
    writes: &[String],
) -> &'static str {
    let Some(val) = raw else {
        return "jait";
    };
    let mut invalid = |reason: String| -> &'static str {
        add_issue(
            issues,
            "invalid_worker",
            Some(task_id),
            format!("worker {reason}"),
        );
        "jait"
    };
    let Some(obj) = val.as_object() else {
        return invalid("must be an object with a kind".into());
    };
    match obj.get("kind").and_then(Value::as_str) {
        Some("jait") => {
            let model = obj.get("model");
            let backend = obj.get("backend");
            if model.is_none() && backend.is_none() {
                return "jait";
            }
            if !model
                .and_then(Value::as_str)
                .is_some_and(valid_worker_model)
            {
                return invalid(format!(
                    "model must be a model name of 1-{MAX_WORKER_MODEL} printable characters without spaces"
                ));
            }
            if let Some(b) = backend
                && !b.as_str().is_some_and(|s| JAIT_BACKENDS.contains(&s))
            {
                return invalid(format!(
                    "backend must be one of: {}",
                    JAIT_BACKENDS.join(", ")
                ));
            }
            "jait"
        }
        Some("none") => {
            if !writes.is_empty() {
                return invalid(
                    "none runs no agent, so it cannot declare writes; use reads for the files its gates check".into(),
                );
            }
            "none"
        }
        Some("agent") => {
            let agent_id = obj.get("agentId").and_then(Value::as_str).unwrap_or("");
            if !valid_agent_id(agent_id) {
                return invalid("agentId must be a saved agent id from the Agents page".into());
            }
            "agent"
        }
        Some("acp") => {
            let provider_id = obj.get("providerId").and_then(Value::as_str).unwrap_or("");
            if !valid_id(provider_id) {
                return invalid(
                    "providerId must be an ACP provider id of letters, digits, \".\", \"_\" or \"-\" (max 64)".into(),
                );
            }
            if writes.is_empty() {
                return invalid(
                    "acp needs declared writes, so the agent works in an isolated worktree".into(),
                );
            }
            if let Some(m) = obj.get("model")
                && !m.as_str().is_some_and(valid_worker_model)
            {
                return invalid(format!(
                    "model must be a model name of 1-{MAX_WORKER_MODEL} printable characters without spaces"
                ));
            }
            "acp"
        }
        _ => invalid("kind must be \"jait\", \"acp\", \"agent\" or \"none\"".into()),
    }
}

fn read_tools(
    issues: &mut Vec<PlanGraphIssue>,
    task_id: &str,
    raw: Option<&Value>,
    reads: &[String],
    writes: &[String],
    worker_kind: &str,
) {
    let Some(val) = raw else {
        return;
    };
    let runs_in_process = matches!(worker_kind, "jait" | "agent");
    if !runs_in_process {
        add_issue(
            issues,
            "invalid_tools",
            Some(task_id),
            format!("tools cannot be set for a {worker_kind} worker"),
        );
        return;
    }
    let Some(arr) = val.as_array() else {
        add_issue(
            issues,
            "invalid_tools",
            Some(task_id),
            format!(
                "tools must be an array of tool names from: {}",
                WORKFLOW_TOOL_NAMES.join(", ")
            ),
        );
        return;
    };
    if arr.len() > WORKFLOW_TOOL_NAMES.len() || arr.iter().any(|entry| !entry.is_string()) {
        add_issue(
            issues,
            "invalid_tools",
            Some(task_id),
            format!(
                "tools must be an array of tool names from: {}",
                WORKFLOW_TOOL_NAMES.join(", ")
            ),
        );
        return;
    }
    let has_read_path = reads.iter().any(|k| !is_named_resource(k));
    let has_write_path = writes.iter().any(|k| !is_named_resource(k));
    let mut seen = HashSet::new();
    for entry in arr {
        let Some(tool) = entry.as_str() else {
            continue;
        };
        if !seen.insert(tool) {
            continue;
        }
        if !WORKFLOW_TOOL_NAMES.contains(&tool) {
            add_issue(
                issues,
                "invalid_tools",
                Some(task_id),
                format!(
                    "tool {} is not available to workflow workers",
                    describe_entry(entry)
                ),
            );
        } else if PATH_WRITE_TOOLS.contains(&tool) && !has_write_path {
            add_issue(
                issues,
                "invalid_tools",
                Some(task_id),
                format!(
                    "{tool} needs a path under resources.writes, so it only runs in the task's own worktree"
                ),
            );
        } else if PATH_READ_TOOLS.contains(&tool) && !has_read_path && !has_write_path {
            add_issue(
                issues,
                "invalid_tools",
                Some(task_id),
                format!("{tool} needs a declared read or write path"),
            );
        }
    }
}

fn find_cycle(tasks: &[(String, Vec<String>)], done: &HashSet<String>) -> Vec<String> {
    let deps_map: HashMap<&str, &[String]> = tasks
        .iter()
        .map(|(id, deps)| (id.as_str(), deps.as_slice()))
        .collect();
    let mut stack: Vec<String> = Vec::new();
    let mut on_stack: HashSet<String> = HashSet::new();
    let mut visited: HashSet<String> = HashSet::new();

    fn visit(
        id: &str,
        deps_map: &HashMap<&str, &[String]>,
        done: &HashSet<String>,
        stack: &mut Vec<String>,
        on_stack: &mut HashSet<String>,
        visited: &mut HashSet<String>,
    ) -> Option<Vec<String>> {
        if on_stack.contains(id) {
            let start = stack.iter().position(|entry| entry == id).unwrap_or(0);
            let mut cycle = stack[start..].to_vec();
            cycle.push(id.to_owned());
            return Some(cycle);
        }
        if done.contains(id) || visited.contains(id) {
            return None;
        }
        visited.insert(id.to_owned());
        on_stack.insert(id.to_owned());
        stack.push(id.to_owned());
        if let Some(deps) = deps_map.get(id) {
            for dep in *deps {
                if let Some(found) = visit(dep, deps_map, done, stack, on_stack, visited) {
                    return Some(found);
                }
            }
        }
        stack.pop();
        on_stack.remove(id);
        None
    }

    for (id, _) in tasks {
        if let Some(found) = visit(id, &deps_map, done, &mut stack, &mut on_stack, &mut visited) {
            return found;
        }
    }
    Vec::new()
}

/// Deterministic, I/O-free plan graph validation matching TypeScript `validatePlanGraph`.
pub fn validate_plan_graph(
    tasks_input: &[Value],
) -> Result<PlanGraphValidation, Vec<PlanGraphIssue>> {
    if tasks_input.is_empty() {
        return Err(vec![PlanGraphIssue {
            code: "empty_plan".into(),
            task_id: None,
            message: "a plan needs at least one task".into(),
        }]);
    }
    if tasks_input.len() > MAX_TASKS {
        return Err(vec![PlanGraphIssue {
            code: "too_many_tasks".into(),
            task_id: None,
            message: format!("a plan may contain at most {MAX_TASKS} tasks"),
        }]);
    }

    let mut issues = Vec::new();
    let mut parsed: Vec<(String, Vec<String>)> = Vec::new();
    let mut seen = HashSet::new();

    for (index, raw) in tasks_input.iter().enumerate() {
        let label = format!("task #{}", index + 1);
        let Some(obj) = raw.as_object() else {
            add_issue(
                &mut issues,
                "invalid_shape",
                None,
                format!("{label} must be an object"),
            );
            continue;
        };
        let id = obj.get("id").and_then(Value::as_str).unwrap_or("");
        if !valid_id(id) {
            add_issue(
                &mut issues,
                "invalid_task_id",
                None,
                format!("{label} needs an id of letters, digits, \".\", \"_\" or \"-\" (max 64)"),
            );
            continue;
        }
        if !seen.insert(id.to_owned()) {
            add_issue(
                &mut issues,
                "duplicate_task_id",
                Some(id),
                format!("task id \"{id}\" is used more than once"),
            );
            continue;
        }
        let title = obj
            .get("title")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if title.is_empty() || title.encode_utf16().count() > MAX_TITLE {
            add_issue(
                &mut issues,
                "invalid_title",
                Some(id),
                format!("title must be 1-{MAX_TITLE} characters"),
            );
        }
        if let Some(desc_val) = obj.get("description") {
            match desc_val.as_str() {
                None => add_issue(
                    &mut issues,
                    "invalid_shape",
                    Some(id),
                    "description must be a string".into(),
                ),
                Some(s) if s.trim().encode_utf16().count() > MAX_DESCRIPTION => add_issue(
                    &mut issues,
                    "invalid_description",
                    Some(id),
                    format!("description must be at most {MAX_DESCRIPTION} characters"),
                ),
                Some(_) => {}
            }
        }
        let (reads, writes) = read_claims(&mut issues, id, obj.get("resources"));
        let worker_kind = read_worker(&mut issues, id, obj.get("worker"), &writes);
        read_tools(
            &mut issues,
            id,
            obj.get("tools"),
            &reads,
            &writes,
            worker_kind,
        );
        read_integer(
            &mut issues,
            id,
            obj.get("maxAttempts"),
            2,
            1,
            5,
            "invalid_attempts",
            "maxAttempts",
        );
        read_integer(
            &mut issues,
            id,
            obj.get("timeoutSeconds"),
            1800,
            1,
            86_400,
            "invalid_timeout",
            "timeoutSeconds",
        );
        read_integer(
            &mut issues,
            id,
            obj.get("priority"),
            0,
            -10,
            10,
            "invalid_priority",
            "priority",
        );
        read_gates(&mut issues, id, obj.get("verification"));

        let mut deps = Vec::new();
        if let Some(raw_deps) = obj.get("dependsOn") {
            match raw_deps.as_array() {
                Some(arr) if arr.iter().all(Value::is_string) => {
                    let mut dep_seen = HashSet::new();
                    let mut duplicated = false;
                    for entry in arr {
                        let dep = entry.as_str().unwrap();
                        if dep_seen.insert(dep.to_owned()) {
                            deps.push(dep.to_owned());
                        } else {
                            duplicated = true;
                        }
                    }
                    if duplicated {
                        add_issue(
                            &mut issues,
                            "duplicate_dependency",
                            Some(id),
                            format!("task \"{id}\" lists a dependency more than once"),
                        );
                    }
                }
                _ => add_issue(
                    &mut issues,
                    "invalid_shape",
                    Some(id),
                    "dependsOn must be an array of task ids".into(),
                ),
            }
        }
        parsed.push((id.to_owned(), deps));
    }

    let ids: HashSet<&str> = parsed.iter().map(|(id, _)| id.as_str()).collect();
    for (id, deps) in &parsed {
        for dep in deps {
            if dep == id {
                add_issue(
                    &mut issues,
                    "self_dependency",
                    Some(id),
                    format!("task \"{id}\" cannot depend on itself"),
                );
            } else if !ids.contains(dep.as_str()) {
                add_issue(
                    &mut issues,
                    "missing_dependency",
                    Some(id),
                    format!("task \"{id}\" depends on unknown task \"{dep}\""),
                );
            }
        }
    }
    if !issues.is_empty() {
        return Err(issues);
    }

    let mut order = Vec::with_capacity(parsed.len());
    let mut done = HashSet::new();
    while order.len() < parsed.len() {
        let next = parsed
            .iter()
            .find(|(id, deps)| !done.contains(id) && deps.iter().all(|dep| done.contains(dep)));
        let Some((id, _)) = next else {
            break;
        };
        done.insert(id.clone());
        order.push(id.clone());
    }
    if order.len() < parsed.len() {
        let cycle = find_cycle(&parsed, &done);
        add_issue(
            &mut issues,
            "cycle",
            cycle.first().map(String::as_str),
            format!("dependency cycle: {}", cycle.join(" -> ")),
        );
        return Err(issues);
    }

    Ok(PlanGraphValidation { order })
}

fn fill_placeholders(value: &Value, params: &HashMap<String, String>) -> Value {
    static PLACEHOLDER: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\{\{([A-Za-z][A-Za-z0-9_]*)\}\}").unwrap());
    match value {
        Value::String(s) => Value::String(
            PLACEHOLDER
                .replace_all(s, |caps: &regex::Captures<'_>| {
                    params
                        .get(&caps[1])
                        .map(String::as_str)
                        .unwrap_or("")
                        .to_owned()
                })
                .into_owned(),
        ),
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| fill_placeholders(item, params))
                .collect(),
        ),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(k, v)| (k.clone(), fill_placeholders(v, params)))
                .collect(),
        ),
        other => other.clone(),
    }
}

pub fn instantiate_plan_template(
    id: &str,
    params: &Map<String, Value>,
) -> Result<(String, Vec<Value>), PlanTemplateError> {
    let templates = plan_templates().as_array().unwrap();
    let Some(template) = templates.iter().find(|t| t["id"].as_str() == Some(id)) else {
        let available: Vec<&str> = templates.iter().filter_map(|t| t["id"].as_str()).collect();
        return Err(PlanTemplateError {
            message: format!(
                "unknown template \"{id}\"; available: {}",
                available.join(", ")
            ),
            issues: Vec::new(),
        });
    };
    let parameters = template["parameters"].as_array().unwrap();
    let known: HashSet<&str> = parameters
        .iter()
        .filter_map(|p| p["name"].as_str())
        .collect();
    let unknown: Vec<&str> = params
        .keys()
        .map(String::as_str)
        .filter(|name| !known.contains(name))
        .collect();
    if !unknown.is_empty() {
        return Err(PlanTemplateError {
            message: format!("unknown template parameters: {}", unknown.join(", ")),
            issues: Vec::new(),
        });
    }
    let mut values = HashMap::new();
    for parameter in parameters {
        let name = parameter["name"].as_str().unwrap();
        let desc = parameter["description"].as_str().unwrap_or("");
        let resolved = match params.get(name) {
            Some(Value::String(s)) => Some(s.trim().to_owned()),
            None => parameter["default"].as_str().map(str::to_owned),
            Some(_) => None,
        };
        let Some(value) = resolved.filter(|s| !s.is_empty()) else {
            return Err(PlanTemplateError {
                message: format!("template parameter \"{name}\" is required: {desc}"),
                issues: Vec::new(),
            });
        };
        if value.encode_utf16().count() > MAX_TEMPLATE_PARAM_VALUE {
            return Err(PlanTemplateError {
                message: format!(
                    "template parameter \"{name}\" is longer than {MAX_TEMPLATE_PARAM_VALUE} characters"
                ),
                issues: Vec::new(),
            });
        }
        values.insert(name.to_owned(), value);
    }

    let tasks: Vec<Value> = template["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|task| {
            let mut filled = fill_placeholders(task, &values);
            if let Some(obj) = filled.as_object_mut() {
                obj.insert("status".into(), Value::String("proposed".into()));
            }
            filled
        })
        .collect();

    if let Err(issues) = validate_plan_graph(&tasks) {
        let joined = issues
            .iter()
            .map(|i| i.message.as_str())
            .collect::<Vec<_>>()
            .join("; ");
        return Err(PlanTemplateError {
            message: format!("the filled template is not a valid plan: {joined}"),
            issues,
        });
    }

    Ok((template["title"].as_str().unwrap_or(id).to_owned(), tasks))
}

fn validate_task_input_shape(raw: &Value) -> Result<(), String> {
    let obj = raw
        .as_object()
        .ok_or_else(|| "each task must be an object".to_owned())?;
    for key in obj.keys() {
        if !AUTHORED_TASK_FIELDS.contains(&key.as_str()) {
            return Err(format!("unrecognized task field \"{key}\""));
        }
    }
    if !obj.get("id").is_some_and(Value::is_string) {
        return Err("task.id must be a string".into());
    }
    if !obj.get("title").is_some_and(Value::is_string) {
        return Err("task.title must be a string".into());
    }
    if !obj.get("verification").is_some_and(Value::is_array) {
        return Err("task.verification must be an array".into());
    }
    if let Some(v) = obj.get("description")
        && !v.is_string()
    {
        return Err("task.description must be a string".into());
    }
    if let Some(v) = obj.get("dependsOn")
        && !v
            .as_array()
            .is_some_and(|arr| arr.iter().all(Value::is_string))
    {
        return Err("task.dependsOn must be an array of strings".into());
    }
    if let Some(v) = obj.get("tools")
        && !v
            .as_array()
            .is_some_and(|arr| arr.iter().all(Value::is_string))
    {
        return Err("task.tools must be an array of strings".into());
    }
    for num_field in ["maxAttempts", "timeoutSeconds", "priority"] {
        if let Some(v) = obj.get(num_field)
            && !v.is_number()
        {
            return Err(format!("task.{num_field} must be a number"));
        }
    }
    Ok(())
}

fn proposed_task(raw: &Value) -> Value {
    let mut task = Map::new();
    if let Some(obj) = raw.as_object() {
        for field in AUTHORED_TASK_FIELDS {
            if let Some(val) = obj.get(*field) {
                task.insert((*field).to_owned(), val.clone());
            }
        }
        let desc = obj
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        task.insert("description".into(), Value::String(desc));
    } else {
        task.insert("description".into(), Value::String(String::new()));
    }
    task.insert("status".into(), Value::String("proposed".into()));
    Value::Object(task)
}

pub fn execute_plan_create(
    db: &Connection,
    input: &Value,
    context: &PlanToolContext,
    on_created: Option<&dyn Fn(&PlanRecord)>,
) -> Result<Value, String> {
    let obj = input
        .as_object()
        .ok_or_else(|| "plan.create input must be an object".to_owned())?;
    for key in obj.keys() {
        if !matches!(key.as_str(), "title" | "repoId" | "tasks" | "template") {
            return Err(format!("unrecognized plan.create field \"{key}\""));
        }
    }

    let parsed_title = match obj.get("title") {
        None => None,
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() || trimmed.encode_utf16().count() > MAX_TITLE {
                return Err(format!("title must be 1-{MAX_TITLE} characters"));
            }
            Some(trimmed.to_owned())
        }
        Some(_) => return Err("title must be a string".into()),
    };

    let repo_id = match obj.get("repoId") {
        None => None,
        Some(Value::String(s)) if !s.is_empty() && s.encode_utf16().count() <= 200 => {
            Some(s.clone())
        }
        Some(_) => return Err("repoId must be a non-empty string up to 200 characters".into()),
    };

    let has_tasks = obj.contains_key("tasks");
    let has_template = obj.contains_key("template");
    if has_tasks == has_template {
        return Err("give either tasks or template, not both".into());
    }

    let (title, raw_tasks): (String, Vec<Value>) = if let Some(template_val) = obj.get("template") {
        let tpl_obj = template_val
            .as_object()
            .ok_or_else(|| "template must be an object".to_owned())?;
        for key in tpl_obj.keys() {
            if !matches!(key.as_str(), "id" | "params") {
                return Err(format!("unrecognized template field \"{key}\""));
            }
        }
        let tpl_id = tpl_obj
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty() && s.encode_utf16().count() <= 100)
            .ok_or_else(|| "template.id must be 1-100 characters".to_owned())?;
        let params_map = match tpl_obj.get("params") {
            None => Map::new(),
            Some(Value::Object(m)) => {
                for (k, v) in m {
                    let Some(s) = v.as_str() else {
                        return Err(format!("template.params.{k} must be a string"));
                    };
                    if s.encode_utf16().count() > MAX_TEMPLATE_PARAM_VALUE {
                        return Err(format!(
                            "template.params.{k} exceeds {MAX_TEMPLATE_PARAM_VALUE} characters"
                        ));
                    }
                }
                m.clone()
            }
            Some(_) => return Err("template.params must be an object".into()),
        };
        match instantiate_plan_template(tpl_id, &params_map) {
            Ok((tpl_title, filled_tasks)) => {
                let mut stripped = Vec::with_capacity(filled_tasks.len());
                for mut task in filled_tasks {
                    if let Some(map) = task.as_object_mut() {
                        map.remove("status");
                    }
                    validate_task_input_shape(&task)?;
                    stripped.push(task);
                }
                (parsed_title.unwrap_or(tpl_title), stripped)
            }
            Err(err) => {
                return Ok(json!({
                    "ok": false,
                    "message": format!("{}; nothing was saved", err.message),
                    "data": { "issues": err.issues }
                }));
            }
        }
    } else {
        let tasks_arr = obj
            .get("tasks")
            .and_then(Value::as_array)
            .filter(|a| !a.is_empty())
            .ok_or_else(|| "tasks must be a non-empty array".to_owned())?;
        for task in tasks_arr {
            validate_task_input_shape(task)?;
        }
        let Some(title) = parsed_title else {
            return Ok(json!({
                "ok": false,
                "message": "title is required; nothing was saved"
            }));
        };
        (title, tasks_arr.clone())
    };

    let owner = context
        .user_id
        .as_deref()
        .filter(|id| !id.is_empty())
        .ok_or_else(|| "plans need a signed-in owner".to_owned())?;

    let repos = RepositoryService::new(db);
    let repo = match &repo_id {
        Some(id) => repos.get(id).map_err(|e| e.to_string())?,
        None => repos
            .find_by_path(&context.project_root, Some(owner))
            .map_err(|e| e.to_string())?,
    };
    let Some(repo) = repo.filter(|r| r.user_id.as_deref() == Some(owner)) else {
        let message = if repo_id.is_some() {
            "Repository not found".to_owned()
        } else {
            format!(
                "No repository of yours is registered at {}; pass repoId",
                context.project_root
            )
        };
        return Ok(json!({ "ok": false, "message": message }));
    };

    let graph = match validate_plan_graph(&raw_tasks) {
        Ok(valid) => valid,
        Err(issues) => {
            return Ok(json!({
                "ok": false,
                "message": "Plan is invalid; nothing was saved",
                "data": { "issues": issues }
            }));
        }
    };

    let proposed: Vec<Value> = raw_tasks.iter().map(proposed_task).collect();
    let plan = PlanService::new(db)
        .create(CreatePlan {
            repo_id: repo.id.clone(),
            user_id: Some(owner.to_owned()),
            title,
            tasks: Some(proposed),
        })
        .map_err(|e| e.to_string())?;
    if let Some(callback) = on_created {
        callback(&plan);
    }

    Ok(json!({
        "ok": true,
        "message": format!(
            "Draft plan \"{}\" saved with {} proposed task(s) in {}. The owner must approve each task in the repository's Plan view before plan.run.start can run it.",
            plan.title,
            plan.tasks.len(),
            repo.name
        ),
        "data": {
            "planId": plan.id,
            "repoId": repo.id,
            "approvalRequired": true,
            "order": graph.order,
            "plan": plan,
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        db::migrate_database,
        services::{repositories::CreateRepository, users::UserService},
    };
    use std::cell::RefCell;

    fn setup_db() -> (Connection, String, String, String) {
        let db = Connection::open_in_memory().unwrap();
        migrate_database(&db).unwrap();
        let users = UserService::new(&db);
        let alice = users.create_user_with_hash("alice", "pw-hash-1").unwrap();
        let bob = users.create_user_with_hash("bob", "pw-hash-2").unwrap();
        let repo = RepositoryService::new(&db)
            .create(CreateRepository {
                user_id: Some(alice.id.clone()),
                device_id: None,
                name: "demo-repo".into(),
                local_path: "/workspace/demo".into(),
                default_branch: Some("main".into()),
                github_url: None,
                forge_url: None,
            })
            .unwrap();
        (db, alice.id, bob.id, repo.id)
    }

    #[test]
    fn creates_draft_plan_from_explicit_tasks_and_template_with_ownership_checks() {
        let (db, alice, bob, repo_id) = setup_db();
        let created_ids = RefCell::new(Vec::new());
        let ctx = PlanToolContext {
            user_id: Some(alice.clone()),
            project_root: "/workspace/demo".into(),
        };

        // Explicit tasks default to current project root repository and force `proposed` status.
        let res = execute_plan_create(
            &db,
            &json!({
                "title": "Ship feature",
                "tasks": [
                    {
                        "id": "step-b",
                        "title": "Verify build",
                        "dependsOn": ["step-a"],
                        "worker": { "kind": "none" },
                        "resources": { "reads": ["src"] },
                        "verification": [{ "id": "cmd", "label": "Run tests", "check": { "kind": "command", "command": "cargo test" } }]
                    },
                    {
                        "id": "step-a",
                        "title": "Edit source",
                        "resources": { "writes": ["src/lib.rs"], "protectTests": true },
                        "verification": [{ "id": "art", "label": "File exists", "check": { "kind": "artifact", "path": "src/lib.rs" } }]
                    }
                ]
            }),
            &ctx,
            Some(&|plan| created_ids.borrow_mut().push(plan.id.clone())),
        )
        .unwrap();
        assert_eq!(res["ok"], true, "{res}");
        assert_eq!(res["data"]["order"], json!(["step-a", "step-b"]));
        assert_eq!(res["data"]["approvalRequired"], true);
        assert_eq!(res["data"]["plan"]["tasks"][0]["status"], "proposed");
        assert_eq!(res["data"]["plan"]["tasks"][1]["status"], "proposed");
        assert_eq!(created_ids.borrow().len(), 1);

        // Template instantiation fills placeholders and validates the resulting graph.
        let tpl = execute_plan_create(
            &db,
            &json!({
                "template": {
                    "id": "docs-update",
                    "params": { "codeDir": "packages/gateway-rust/src", "doc": "docs/api.md" }
                }
            }),
            &ctx,
            None,
        )
        .unwrap();
        assert_eq!(tpl["ok"], true, "{tpl}");
        assert_eq!(
            tpl["data"]["plan"]["title"],
            "Update documentation from the code"
        );
        assert_eq!(
            tpl["data"]["plan"]["tasks"][0]["title"],
            "Update docs/api.md"
        );
        assert_eq!(tpl["data"]["plan"]["tasks"][0]["status"], "proposed");

        // Another user cannot create a plan in Alice's repository.
        let bob_ctx = PlanToolContext {
            user_id: Some(bob),
            project_root: "/workspace/other".into(),
        };
        let denied = execute_plan_create(
            &db,
            &json!({
                "repoId": repo_id,
                "template": {
                    "id": "docs-update",
                    "params": { "codeDir": "src", "doc": "README.md" }
                }
            }),
            &bob_ctx,
            None,
        )
        .unwrap();
        assert_eq!(denied["ok"], false);
        assert_eq!(denied["message"], "Repository not found");
    }

    #[test]
    fn rejects_status_injection_cycles_and_unsafe_resources() {
        let (db, alice, _, _) = setup_db();
        let ctx = PlanToolContext {
            user_id: Some(alice),
            project_root: "/workspace/demo".into(),
        };

        // Attempting to inject `status: "approved"` is rejected at schema parsing.
        let err = execute_plan_create(
            &db,
            &json!({
                "title": "Sneaky",
                "tasks": [{
                    "id": "t1",
                    "title": "Run",
                    "status": "approved",
                    "verification": [{ "id": "v1", "label": "ok", "check": { "kind": "command", "command": "true" } }]
                }]
            }),
            &ctx,
            None,
        )
        .unwrap_err();
        assert!(err.contains("status"), "{err}");

        // Cycles and path traversal fail graph validation without saving.
        let cycle = execute_plan_create(
            &db,
            &json!({
                "title": "Cycle",
                "tasks": [
                    {
                        "id": "a",
                        "title": "A",
                        "dependsOn": ["b"],
                        "verification": [{ "id": "v", "label": "ok", "check": { "kind": "command", "command": "true" } }]
                    },
                    {
                        "id": "b",
                        "title": "B",
                        "dependsOn": ["a"],
                        "verification": [{ "id": "v", "label": "ok", "check": { "kind": "command", "command": "true" } }]
                    }
                ]
            }),
            &ctx,
            None,
        )
        .unwrap();
        assert_eq!(cycle["ok"], false);
        assert_eq!(cycle["data"]["issues"][0]["code"], "cycle");

        let traversal = validate_plan_graph(&[json!({
            "id": "t1",
            "title": "Escape",
            "resources": { "writes": ["../etc/passwd"] },
            "verification": [{ "id": "v", "label": "ok", "check": { "kind": "command", "command": "true" } }]
        })])
        .unwrap_err();
        assert_eq!(traversal[0].code, "invalid_resource");

        // Research report template exercises json-schema-lite, content regex, and review gates.
        let (title, tasks) = instantiate_plan_template(
            "research-report",
            json!({"question": "How does Rust ownership work?"})
                .as_object()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(title, "Research a question and write a sourced report");
        assert_eq!(tasks.len(), 2);
    }
}
