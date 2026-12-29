//! Adapts the authenticated preview route port to the provider's tool contracts.
use crate::{
    execution::process_runner::ProcessCancellation,
    routes::{
        auth::AuthState,
        preview::{PreviewCall, PreviewFailure, PreviewOperation, PreviewReply, PreviewRoutes},
    },
    security::consent_executor::ToolExecutionContext,
    services::json_state::set_browser_state,
    tools::{core_io::HostError, core_jait::JaitPort, preview_tools::PreviewTools},
    ws::WsHub,
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex, Weak};

// The TypeScript registry keeps project launches callable through preview.open.
// browser.open handles opening or inspecting a page.
const NAMES: [(&str, &str, bool); 10] = [
    ("preview.open", "preview.open", true),
    ("preview.stop", "preview.stop", true),
    ("preview.restart", "preview.restart", true),
    ("preview.status", "preview.status", true),
    ("preview.logs", "preview.logs", true),
    ("preview.inspect", "preview.inspect", true),
    ("browser.status", "preview.status", true),
    ("browser.close", "preview.stop", false),
    ("browser.restart", "preview.restart", false),
    ("browser.logs", "preview.logs", false),
];

pub(super) fn definitions() -> impl Iterator<Item = (Value, bool)> {
    NAMES.into_iter().map(|(name, operation, compatibility)| {
        let mut definition = crate::tools::preview_tools::definition(operation).clone();
        definition["name"] = json!(name);
        (definition, compatibility)
    })
}

pub(super) fn operation(name: &str) -> Option<&'static str> {
    NAMES
        .iter()
        .find_map(|&(registered, operation, _)| (registered == name).then_some(operation))
}

pub(crate) struct ChatContext {
    owner_id: String,
    session_id: String,
    cancellation: ProcessCancellation,
    screenshot: bool,
}

pub(crate) type ChatPreviewTools = PreviewTools<ChatContext>;

pub(crate) fn new(
    routes: PreviewRoutes,
    auth: AuthState,
    hub: Weak<Mutex<Option<Arc<WsHub>>>>,
) -> ChatPreviewTools {
    let host: JaitPort<ChatContext> = Arc::new(move |name, args, context| {
        let routes = routes.clone();
        let auth = auth.clone();
        let hub = hub.clone();
        let context = ChatContext {
            owner_id: context.owner_id.clone(),
            session_id: context.session_id.clone(),
            cancellation: context.cancellation.clone(),
            screenshot: context.screenshot,
        };
        Box::pin(async move {
            let operation = match name {
                "preview.service" => return Ok(Some(json!(true))),
                "preview.start" => {
                    let input = args
                        .first()
                        .ok_or_else(|| HostError::Error("Missing preview options".into()))?;
                    let text = |key| {
                        input[key]
                            .as_str()
                            .map(crate::text::js_trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_owned)
                    };
                    PreviewOperation::Start {
                        project_root: text("projectRoot"),
                        target: text("target"),
                        command: text("command"),
                        port: input["port"].as_f64(),
                        framework_hint: text("frameworkHint"),
                    }
                }
                "preview.stop" => PreviewOperation::ToolStop,
                "preview.restart" => PreviewOperation::Restart,
                "preview.inspect" => PreviewOperation::ToolInspect {
                    screenshot: context.screenshot,
                },
                "preview.logs" | "preview.refreshSessionCapture" => PreviewOperation::ToolSession,
                _ => {
                    return Err(HostError::Error(format!(
                        "Unsupported preview operation: {name}"
                    )));
                }
            };
            // Every operation is bound to the identity that the executor admitted.
            let call = PreviewCall {
                owner_id: context.owner_id.clone(),
                session_id: context.session_id.clone(),
                operation,
            };
            match routes.call_from_tool(call, context.cancellation).await {
                Ok(PreviewReply::Value(value)) => {
                    if let Some((panel, command)) = panel_update(name, &args, &value) {
                        sync_panel(
                            &auth,
                            hub,
                            context.owner_id,
                            context.session_id,
                            panel,
                            command,
                        )
                        .await;
                    }
                    let value = if name == "preview.logs" {
                        preview_logs(
                            value,
                            args.get(1)
                                .and_then(|options| options["sinceId"].as_f64())
                                .unwrap_or_default(),
                        )
                    } else {
                        value
                    };
                    Ok(Some(value))
                }
                Ok(PreviewReply::Suppressed) => Err(HostError::Error(
                    "Preview inspection is unavailable with the current browser controls".into(),
                )),
                Err(PreviewFailure::Unavailable) => {
                    Err(HostError::Error("Preview service is not available".into()))
                }
                Err(PreviewFailure::InvalidDestination) => {
                    Err(HostError::Error("Invalid preview destination".into()))
                }
                Err(_) => Err(HostError::Error("Preview operation failed".into())),
            }
        })
    });
    PreviewTools { host }
}

fn panel_update(name: &str, args: &[Value], result: &Value) -> Option<(Value, bool)> {
    let (open, target, root, command) = match name {
        "preview.start" => {
            let options = args.first()?;
            let open = result["status"] == "ready";
            let target = open.then(|| {
                result["target"]
                    .as_str()
                    .or_else(|| options["target"].as_str().map(crate::text::js_trim))
                    .unwrap_or_default()
            });
            // TS panel state uses the locally resolved root
            // (`projectRoot || null` from input/context) and never the
            // service result's own projectRoot (`preview-tools.ts:102,126`).
            let root = options["projectRoot"]
                .as_str()
                .filter(|root| !root.is_empty());
            (open, target, root, open)
        }
        "preview.stop" if result == &Value::Bool(true) => (false, None, None, true),
        _ => return None,
    };
    Some((
        json!({
            "open": open,
            "target": target,
            "projectRoot": root,
            "displayState": if open { "connected" } else { "hidden" },
            "displayTarget": target,
        }),
        command,
    ))
}

pub(super) async fn sync_panel(
    auth: &AuthState,
    hub: Weak<Mutex<Option<Arc<WsHub>>>>,
    owner: String,
    session: String,
    panel: Value,
    send_command: bool,
) {
    const KEY: &str = "dev-preview.panel";
    let result = auth
        .with_database(move |db| {
            if set_browser_state(db, &owner, &session, KEY.into(), panel.clone())?
                && let Some(hub) = hub.upgrade()
                && let Ok(hub) = hub.lock()
                && let Some(hub) = hub.as_ref()
            {
                if send_command {
                    hub.send_ui_command(&owner, Some(&session), json!({
                    "command": "dev-preview.open",
                    "data": {"target": panel["target"], "projectRoot": panel["projectRoot"]},
                }));
                }
                hub.broadcast_to_user_session(
                    &owner,
                    &session,
                    "ui.state-sync",
                    json!({"key": KEY, "value": panel}),
                );
            }
            Ok(())
        })
        .await;
    if result.is_err() {
        eprintln!("[preview] failed to persist preview panel state");
    }
}

fn preview_logs(session: Value, since_id: f64) -> Value {
    if session.is_null() {
        return Value::Null;
    }
    // Port-boundary shaping only: sinceId filtering and the sharing gate.
    // Stream filtering, collection caps, counts, and lastLogId are applied
    // by `tools::preview_tools::logs` exactly as the TS tool does — capping
    // here as well would double-apply and skew its message counts.
    let logs: Vec<_> = session["logs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|entry| entry["id"].as_f64().is_some_and(|id| id > since_id))
        .collect();
    let shared = session["sharedWithAgent"].as_bool().unwrap_or(false);
    let events: Vec<&Value> = if shared {
        session["browserEvents"]
            .as_array()
            .into_iter()
            .flatten()
            .collect()
    } else {
        Vec::new()
    };
    let console: Vec<_> = events
        .iter()
        .copied()
        .filter(|event| event["type"] == "console")
        .collect();
    let errors: Vec<_> = events
        .into_iter()
        .filter(|event| match event["type"].as_str() {
            Some("pageerror" | "requestfailed") => true,
            // TS: `(e.status ?? 0) >= 400` — numeric comparison, so a
            // fractional status like 500.5 still counts as an error.
            Some("response") => event["status"].as_f64().unwrap_or_default() >= 400.0,
            _ => false,
        })
        .collect();
    // TS `preview.logs` returns `session.metrics` unconditionally
    // (`preview-tools.ts:360`); only `preview.status` gates metrics on
    // sharing. The sharing gate above still withholds console/errors.
    let metrics = session["metrics"].clone();
    json!({"logs": logs, "console": console, "errors": errors, "metrics": metrics})
}

pub(crate) async fn execute(
    tools: &ChatPreviewTools,
    name: &str,
    input: &Value,
    execution: &ToolExecutionContext,
) -> Value {
    let host = ChatContext {
        owner_id: execution.user_id.clone(),
        session_id: execution.session_id.clone(),
        cancellation: execution.cancellation.clone(),
        screenshot: input["screenshot"].as_bool().unwrap_or_default(),
    };
    let context = json!({
        "sessionId": execution.session_id,
        "projectRoot": execution.project_root.to_string_lossy(),
        "aborted": execution.cancellation.is_cancelled(),
    });
    match name {
        "preview.open" => tools.open(input, &context, &host).await,
        "preview.stop" => tools.stop(input, &context, &host).await,
        "preview.restart" => tools.restart(input, &context, &host).await,
        "preview.status" => tools.status(input, &context, &host).await,
        "preview.logs" => tools.logs(input, &context, &host).await,
        "preview.inspect" => tools.inspect(input, &context, &host).await,
        _ => json!({"ok":false,"message":"Unknown preview tool"}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_logs_filters_since_id_and_enforces_sharing_gate() {
        let session = json!({
            "sharedWithAgent": true,
            "logs": [
                {"id": 1, "stream": "stdout", "text": "old"},
                {"id": 2, "stream": "stderr", "text": "new"}
            ],
            "browserEvents": [
                {"type": "console", "level": "info", "text": "hello"},
                {"type": "pageerror", "text": "boom"},
                {"type": "response", "status": 200, "url": "http://127.0.0.1/ok"},
                {"type": "response", "status": 500, "url": "http://127.0.0.1/fail"},
                {"type": "response", "status": 500.5, "url": "http://127.0.0.1/fail-fractional"}
            ],
            "metrics": {"domNodes": 42}
        });
        let shared_out = preview_logs(session.clone(), 1.0);
        assert_eq!(shared_out["logs"].as_array().unwrap().len(), 1);
        assert_eq!(shared_out["logs"][0]["id"], 2);
        assert_eq!(shared_out["console"].as_array().unwrap().len(), 1);
        // pageerror + response 500 + fractional response 500.5 (TS numeric >= 400).
        assert_eq!(shared_out["errors"].as_array().unwrap().len(), 3);
        assert_eq!(shared_out["metrics"]["domNodes"], 42);

        let mut private_session = session;
        private_session["sharedWithAgent"] = json!(false);
        let private_out = preview_logs(private_session, 0.0);
        assert_eq!(private_out["logs"].as_array().unwrap().len(), 2);
        assert!(private_out["console"].as_array().unwrap().is_empty());
        assert!(private_out["errors"].as_array().unwrap().is_empty());
        // TS `preview.logs` returns metrics unconditionally (only
        // `preview.status` gates them on sharing).
        assert_eq!(private_out["metrics"]["domNodes"], 42);
    }

    #[test]
    fn panel_state_uses_locally_resolved_root_like_ts() {
        // TS: panel projectRoot is the input/context-resolved local root
        // (`projectRoot || null`), never the service result's projectRoot.
        let (panel, command) = panel_update(
            "preview.start",
            &[json!({"target": "3000", "projectRoot": "/project/app"})],
            &json!({"status": "ready", "target": "3000", "projectRoot": "/resolved/other"}),
        )
        .unwrap();
        assert!(command);
        assert_eq!(panel["projectRoot"], "/project/app");
        assert_eq!(panel["target"], "3000");
        assert_eq!(panel["displayState"], "connected");

        // Failure branch: hidden panel, no UI command, same local root.
        let (panel, command) = panel_update(
            "preview.start",
            &[json!({"target": "3000", "projectRoot": "/project/app"})],
            &json!({"status": "failed", "projectRoot": "/resolved/other"}),
        )
        .unwrap();
        assert!(!command);
        assert_eq!(panel["open"], false);
        assert_eq!(panel["projectRoot"], "/project/app");
        assert!(panel["target"].is_null());

        // No local root: null even when the result carries one.
        let (panel, _) = panel_update(
            "preview.start",
            &[json!({"target": "3000"})],
            &json!({"status": "ready", "target": "3000", "projectRoot": "/resolved/other"}),
        )
        .unwrap();
        assert!(panel["projectRoot"].is_null());
    }
}
