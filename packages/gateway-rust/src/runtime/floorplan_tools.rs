use crate::{
    security::consent_executor::{ExecutionOrigin, ToolExecutionContext},
    services::floorplan::{FloorplanService, resolve_project_root},
    text::utf16_truncate,
};
use serde_json::{Value, json};
use std::path::Path;

pub(super) const QUERY: &str = "floorplan.query";
pub(super) const STATUS: &str = "floorplan.status";

pub(super) fn definitions() -> [Value; 2] {
    [
        json!({
            "name": QUERY,
            "description": "Query a project's built floor plan without a model call. Commands: `overview` (whole map), `find <text>` (search map ids), `show <id>` (one node), `path <from> <to>` (dependency path). Use this to answer questions about structure precisely.",
            "tier": "standard",
            "category": "filesystem",
            "source": "builtin",
            "parameters": {
                "type": "object",
                "properties": {
                    "command": {"type": "string", "enum": ["overview", "find", "show", "path"], "description": "Which query to run."},
                    "args": {"type": "array", "items": {"type": "string"}, "description": "Arguments for the command, e.g. [\"gateway\"] for find."},
                    "projectRoot": {"type": "string", "description": "Project root. Defaults to the current project."}
                },
                "required": ["command"]
            }
        }),
        json!({
            "name": STATUS,
            "description": "Report whether a project has a floor plan, when it was built, and how many files, modules and subsystems it covers.",
            "tier": "standard",
            "category": "filesystem",
            "source": "builtin",
            "parameters": {
                "type": "object",
                "properties": {
                    "projectRoot": {"type": "string", "description": "Project root to inspect. Defaults to the current project."}
                }
            }
        }),
    ]
}

pub(super) fn project_root_text<'a>(input: &'a Value, current_root: &'a Path) -> &'a str {
    input["projectRoot"]
        .as_str()
        .map(str::trim)
        .filter(|root| !root.is_empty())
        .or_else(|| current_root.to_str())
        .unwrap_or_default()
}

pub(super) async fn execute(
    service: &FloorplanService,
    name: &str,
    input: &Value,
    context: &ToolExecutionContext,
) -> Value {
    let root = project_root_text(input, &context.project_root);
    if root.is_empty() {
        return json!({"ok": false, "message": "A project is required"});
    }
    let project_root = resolve_project_root(&context.project_root);
    if resolve_project_root(Path::new(root)) != project_root {
        return json!({"ok": false, "message": "Project root outside authorized scope"});
    }
    if name == STATUS {
        let status = tokio::select! {
            biased;
            () = context.cancellation.wait_cancelled() => return json!({"ok": false, "message": "Cancelled."}),
            status = service.status(&project_root) => status,
        };
        let message = if status["hasScan"] != true {
            "No scan yet.".to_owned()
        } else if status["needsArchitecture"] == true {
            "Scanned, but architecture.json is still missing.".to_owned()
        } else if status["hasMap"] == true {
            format!(
                "Map built {}.",
                status["builtAt"].as_str().unwrap_or("unknown")
            )
        } else {
            "Scanned and planned, but not built yet.".to_owned()
        };
        let mut result = json!({"ok": true, "message": message});
        if context.origin == ExecutionOrigin::User {
            result["data"] = status;
        }
        return result;
    }
    let command = input["command"].as_str().unwrap_or("overview");
    let args = match input.get("args").filter(|value| !value.is_null()) {
        None => Vec::new(),
        Some(value) => match serde_json::from_value::<Vec<String>>(value.clone()) {
            Ok(args) => args,
            Err(_) => return json!({"ok": false, "message": "Invalid floor plan arguments"}),
        },
    };
    let output = tokio::select! {
        biased;
        () = context.cancellation.wait_cancelled() => return json!({"ok": false, "message": "Cancelled."}),
        output = service.query(&project_root, command, &args) => output,
    };
    if output.is_empty() {
        json!({"ok": false, "message": "This project has no built map yet. Run floorplan.scan and floorplan.build."})
    } else {
        json!({"ok": true, "message": utf16_truncate(&output, 8000)})
    }
}
