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
        let value = match params.get(name) {
            Some(raw) => raw.as_str().map(js_trim),
            None => parameter.default.as_deref(),
        };
        let Some(value) = value.filter(|value| !value.is_empty()) else {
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

fn resource_key(input: &str) -> Option<String> {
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

fn describe(input: &str) -> String {
    let mut excerpt = String::new();
    for unit in char::decode_utf16(input.encode_utf16().take(80)) {
        match unit {
            Ok(character) => excerpt.push(character),
            Err(error) => {
                // A truncation can leave a lone high surrogate. JSON.stringify escapes it.
                let mut quoted = serde_json::to_string(&excerpt).expect("serialize string");
                quoted.pop();
                return format!("{quoted}\\u{:04x}\"", error.unpaired_surrogate());
            }
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    // Each case carries the exact input the production reference received.
    // Instantiation validates tasks but never runs their commands.
    static REFERENCE: LazyLock<Value> = LazyLock::new(|| {
        let output = std::process::Command::new("bun")
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .args(["--no-env-file", "-e", r#"
                import {PLAN_TEMPLATES, instantiatePlanTemplate, PlanTemplateError}
                    from '../gateway/src/services/orchestration/templates.ts';
                const cases = [];
                function run(id, params) {
                    let result;
                    try { result = instantiatePlanTemplate(id, params); }
                    catch (e) {
                        if (!(e instanceof PlanTemplateError)) throw e;
                        result = {error:e.message, issues:e.issues};
                    }
                    cases.push({id, params, result});
                }
                const values = {
                    source:' src/{{target}}.ts ', target:'src/new.rs', testCommand:'test $1',
                    sourceDir:'src', feature:'Add CSV export', testFile:'tests/export.ts',
                    bug:'Empty input throws', question:'Why now? 🌟', codeDir:'src/api', doc:'docs/api.md'
                };
                for (const {id,parameters} of PLAN_TEMPLATES) {
                    const required = Object.fromEntries(parameters.filter(p=>p.default===undefined).map(p=>[p.name,values[p.name]]));
                    run(id,required);
                    run(id,{...required,unknown:'extra'});
                    for (const p of parameters) {
                        const name = p.name;
                        for (const value of [null, 3, ' \t ', '\uFEFFsafe/value\uFEFF', '😀'.repeat(1001)]) {
                            run(id,{...required,[name]:value});
                        }
                        if (p.default===undefined) {
                            const missing = {...required}; delete missing[name]; run(id,missing);
                        }
                    }
                }
                for (const doc of ['../outside','/root','src','./src/.','dir\\file','docs/*','name:report','.', 'd'.repeat(79)+'😀'+'d'.repeat(161)]) {
                    run('docs-update',{doc, codeDir:'src'});
                }
                run('code-migration',{source:'lib',target:'lib',testCommand:'test'});
                run('code-migration',{source:'lib',target:'name:writer',testCommand:'test'});
                run('code-migration',{source:'lib',target:'src/ok',testCommand:'😀'.repeat(1000)});
                run('absent',{});
                console.log(JSON.stringify({templates:PLAN_TEMPLATES,cases}));
            "#])
            .output()
            .expect("Bun is required for the plan template comparison");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).expect("plan template reference data")
    });

    #[cfg_attr(
        not(feature = "reference-tests"),
        ignore = "manual TypeScript comparison"
    )]
    #[test]
    fn embedded_template_catalog_matches_the_current_typescript_definitions() {
        let embedded: Value = serde_json::from_str(CATALOG_JSON).unwrap();
        assert_eq!(embedded["templates"], REFERENCE["templates"]);
    }

    #[cfg_attr(
        not(feature = "reference-tests"),
        ignore = "manual TypeScript comparison"
    )]
    #[test]
    fn every_template_preserves_defaults_literals_and_proposed_tasks() {
        let mut ids = std::collections::BTreeSet::new();
        for case in REFERENCE["cases"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|case| case["result"].get("tasks").is_some())
        {
            let id = case["id"].as_str().unwrap();
            let tasks = instantiate(id, case["params"].as_object().unwrap()).unwrap();
            assert_eq!(tasks, case["result"], "{id}");
            assert!(
                tasks["tasks"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|task| task["status"] == "proposed")
            );
            ids.insert(id);
        }
        assert_eq!(ids.len(), CATALOG.templates.len());
    }

    #[cfg_attr(
        not(feature = "reference-tests"),
        ignore = "manual TypeScript comparison"
    )]
    #[test]
    fn invalid_template_fields_preserve_reference_issues_and_order() {
        let mut rejected = 0;
        for case in REFERENCE["cases"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|case| case["result"].get("error").is_some())
        {
            let id = case["id"].as_str().unwrap();
            let error = instantiate(id, case["params"].as_object().unwrap()).unwrap_err();
            assert_eq!(error, case["result"], "{} {:?}", id, case["params"]);
            rejected += 1;
        }
        assert!(rejected > 75);
    }

    #[test]
    fn template_defaults_apply_only_to_omitted_parameters() {
        let mut params = Map::from_iter([
            ("source".into(), json!("src/old.ts")),
            ("target".into(), json!("src/new.rs")),
            ("testCommand".into(), json!("bun test")),
        ]);
        let plan = instantiate("code-migration", &params).unwrap();
        assert_eq!(
            plan["tasks"][0]["resources"]["reads"],
            json!(["src/old.ts", "tests"])
        );

        params.insert("tests".into(), json!("\u{feff} spec \u{feff}"));
        let plan = instantiate("code-migration", &params).unwrap();
        assert_eq!(
            plan["tasks"][0]["resources"]["reads"],
            json!(["src/old.ts", "spec"])
        );

        for invalid in [Value::Null, json!(42), json!(" \t"), json!([])] {
            params.insert("tests".into(), invalid);
            let error = instantiate("code-migration", &params).unwrap_err();
            assert_eq!(
                error["error"],
                "template parameter \"tests\" is required: Path of the tests that must keep passing and stay untouched"
            );
            assert_eq!(error["issues"], json!([]));
        }
    }
}
