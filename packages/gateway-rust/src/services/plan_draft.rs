//! Validate the authored plan while preserving its raw fields for the Plan view.
mod gates;

use super::{
    jait_models::JaitBackend,
    plan_dag::{topological_order, valid_task_id},
    plan_templates::{describe as quote_excerpt, resource_key},
};
use crate::text::js_trim;
use serde_json::{Value, json};
use std::collections::HashSet;

const MAX_TASKS: usize = 200;
const WORKFLOW_TOOLS: [&str; 11] = [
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

#[derive(Default)]
struct Claims {
    reads: Vec<String>,
    writes: Vec<String>,
}

type Issues = Vec<Value>;

fn issue(issues: &mut Issues, code: &str, task: Option<&str>, message: impl Into<String>) {
    issues.push(json!({"code":code,"taskId":task,"message":message.into()}));
}

pub(crate) fn validate(tasks: &[Value]) -> Result<Vec<String>, Issues> {
    let mut issues = Vec::new();
    if tasks.is_empty() {
        issue(
            &mut issues,
            "empty_plan",
            None,
            "a plan needs at least one task",
        );
    } else if tasks.len() > MAX_TASKS {
        issue(
            &mut issues,
            "too_many_tasks",
            None,
            format!("a plan may contain at most {MAX_TASKS} tasks"),
        );
    }
    if !issues.is_empty() {
        return Err(issues);
    }
    let mut ids = HashSet::new();
    let mut dependencies = Vec::with_capacity(tasks.len());
    for (index, task) in tasks.iter().enumerate() {
        let label = format!("task #{}", index + 1);
        let Some(task) = task.as_object() else {
            issue(
                &mut issues,
                "invalid_shape",
                None,
                format!("{label} must be an object"),
            );
            continue;
        };
        let id = task.get("id").and_then(Value::as_str).unwrap_or_default();
        if !valid_task_id(id) {
            issue(
                &mut issues,
                "invalid_task_id",
                None,
                format!("{label} needs an id of letters, digits, \".\", \"_\" or \"-\" (max 64)"),
            );
            continue;
        }
        if !ids.insert(id) {
            issue(
                &mut issues,
                "duplicate_task_id",
                Some(id),
                format!("task id \"{id}\" is used more than once"),
            );
            continue;
        }
        if !valid_trimmed(task.get("title"), 200) {
            issue(
                &mut issues,
                "invalid_title",
                Some(id),
                "title must be 1-200 characters",
            );
        }
        if let Some(description) = task.get("description") {
            match description.as_str() {
                None => issue(
                    &mut issues,
                    "invalid_shape",
                    Some(id),
                    "description must be a string",
                ),
                Some(text) if js_trim(text).encode_utf16().count() > 4000 => issue(
                    &mut issues,
                    "invalid_description",
                    Some(id),
                    "description must be at most 4000 characters",
                ),
                _ => {}
            }
        }
        let claims = read_claims(&mut issues, id, task.get("resources"));
        let worker = read_worker(&mut issues, id, task.get("worker"), &claims);
        dependencies.push((
            id,
            read_dependencies(&mut issues, id, task.get("dependsOn")),
        ));
        read_tools(&mut issues, id, task.get("tools"), &claims, worker);
        for (field, code, min, max) in [
            ("maxAttempts", "invalid_attempts", 1, 5),
            ("timeoutSeconds", "invalid_timeout", 1, 86400),
            ("priority", "invalid_priority", -10, 10),
        ] {
            if task
                .get(field)
                .is_some_and(|number| !is_integer(number, min, max))
            {
                issue(
                    &mut issues,
                    code,
                    Some(id),
                    format!("{field} must be an integer from {min} to {max}"),
                );
            }
        }
        gates::validate(&mut issues, id, task.get("verification"));
    }
    for (id, dependencies) in &dependencies {
        for dep in dependencies {
            if dep.as_str() == *id {
                issue(
                    &mut issues,
                    "self_dependency",
                    Some(id),
                    format!("task \"{id}\" cannot depend on itself"),
                );
            } else if !ids.contains(dep.as_str()) {
                issue(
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
    let dependency_refs = dependencies
        .iter()
        .map(|(id, deps)| (*id, deps.as_slice()))
        .collect::<Vec<_>>();
    topological_order(&dependency_refs).map_err(|cycle| {
        issue(
            &mut issues,
            "cycle",
            cycle.first().copied(),
            format!("dependency cycle: {}", cycle.join(" -> ")),
        );
        issues
    })
}

fn valid_trimmed(value: Option<&Value>, max: usize) -> bool {
    value
        .and_then(Value::as_str)
        .map(js_trim)
        .is_some_and(|text| !text.is_empty() && text.encode_utf16().count() <= max)
}

fn is_integer(value: &Value, min: i32, max: i32) -> bool {
    value
        .as_f64()
        .is_some_and(|n| n.fract() == 0.0 && (f64::from(min)..=f64::from(max)).contains(&n))
}

fn describe(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(text)) => quote_excerpt(text),
        Some(Value::Bool(_)) => "boolean".into(),
        Some(Value::Number(_)) => "number".into(),
        Some(_) => "object".into(),
        None => "undefined".into(),
    }
}

fn read_dependencies(issues: &mut Issues, id: &str, raw: Option<&Value>) -> Vec<String> {
    let Some(raw) = raw else {
        return Vec::new();
    };
    let Some(entries) = raw
        .as_array()
        .filter(|entries| entries.iter().all(Value::is_string))
    else {
        issue(
            issues,
            "invalid_shape",
            Some(id),
            "dependsOn must be an array of task ids",
        );
        return Vec::new();
    };
    let mut seen = HashSet::new();
    let deps = entries
        .iter()
        .filter_map(Value::as_str)
        .filter(|dep| seen.insert(*dep))
        .map(str::to_owned)
        .collect::<Vec<_>>();
    if deps.len() != entries.len() {
        issue(
            issues,
            "duplicate_dependency",
            Some(id),
            format!("task \"{id}\" lists a dependency more than once"),
        );
    }
    deps
}

fn read_claims(issues: &mut Issues, id: &str, raw: Option<&Value>) -> Claims {
    let Some(raw) = raw else {
        return Claims {
            reads: Vec::new(),
            writes: vec![".".into()],
        };
    };
    let Some(fields) = raw.as_object() else {
        issue(
            issues,
            "invalid_resource",
            Some(id),
            "resources must be an object with reads and writes arrays",
        );
        return Claims::default();
    };
    let reads = resource_entries(issues, id, "reads", fields.get("reads"));
    let writes = resource_entries(issues, id, "writes", fields.get("writes"));
    for read in reads.iter().filter(|read| writes.contains(read)) {
        issue(
            issues,
            "contradictory_resource",
            Some(id),
            format!("{read} is listed as both read and write; declare it under writes only"),
        );
    }
    let protects = resource_entries(issues, id, "protects", fields.get("protects"));
    let write_paths = writes
        .iter()
        .filter(|key| !key.starts_with("name:"))
        .collect::<Vec<_>>();
    if !protects.is_empty() && write_paths.is_empty() {
        issue(
            issues,
            "contradictory_resource",
            Some(id),
            "resources.protects needs at least one path under resources.writes",
        );
    }
    for key in protects.iter().filter(|key| !key.contains(['*', '?'])) {
        if let Some(path) = write_paths.iter().find(|write| {
            key == "."
                || write.as_str() == key.as_str()
                || write
                    .strip_prefix(key.as_str())
                    .is_some_and(|suffix| suffix.starts_with('/'))
        }) {
            issue(
                issues,
                "contradictory_resource",
                Some(id),
                format!("{path} lies inside protected {key}, so the task could never write it"),
            );
        }
    }
    match fields.get("protectTests") {
        Some(Value::Bool(true)) if write_paths.is_empty() => {
            issue(
                issues,
                "contradictory_resource",
                Some(id),
                "resources.protectTests needs at least one path under resources.writes",
            );
        }
        Some(value) if !value.is_boolean() => {
            issue(
                issues,
                "invalid_resource",
                Some(id),
                "resources.protectTests must be a boolean",
            );
        }
        _ => {}
    }
    Claims { reads, writes }
}

fn resource_entries(
    issues: &mut Issues,
    id: &str,
    field: &str,
    raw: Option<&Value>,
) -> Vec<String> {
    let Some(raw) = raw else {
        return Vec::new();
    };
    let protects = field == "protects";
    let limit = if protects { 50 } else { 100 };
    let Some(entries) = raw.as_array().filter(|entries| entries.len() <= limit) else {
        issue(
            issues,
            "invalid_resource",
            Some(id),
            format!("resources.{field} must be an array of at most {limit} entries"),
        );
        return Vec::new();
    };
    let mut keys = Vec::new();
    let expected = if protects { "glob" } else { "name:<id>" };
    for entry in entries {
        match entry
            .as_str()
            .and_then(resource_key)
            .filter(|key| !protects || !key.starts_with("name:"))
        {
            Some(key) if !keys.contains(&key) => keys.push(key),
            Some(_) => {}
            None => issue(
                issues,
                "invalid_resource",
                Some(id),
                format!(
                    "resources.{field} entry {} is not a safe project path or {expected}",
                    describe(Some(entry)),
                ),
            ),
        }
    }
    keys
}

fn read_worker(
    issues: &mut Issues,
    id: &str,
    raw: Option<&Value>,
    claims: &Claims,
) -> &'static str {
    let Some(raw) = raw else {
        return "jait";
    };
    let mut invalid = |reason: &str| {
        issue(
            issues,
            "invalid_worker",
            Some(id),
            format!("worker {reason}"),
        );
        "jait"
    };
    let Some(fields) = raw.as_object() else {
        return invalid("must be an object with a kind");
    };
    match fields.get("kind").and_then(Value::as_str) {
        Some("jait") => {
            if let Some(message) = model_error(fields.get("model"), fields.get("backend"), false) {
                return invalid(&message);
            }
            "jait"
        }
        Some("none") if claims.writes.is_empty() => "none",
        Some("none") => invalid(
            "none runs no agent, so it cannot declare writes; use reads for the files its gates check",
        ),
        Some("agent")
            if fields
                .get("agentId")
                .and_then(Value::as_str)
                .is_some_and(|id| {
                    id.len() <= 100
                        && id.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
                        && id
                            .bytes()
                            .all(|byte| byte.is_ascii_alphanumeric() || b"_.:-".contains(&byte))
                }) =>
        {
            "agent"
        }
        Some("agent") => invalid("agentId must be a saved agent id from the Agents page"),
        Some("acp") => {
            if !fields
                .get("providerId")
                .and_then(Value::as_str)
                .is_some_and(valid_task_id)
            {
                return invalid(
                    "providerId must be an ACP provider id of letters, digits, \".\", \"_\" or \"-\" (max 64)",
                );
            }
            if claims.writes.is_empty() {
                return invalid(
                    "acp needs declared writes, so the agent works in an isolated worktree",
                );
            }
            if let Some(message) = model_error(fields.get("model"), None, false) {
                return invalid(&message);
            }
            "acp"
        }
        _ => invalid("kind must be \"jait\", \"acp\", \"agent\" or \"none\""),
    }
}

pub(super) fn model_error(
    model: Option<&Value>,
    backend: Option<&Value>,
    review: bool,
) -> Option<String> {
    if model.is_none() && backend.is_none() {
        return None;
    }
    if review && model.is_none() {
        return Some("review backend needs a model".into());
    }
    let prefix = if review { "review " } else { "" };
    if !model.and_then(Value::as_str).is_some_and(|name| {
        (1..=200).contains(&name.len()) && name.bytes().all(|byte| (33..=126).contains(&byte))
    }) {
        return Some(format!(
            "{prefix}model must be a model name of 1-200 printable characters without spaces"
        ));
    }
    if let Some(backend) = backend
        && !JaitBackend::ALL
            .iter()
            .any(|value| backend == value.as_str())
    {
        let names = JaitBackend::ALL.map(JaitBackend::as_str).join(", ");
        return Some(format!("{prefix}backend must be one of: {names}"));
    }
    None
}

fn read_tools(issues: &mut Issues, id: &str, raw: Option<&Value>, claims: &Claims, worker: &str) {
    let Some(raw) = raw else {
        return;
    };
    if !matches!(worker, "jait" | "agent") {
        issue(
            issues,
            "invalid_tools",
            Some(id),
            format!("tools cannot be set for a {worker} worker"),
        );
        return;
    }
    let Some(tools) = raw
        .as_array()
        .filter(|tools| tools.len() <= WORKFLOW_TOOLS.len() && tools.iter().all(Value::is_string))
    else {
        issue(
            issues,
            "invalid_tools",
            Some(id),
            format!(
                "tools must be an array of tool names from: {}",
                WORKFLOW_TOOLS.join(", ")
            ),
        );
        return;
    };
    let has_write = claims.writes.iter().any(|key| !key.starts_with("name:"));
    let has_read = has_write || claims.reads.iter().any(|key| !key.starts_with("name:"));
    let mut seen = HashSet::new();
    for tool in tools
        .iter()
        .filter_map(Value::as_str)
        .filter(|tool| seen.insert(*tool))
    {
        if !WORKFLOW_TOOLS.contains(&tool) {
            let quoted = quote_excerpt(tool);
            issue(
                issues,
                "invalid_tools",
                Some(id),
                format!("tool {quoted} is not available to workflow workers"),
            );
        } else if !has_write && matches!(tool, "file.write" | "file.patch" | "terminal.run") {
            issue(
                issues,
                "invalid_tools",
                Some(id),
                format!(
                    "{tool} needs a path under resources.writes, so it only runs in the task's own worktree"
                ),
            );
        } else if !has_read && matches!(tool, "file.read" | "file.list" | "file.stat" | "search") {
            issue(
                issues,
                "invalid_tools",
                Some(id),
                format!("{tool} needs a declared read or write path"),
            );
        }
    }
}
