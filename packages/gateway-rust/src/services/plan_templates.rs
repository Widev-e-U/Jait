//! Instantiate the embedded plan catalog without creating plans or starting workers.
use crate::text::js_trim;
use regex::{Captures, Regex};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::{collections::HashMap, sync::LazyLock};

pub(crate) const CATALOG_JSON: &str = include_str!("plan-templates.json");
pub(crate) const MAX_PARAMETER_LENGTH: usize = 2000;

#[derive(Deserialize)]
struct Catalog {
    templates: Vec<Template>,
}

#[derive(Deserialize)]
struct Template {
    id: String,
    title: String,
    parameters: Vec<Parameter>,
    tasks: Vec<Value>,
}

#[derive(Deserialize)]
struct Parameter {
    name: String,
    description: String,
    default: Option<String>,
}

static CATALOG: LazyLock<Catalog> =
    LazyLock::new(|| serde_json::from_str(CATALOG_JSON).expect("valid embedded plan catalog"));
static PLACEHOLDER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\{\{([A-Za-z][A-Za-z0-9_]*)\}\}").expect("valid placeholder regex")
});
static NAMED_RESOURCE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^name:[A-Za-z0-9][A-Za-z0-9_.-]{0,63}$").expect("valid resource regex")
});

pub(crate) fn instantiate(id: &str, params: &Map<String, Value>) -> Result<Value, Value> {
    let error = |message: String| json!({"error": message, "issues": []});
    let template = CATALOG
        .templates
        .iter()
        .find(|template| template.id == id)
        .ok_or_else(|| {
            let ids = CATALOG
                .templates
                .iter()
                .map(|template| template.id.as_str())
                .collect::<Vec<_>>();
            error(format!(
                "unknown template \"{id}\"; available: {}",
                ids.join(", ")
            ))
        })?;
    let unknown = params
        .keys()
        .filter(|key| !template.parameters.iter().any(|p| p.name == **key))
        .map(String::as_str)
        .collect::<Vec<_>>();
    if !unknown.is_empty() {
        return Err(error(format!(
            "unknown template parameters: {}",
            unknown.join(", ")
        )));
    }
    let mut values = HashMap::new();
    for parameter in &template.parameters {
        let name = parameter.name.as_str();
        let supplied = params.get(name).and_then(Value::as_str).map(js_trim);
        let Some(value) = supplied
            .or(parameter.default.as_deref())
            .filter(|value| !value.is_empty())
        else {
            return Err(error(format!(
                "template parameter \"{name}\" is required: {}",
                parameter.description
            )));
        };
        if value.encode_utf16().count() > MAX_PARAMETER_LENGTH {
            return Err(error(format!(
                "template parameter \"{name}\" is longer than {MAX_PARAMETER_LENGTH} characters"
            )));
        }
        values.insert(name, value);
    }
    let mut tasks = template.tasks.clone();
    let mut issues = Vec::new();
    for task in &mut tasks {
        fill(task, &values);
        task["status"] = json!("proposed");
        validate_filled_fields(task, &mut issues);
    }
    if !issues.is_empty() {
        let messages = issues
            .iter()
            .filter_map(|issue| issue["message"].as_str())
            .collect::<Vec<_>>()
            .join("; ");
        return Err(
            json!({"error": format!("the filled template is not a valid plan: {messages}"), "issues": issues}),
        );
    }
    Ok(json!({"title": template.title, "tasks": tasks}))
}

fn fill(value: &mut Value, params: &HashMap<&str, &str>) {
    match value {
        Value::String(text) => {
            *text = PLACEHOLDER
                .replace_all(text, |capture: &Captures<'_>| {
                    params.get(&capture[1]).copied().unwrap_or_default()
                })
                .into_owned();
        }
        Value::Array(items) => items.iter_mut().for_each(|item| fill(item, params)),
        Value::Object(object) => object.values_mut().for_each(|item| fill(item, params)),
        _ => {}
    }
}

pub(super) fn resource_key(input: &str) -> Option<String> {
    let value = js_trim(input);
    if value.is_empty() || value.encode_utf16().count() > 240 {
        return None;
    }
    if value.starts_with("name:") {
        return NAMED_RESOURCE.is_match(value).then(|| value.to_owned());
    }
    if value.starts_with('/') || value.contains(['\\', ':']) || value.bytes().any(|byte| byte < 32)
    {
        return None;
    }
    let segments = value
        .split('/')
        .filter(|part| !matches!(*part, "" | "."))
        .collect::<Vec<_>>();
    if segments.contains(&"..") {
        return None;
    }
    Some(if segments.is_empty() {
        ".".into()
    } else {
        segments.join("/")
    })
}

pub(super) fn describe(input: &str) -> String {
    let excerpt = String::from_utf16_lossy(&input.encode_utf16().take(80).collect::<Vec<_>>());
    serde_json::to_string(&excerpt).expect("serialize string")
}

// IDs, dependencies, workers, tool names and gate shapes are fixed catalog values.
// This validates the graph fields that the catalog allows parameters to change.
fn validate_filled_fields(task: &Value, issues: &mut Vec<Value>) {
    let id = task["id"].as_str().expect("catalog task id");
    let mut issue = |code: &str, message: String| {
        issues.push(json!({"code": code, "taskId": id, "message": message}));
    };
    let field_len = |key| {
        task[key]
            .as_str()
            .map(js_trim)
            .unwrap_or_default()
            .encode_utf16()
            .count()
    };
    if !(1..=200).contains(&field_len("title")) {
        issue("invalid_title", "title must be 1-200 characters".into());
    }
    if field_len("description") > 4000 {
        issue(
            "invalid_description",
            "description must be at most 4000 characters".into(),
        );
    }
    let mut keys = |field: &str| {
        let mut keys = Vec::new();
        for entry in task["resources"][field].as_array().into_iter().flatten() {
            let entry = entry.as_str().expect("catalog resource key");
            match resource_key(entry) {
                Some(key) if !keys.contains(&key) => keys.push(key),
                Some(_) => {}
                None => issue(
                    "invalid_resource",
                    format!(
                        "resources.{field} entry {} is not a safe project path or name:<id>",
                        describe(entry)
                    ),
                ),
            }
        }
        keys
    };
    let reads = keys("reads");
    let writes = keys("writes");
    for key in reads.iter().filter(|key| writes.contains(key)) {
        issue(
            "contradictory_resource",
            format!("{key} is listed as both read and write; declare it under writes only"),
        );
    }
    let has_path = |keys: &[String]| keys.iter().any(|key| !key.starts_with("name:"));
    let writes_path = has_path(&writes);
    if task["resources"]["protectTests"] == true && !writes_path {
        issue(
            "contradictory_resource",
            "resources.protectTests needs at least one path under resources.writes".into(),
        );
    }
    for tool in task["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        match tool {
            "file.write" | "file.patch" | "terminal.run" if !writes_path => issue(
                "invalid_tools",
                format!(
                    "{tool} needs a path under resources.writes, so it only runs in the task's own worktree"
                ),
            ),
            "file.read" | "file.list" | "file.stat" | "search"
                if !writes_path && !has_path(&reads) =>
            {
                issue(
                    "invalid_tools",
                    format!("{tool} needs a declared read or write path"),
                )
            }
            _ => {}
        }
    }
    for gate in task["verification"].as_array().into_iter().flatten() {
        let check = &gate["check"];
        let kind = check["kind"].as_str().expect("catalog gate kind");
        let invalid = match kind {
            "artifact" | "json" | "content" => {
                let valid = check["path"]
                    .as_str()
                    .and_then(resource_key)
                    .is_some_and(|path| {
                        path != "."
                            && !path.starts_with("name:")
                            && (kind == "artifact" || !path.contains(['*', '?']))
                    });
                (!valid).then(|| format!("{kind} path must be a project-relative file"))
            }
            "review" => {
                let criteria = check["criteria"].as_str().map(js_trim).unwrap_or_default();
                if !(1..=2000).contains(&criteria.encode_utf16().count()) {
                    Some("review criteria must be 1-2000 characters".into())
                } else {
                    check["paths"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .find(|path| {
                            resource_key(path).is_none_or(|key| {
                                key.starts_with("name:") || key.contains(['*', '?'])
                            })
                        })
                        .map(|path| {
                            format!("review path {} is not a safe project path", describe(path))
                        })
                }
            }
            "command" => {
                let command = check["command"].as_str().map(js_trim).unwrap_or_default();
                (!(1..=2000).contains(&command.encode_utf16().count()))
                    .then(|| "command must be 1-2000 characters".into())
            }
            _ => None,
        };
        if let Some(reason) = invalid {
            let gate_id = gate["id"].as_str().expect("catalog gate id");
            issue(
                "invalid_verification",
                format!("gate \"{gate_id}\": {reason}"),
            );
        }
    }
}
