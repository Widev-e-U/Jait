//! Native port of `packages/gateway/src/tools/floorplan-tools.ts`.
//!
//! Wraps `FloorplanService` so agents can scan, build, inspect, and query a
//! project's floor plan while keeping ownership/path checks and UI notifications
//! explicit.

use crate::services::floorplan::FloorplanService;
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, LazyLock},
};

const OPEN_INSTRUCTION: &str =
    "The map is shown in the project's Floor plan tab. Tell the user it is ready there.";

pub type FloorplanUiSink = Arc<dyn Fn(&str, Option<&str>, Value) + Send + Sync>;
pub type FloorplanRootGuard =
    Arc<dyn Fn(&Path, &FloorplanContext) -> Result<PathBuf, String> + Send + Sync>;

#[derive(Clone, Debug, Default)]
pub struct FloorplanContext {
    pub user_id: Option<String>,
    pub session_id: Option<String>,
    pub project_root: Option<String>,
}

pub struct FloorplanTools {
    service: Arc<FloorplanService>,
    on_ui_command: Option<FloorplanUiSink>,
    authorize_root: Option<FloorplanRootGuard>,
}

pub fn metadata() -> &'static Value {
    static METADATA: LazyLock<Value> = LazyLock::new(|| {
        serde_json::from_str(include_str!("floorplan-metadata.json"))
            .expect("embedded floorplan tool metadata")
    });
    &METADATA
}

fn slice_tail_chars(s: &str, max_chars: usize) -> String {
    let total = s.chars().count();
    if total <= max_chars {
        s.to_owned()
    } else {
        s.chars().skip(total - max_chars).collect()
    }
}

fn slice_head_chars(s: &str, max_chars: usize) -> String {
    s.chars().take(max_chars).collect()
}

fn resolve_root_text(input: &Value, context: &FloorplanContext) -> String {
    input
        .get("projectRoot")
        .and_then(Value::as_str)
        .or(context.project_root.as_deref())
        .unwrap_or("")
        .trim()
        .to_owned()
}

impl FloorplanTools {
    pub fn new(service: Arc<FloorplanService>) -> Self {
        Self {
            service,
            on_ui_command: None,
            authorize_root: None,
        }
    }

    pub fn with_ui_sink(mut self, sink: FloorplanUiSink) -> Self {
        self.on_ui_command = Some(sink);
        self
    }

    pub fn with_root_guard(mut self, guard: FloorplanRootGuard) -> Self {
        self.authorize_root = Some(guard);
        self
    }

    fn resolve_root(
        &self,
        input: &Value,
        context: &FloorplanContext,
        missing_message: &str,
    ) -> Result<(String, PathBuf), Value> {
        let raw = resolve_root_text(input, context);
        if raw.is_empty() {
            return Err(json!({"ok": false, "message": missing_message}));
        }
        let path = PathBuf::from(&raw);
        let authorized = match &self.authorize_root {
            Some(guard) => {
                guard(&path, context).map_err(|message| json!({"ok": false, "message": message}))?
            }
            // Only a caller-supplied guard can authorize a different project.
            None if context.project_root.as_deref().map(str::trim) == Some(raw.as_str()) => path,
            None => {
                return Err(
                    json!({"ok": false, "message": "Project root outside authorized scope"}),
                );
            }
        };
        Ok((raw, authorized))
    }

    pub async fn execute(&self, name: &str, input: &Value, context: &FloorplanContext) -> Value {
        match name {
            "floorplan.scan" => self.scan(input, context).await,
            "floorplan.build" => self.build(input, context).await,
            "floorplan.status" => self.status(input, context).await,
            "floorplan.query" => self.query(input, context).await,
            _ => json!({"ok": false, "message": format!("Unknown floorplan tool: {name}")}),
        }
    }

    async fn scan(&self, input: &Value, context: &FloorplanContext) -> Value {
        let (project_root, path) =
            match self.resolve_root(input, context, "A project is required to scan a floor plan") {
                Ok(v) => v,
                Err(err) => return err,
            };
        let result = self.service.scan(&path).await;
        let status = self.service.status(&path).await;
        let files = status["counts"]["files"].as_u64().unwrap_or(0);
        let secs = ((result.duration_ms as f64) / 1000.0).round() as u64;
        let message = if result.ok {
            format!("Scanned {files} files in {secs}s.")
        } else {
            format!("Scan failed: {}", slice_tail_chars(&result.output, 1500))
        };
        json!({
            "ok": result.ok,
            "message": message,
            "projectRoot": project_root,
            "status": status,
            "output": slice_tail_chars(&result.output, 6000),
        })
    }

    async fn build(&self, input: &Value, context: &FloorplanContext) -> Value {
        let (project_root, path) = match self.resolve_root(
            input,
            context,
            "A project is required to build a floor plan",
        ) {
            Ok(v) => v,
            Err(err) => return err,
        };
        let result = self.service.build(&path, false).await;
        let status = self.service.status(&path).await;
        if result.ok
            && let (Some(sink), Some(session_id)) = (
                &self.on_ui_command,
                context.session_id.as_deref().filter(|s| !s.is_empty()),
            )
        {
            sink(
                session_id,
                context.user_id.as_deref(),
                json!({
                    "command": "floorplan.update",
                    "data": {
                        "projectRoot": project_root,
                        "requestId": crate::db::identifiers::uuidv7().to_string(),
                        "phase": "ready",
                        "builtAt": status["builtAt"],
                    },
                }),
            );
        }
        let subsystems = status["counts"]["subsystems"].as_u64().unwrap_or(0);
        let modules = status["counts"]["modules"].as_u64().unwrap_or(0);
        let message = if result.ok {
            format!(
                "Built the floor plan: {subsystems} subsystems, {modules} modules. {OPEN_INSTRUCTION}"
            )
        } else {
            format!("Build failed: {}", slice_tail_chars(&result.output, 1500))
        };
        json!({
            "ok": result.ok,
            "message": message,
            "projectRoot": project_root,
            "status": status,
            "output": slice_tail_chars(&result.output, 6000),
        })
    }

    async fn status(&self, input: &Value, context: &FloorplanContext) -> Value {
        let (project_root, path) = match self.resolve_root(input, context, "A project is required")
        {
            Ok(v) => v,
            Err(err) => return err,
        };
        let status = self.service.status(&path).await;
        let has_scan = status["hasScan"].as_bool().unwrap_or(false);
        let needs_arch = status["needsArchitecture"].as_bool().unwrap_or(false);
        let has_map = status["hasMap"].as_bool().unwrap_or(false);
        let summary = if !has_scan {
            "No scan yet.".to_owned()
        } else if needs_arch {
            "Scanned, but architecture.json is still missing.".to_owned()
        } else if has_map {
            let built_at = status["builtAt"].as_str().unwrap_or("unknown");
            format!("Map built {built_at}.")
        } else {
            "Scanned and planned, but not built yet.".to_owned()
        };
        json!({
            "ok": true,
            "message": summary,
            "projectRoot": project_root,
            "status": status,
        })
    }

    async fn query(&self, input: &Value, context: &FloorplanContext) -> Value {
        let (project_root, path) = match self.resolve_root(input, context, "A project is required")
        {
            Ok(v) => v,
            Err(err) => return err,
        };
        let command = input
            .get("command")
            .and_then(Value::as_str)
            .unwrap_or("overview");
        if !matches!(command, "overview" | "find" | "show" | "path") {
            return json!({
                "ok": false,
                "message": "Invalid floorplan query command. Use overview, find, show, or path."
            });
        }
        let args: Vec<String> = input
            .get("args")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        let output = self.service.query(&path, command, &args).await;
        if output.is_empty() {
            return json!({
                "ok": false,
                "message": "This project has no built map yet. Run floorplan.scan and floorplan.build.",
            });
        }
        json!({
            "ok": true,
            "message": slice_head_chars(&output, 8000),
            "projectRoot": project_root,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    fn temp_dir(label: &str) -> PathBuf {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/disposable/floorplan-tools-tests")
            .join(format!("{label}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn metadata_declares_all_four_floorplan_tools() {
        let names: Vec<&str> = metadata()
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert_eq!(
            names,
            vec![
                "floorplan.scan",
                "floorplan.build",
                "floorplan.status",
                "floorplan.query",
            ]
        );
    }

    #[tokio::test]
    async fn explicit_root_requires_context_or_an_authorizing_guard() {
        let dir = temp_dir("scope");
        let tools = FloorplanTools::new(Arc::new(FloorplanService::new(&dir)));
        for project_root in [None, Some(dir.to_string_lossy().into_owned())] {
            let ctx = FloorplanContext {
                project_root,
                ..Default::default()
            };
            let input = json!({"projectRoot": dir.join("../other")});
            for name in [
                "floorplan.scan",
                "floorplan.build",
                "floorplan.status",
                "floorplan.query",
            ] {
                let result = tools.execute(name, &input, &ctx).await;
                assert_eq!(result["message"], "Project root outside authorized scope");
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn status_and_query_enforce_project_root_and_report_states() {
        let dir = temp_dir("status");
        let service = Arc::new(FloorplanService::new(&dir));
        let tools = FloorplanTools::new(service);

        let missing = tools
            .execute("floorplan.status", &json!({}), &FloorplanContext::default())
            .await;
        assert_eq!(missing["ok"], false);
        assert_eq!(missing["message"], "A project is required");

        let ctx = FloorplanContext {
            project_root: Some(dir.to_string_lossy().into_owned()),
            ..Default::default()
        };
        let empty = tools.execute("floorplan.status", &json!({}), &ctx).await;
        assert_eq!(empty["ok"], true);
        assert_eq!(empty["message"], "No scan yet.");

        std::fs::create_dir_all(dir.join("floorplan/.cache")).unwrap();
        std::fs::write(
            dir.join("floorplan/.cache/scan.json"),
            r#"{"generatedAt":"2026-12-14T00:00:00Z","files":["a.ts"]}"#,
        )
        .unwrap();
        let scanned = tools.execute("floorplan.status", &json!({}), &ctx).await;
        assert_eq!(
            scanned["message"],
            "Scanned, but architecture.json is still missing."
        );

        std::fs::write(
            dir.join("floorplan/architecture.json"),
            r#"{"title":"Demo","subsystems":[{}],"modules":[{},{}]}"#,
        )
        .unwrap();
        let planned = tools.execute("floorplan.status", &json!({}), &ctx).await;
        assert_eq!(
            planned["message"],
            "Scanned and planned, but not built yet."
        );

        std::fs::write(
            dir.join("floorplan/graph.json"),
            r#"{"generatedAt":"2026-12-14T01:02:03Z","subsystems":[{}],"modules":[{},{}]}"#,
        )
        .unwrap();
        std::fs::write(dir.join("floorplan/index.html"), "<html></html>").unwrap();
        let built = tools.execute("floorplan.status", &json!({}), &ctx).await;
        assert_eq!(built["message"], "Map built 2026-12-14T01:02:03Z.");

        let no_query_script = tools
            .execute("floorplan.query", &json!({"command": "overview"}), &ctx)
            .await;
        assert_eq!(no_query_script["ok"], false);
        assert!(
            no_query_script["message"]
                .as_str()
                .unwrap()
                .contains("no built map yet")
        );

        let bad_cmd = tools
            .execute("floorplan.query", &json!({"command": "drop"}), &ctx)
            .await;
        assert_eq!(bad_cmd["ok"], false);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn root_guard_denies_unauthorized_project_root_and_build_emits_ui_event() {
        let skill_dir = temp_dir("skill");
        let project_dir = temp_dir("project");
        std::fs::create_dir_all(skill_dir.join("scripts")).unwrap();
        std::fs::write(
            skill_dir.join("scripts/build.mjs"),
            r#"
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
const root = process.argv[2];
mkdirSync(join(root, "floorplan"), { recursive: true });
writeFileSync(join(root, "floorplan/graph.json"), JSON.stringify({ generatedAt: "2026-12-14T12:00:00Z", subsystems: [{}], modules: [{}, {}] }));
writeFileSync(join(root, "floorplan/index.html"), "<html>ok</html>");
console.log("built");
"#,
        )
        .unwrap();
        let events: Arc<Mutex<Vec<(String, Value)>>> = Arc::new(Mutex::new(Vec::new()));
        let events_sink = events.clone();
        let allowed_root = project_dir.clone();
        let tools = FloorplanTools::new(Arc::new(FloorplanService::new(&skill_dir)))
            .with_ui_sink(Arc::new(move |session, _user_id, cmd| {
                events_sink.lock().unwrap().push((session.to_owned(), cmd));
            }))
            .with_root_guard(Arc::new(move |requested, _| {
                if requested == allowed_root {
                    Ok(requested.to_path_buf())
                } else {
                    Err("Project root outside authorized scope".into())
                }
            }));

        let ctx = FloorplanContext {
            user_id: Some("alice".into()),
            session_id: Some("sess-1".into()),
            project_root: Some(project_dir.to_string_lossy().into_owned()),
        };

        let denied = tools
            .execute("floorplan.build", &json!({"projectRoot": "/etc"}), &ctx)
            .await;
        assert_eq!(denied["ok"], false);
        assert_eq!(denied["message"], "Project root outside authorized scope");

        let built = tools.execute("floorplan.build", &json!({}), &ctx).await;
        assert_eq!(built["ok"], true, "{built}");
        assert!(
            built["message"]
                .as_str()
                .unwrap()
                .contains("Built the floor plan: 1 subsystems, 2 modules.")
        );
        let emitted = events.lock().unwrap();
        assert_eq!(emitted.len(), 1);
        assert_eq!(emitted[0].0, "sess-1");
        assert_eq!(emitted[0].1["command"], "floorplan.update");
        assert_eq!(emitted[0].1["data"]["phase"], "ready");
        assert_eq!(emitted[0].1["data"]["builtAt"], "2026-12-14T12:00:00Z");

        let _ = std::fs::remove_dir_all(&skill_dir);
        let _ = std::fs::remove_dir_all(&project_dir);
    }
}
