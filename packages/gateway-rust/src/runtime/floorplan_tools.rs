use crate::{
    security::consent_executor::{ExecutionOrigin, ToolExecutionContext},
    services::floorplan::{FloorplanScriptRun, FloorplanService, resolve_project_root},
    text::utf16_truncate,
};
use serde_json::{Value, json};
use std::path::Path;

pub(super) const SCAN: &str = "floorplan.scan";
pub(super) const BUILD: &str = "floorplan.build";
pub(super) const QUERY: &str = "floorplan.query";
pub(super) const STATUS: &str = "floorplan.status";

const QUERY_MESSAGE_LIMIT: usize = 8000;

const OPEN_INSTRUCTION: &str =
    "The map is shown in the project's Floor plan tab. Tell the user it is ready there.";

pub(super) fn definitions() -> [Value; 4] {
    [
        json!({
            "name": SCAN,
            "description": "Inventory a project's files, imports, routes and external calls for its floor plan. Run this first; it writes floorplan/.cache/scan.json and prints a worksheet listing subsystems, entrypoints and hotspots. Then read the scan to decide what the map should contain.",
            "tier": "standard",
            "category": "filesystem",
            "source": "builtin",
            "parameters": {
                "type": "object",
                "properties": {
                    "projectRoot": {"type": "string", "description": "Project root to scan. Defaults to the current project."}
                }
            }
        }),
        json!({
            "name": BUILD,
            "description": "Build the interactive floor plan page from floorplan/architecture.json and the cached scan. Run floorplan.scan first, write architecture.json (see the floorplan skill's references/schema.md), then call this. The map appears in the project's Floor plan tab.",
            "tier": "standard",
            "category": "filesystem",
            "source": "builtin",
            "parameters": {
                "type": "object",
                "properties": {
                    "projectRoot": {"type": "string", "description": "Project root to build. Defaults to the current project."}
                }
            }
        }),
        json!({
            "name": QUERY,
            "description": "Query a project's built floor plan without a model call. Commands: `overview` (whole map), `find <text>` (search map ids), `show <id>` (one node), `path <from> <to>` (dependency path). Use these for questions about structure. Use `worksheets` to preview description work with optional `--all` and `--max-files <1–100>` arguments. Use `cached-changes` to read the last refresh change report.",
            "tier": "standard",
            "category": "filesystem",
            "source": "builtin",
            "parameters": {
                "type": "object",
                "properties": {
                    "command": {"type": "string", "enum": ["overview", "find", "show", "path", "worksheets", "cached-changes"], "description": "Which query to run."},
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
        let message = match name {
            SCAN => "A project is required to scan a floor plan",
            BUILD => "A project is required to build a floor plan",
            _ => "A project is required",
        };
        return json!({"ok": false, "message": message});
    }
    let project_root = resolve_project_root(&context.project_root);
    if resolve_project_root(Path::new(root)) != project_root {
        return json!({"ok": false, "message": "Project root outside authorized scope"});
    }
    if name == SCAN || name == BUILD {
        let run = tokio::select! {
            biased;
            () = context.cancellation.wait_cancelled() => return json!({"ok": false, "message": "Cancelled."}),
            run = run_script(service, name, &project_root) => run,
        };
        let status = tokio::select! {
            biased;
            () = context.cancellation.wait_cancelled() => return json!({"ok": false, "message": "Cancelled."}),
            status = service.status(&project_root) => status,
        };
        if name == BUILD && run.ok {
            notify_build_ready(service, &project_root, &status, context);
        }
        let message = if run.ok {
            if name == SCAN {
                scan_summary(&status, run.duration_ms)
            } else {
                build_summary(&status)
            }
        } else {
            let label = if name == SCAN { "Scan" } else { "Build" };
            format!("{label} failed: {}", utf16_tail(&run.output, 1500))
        };
        let mut result = json!({"ok": run.ok, "message": message});
        if context.origin == ExecutionOrigin::User {
            result["data"] = json!({
                "status": status,
                "output": utf16_tail(&run.output, 6000),
            });
        }
        return result;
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
    if matches!(command, "worksheets" | "cached-changes") {
        let preview = tokio::select! {
            biased;
            () = context.cancellation.wait_cancelled() => Err("Cancelled."),
            output = service.native_file_query(&project_root, command.to_owned(), args, QUERY_MESSAGE_LIMIT) => output,
        };
        return match preview {
            Ok(message) => json!({"ok": true, "message": message}),
            Err(message) => json!({"ok": false, "message": message}),
        };
    }
    let output = tokio::select! {
        biased;
        () = context.cancellation.wait_cancelled() => return json!({"ok": false, "message": "Cancelled."}),
        output = service.query(&project_root, command, &args) => output,
    };
    if output.is_empty() {
        json!({"ok": false, "message": "This project has no built map yet. Run floorplan.scan and floorplan.build."})
    } else {
        json!({"ok": true, "message": utf16_truncate(&output, QUERY_MESSAGE_LIMIT)})
    }
}

/// Mirrors the reference `ws.sendUICommand(..., context.sessionId)` guard:
/// only a successful build with a session and a wired hub sends anything.
fn notify_build_ready(
    service: &FloorplanService,
    project_root: &Path,
    status: &Value,
    context: &ToolExecutionContext,
) {
    if context.session_id.trim().is_empty() {
        return;
    }
    let Some(slot) = service.ws_hub() else { return };
    let Some(hub) = slot.lock().ok().and_then(|guard| guard.clone()) else {
        return;
    };
    hub.send_ui_command(
        &context.user_id,
        Some(&context.session_id),
        build_update_command(
            &project_root.to_string_lossy(),
            status.get("builtAt").cloned().unwrap_or(Value::Null),
            &uuid::Uuid::new_v4().to_string(),
        ),
    );
}

fn build_update_command(project_root: &str, built_at: Value, request_id: &str) -> Value {
    json!({
        "command": "floorplan.update",
        "data": {
            "projectRoot": project_root,
            "requestId": request_id,
            "phase": "ready",
            "builtAt": built_at,
        },
    })
}

async fn run_script(
    service: &FloorplanService,
    name: &str,
    project_root: &Path,
) -> FloorplanScriptRun {
    if name == SCAN {
        service.scan(project_root).await
    } else {
        service.build(project_root, false).await
    }
}

/// Mirrors the reference `output.slice(-limit)` on UTF-16 code units.
fn utf16_tail(text: &str, limit: usize) -> String {
    let units: Vec<u16> = text.encode_utf16().collect();
    let start = units.len().saturating_sub(limit);
    String::from_utf16_lossy(&units[start..])
}

fn count(status: &Value, key: &str) -> u64 {
    status["counts"][key].as_u64().unwrap_or_default()
}

fn scan_summary(status: &Value, duration_ms: u64) -> String {
    format!(
        "Scanned {} files in {}s.",
        count(status, "files"),
        (duration_ms as f64 / 1000.0).round() as u64
    )
}

fn build_summary(status: &Value) -> String {
    format!(
        "Built the floor plan: {} subsystems, {} modules. {OPEN_INSTRUCTION}",
        count(status, "subsystems"),
        count(status, "modules")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_and_build_summaries_match_the_reference_wording() {
        let status = json!({"counts": {"files": 12, "subsystems": 3, "modules": 7}});
        assert_eq!(scan_summary(&status, 2600), "Scanned 12 files in 3s.");
        assert_eq!(
            build_summary(&status),
            "Built the floor plan: 3 subsystems, 7 modules. The map is shown in the project's Floor plan tab. Tell the user it is ready there."
        );
    }

    #[test]
    fn build_update_command_matches_the_tool_payload() {
        assert_eq!(
            build_update_command("/repo", json!("2026-12-18T00:00:00Z"), "req-1"),
            json!({
                "command": "floorplan.update",
                "data": {
                    "projectRoot": "/repo",
                    "requestId": "req-1",
                    "phase": "ready",
                    "builtAt": "2026-12-18T00:00:00Z",
                },
            })
        );
        assert_eq!(
            build_update_command("/repo", Value::Null, "req-2")["data"]["builtAt"],
            Value::Null
        );
    }

    #[test]
    fn failure_output_keeps_the_last_utf16_units() {
        assert_eq!(utf16_tail("short", 1500), "short");
        let long = "x".repeat(2000);
        assert_eq!(utf16_tail(&long, 1500), "x".repeat(1500));
        let emoji = "😀".repeat(4);
        assert_eq!(utf16_tail(&emoji, 4), "😀😀");
    }
}
