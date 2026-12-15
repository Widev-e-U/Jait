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
                            .map(str::trim)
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
                "preview.stop" => PreviewOperation::Stop,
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
                    .or_else(|| options["target"].as_str().map(str::trim))
                    .unwrap_or_default()
            });
            let root = result["projectRoot"]
                .as_str()
                .or_else(|| options["projectRoot"].as_str())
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

async fn sync_panel(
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
    let logs: Vec<_> = session["logs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|entry| entry["id"].as_f64().is_some_and(|id| id > since_id))
        .collect();
    let events = session["browserEvents"].as_array().into_iter().flatten();
    let console: Vec<_> = events
        .clone()
        .filter(|event| event["type"] == "console")
        .collect();
    let errors: Vec<_> = events
        .filter(|event| match event["type"].as_str() {
            Some("pageerror" | "requestfailed") => true,
            Some("response") => event["status"].as_u64().unwrap_or_default() >= 400,
            _ => false,
        })
        .collect();
    json!({"logs": logs, "console": console, "errors": errors, "metrics": session["metrics"]})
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
