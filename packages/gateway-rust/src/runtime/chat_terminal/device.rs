//! Resolve an explicit tool destination before consent. A device approval
//! cannot turn into a local effect, a different connection or a later grant.
use super::{ChatTerminals, WsHub};
use crate::{
    runtime::tools_mount::PairedSourceCheck,
    security::{
        consent_executor::{
            ActionReviewer, ReviewedAction, ToolDelegate, ToolExecutionContext, ToolResult,
        },
        project_source_restrictions::RESTRICTED,
    },
    services::sessions::SessionService,
    tools::{remote_executor, terminal_tools::TerminalTools},
    ws::ProviderDispatchCheck,
};
use serde_json::{Value, json};
use std::sync::Arc;

#[derive(Clone)]
pub(super) struct Device {
    pub(super) node: String,
    pub(super) check: ProviderDispatchCheck,
}

fn unavailable() -> ToolResult {
    ToolResult::message(
        false,
        "That device or its permission is no longer available for this session.",
    )
}

fn device_denial(source: &PairedSourceCheck) -> ToolResult {
    if source.denied() {
        ToolResult::message(false, RESTRICTED)
    } else {
        unavailable()
    }
}

impl ChatTerminals {
    pub(super) fn hub_snapshot(&self) -> Option<Arc<WsHub>> {
        self.hub.lock().ok()?.clone()
    }

    pub(crate) fn device_reviewer(&self) -> ActionReviewer {
        let terminals = self.clone();
        Arc::new(move |name, input, context| {
            let terminals = terminals.clone();
            Box::pin(async move { terminals.review(name, input, context).await })
        })
    }

    async fn review(
        &self,
        name: &str,
        input: &Value,
        context: &ToolExecutionContext,
    ) -> Result<ReviewedAction, ToolResult> {
        let target = remote_executor::resolve_call_node_target(name, input);
        let node = target["nodeId"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 256 && !s.chars().any(char::is_control))
            .ok_or_else(unavailable)?
            .to_owned();
        let args = &target["input"];
        let terminal = matches!(name, "terminal.run" | "execute" | "jait.terminal");
        if [
            "userId",
            "sessionId",
            "actionId",
            "projectRoot",
            "nodeId",
            "agentId",
            "env",
            "environment",
            "shell",
            "backgroundId",
            "username",
            "sandboxMountMode",
        ]
        .iter()
        .any(|key| args.get(*key).is_some())
            || ["sudo", "elevated", "sandbox"]
                .iter()
                .any(|key| args.get(*key).is_some_and(|v| v != false))
            || (!terminal && args.get("terminalId").is_some())
            || (terminal
                && (args["command"]
                    .as_str()
                    .is_none_or(|s| s.trim().is_empty() || s.contains('\0'))
                    || args
                        .get("terminalId")
                        .is_some_and(|v| v.as_str().is_none_or(str::is_empty))
                    || args
                        .get("cwd")
                        .or_else(|| args.get("workdir"))
                        .is_some_and(|v| v != "." && v.as_str() != context.project_root.to_str())))
        {
            return Err(ToolResult::message(
                false,
                "The requested device options are not available in this chat.",
            ));
        }
        let hub = self.hub_snapshot().ok_or_else(unavailable)?;
        let auth = self.routes.device_auth();
        let owner = context.user_id.clone();
        let session = context.session_id.clone();
        let root = context
            .project_root
            .to_str()
            .filter(|_| context.project_root.is_absolute())
            .ok_or_else(unavailable)?;
        let row = auth
            .with_database(move |db| {
                Ok(SessionService::new(db)
                    .get(&session, Some(&owner))?
                    .filter(|s| {
                        s.user_id.as_deref() == Some(owner.as_str())
                            && s.status.as_deref() == Some("active")
                    }))
            })
            .await
            .ok()
            .flatten()
            .filter(|s| s.project_path.as_deref() == Some(root))
            .ok_or_else(unavailable)?;
        let access = crate::runtime::tools_mount::device_authority(
            auth.clone(),
            context.user_id.clone(),
            row,
            name.to_owned(),
        );
        let check = hub
            .review_device(&context.user_id, &node, name, access)
            .await
            .ok_or_else(unavailable)?;
        let source = PairedSourceCheck::new(&auth, &context.user_id, name, check);
        if !(source.authorize)().await {
            return Err(device_denial(&source));
        }
        let mut preview = input.as_object().cloned().ok_or_else(unavailable)?;
        preview.insert("nodeId".into(), json!(node));
        preview.insert("projectRoot".into(), json!(root));
        let summary = format!("Run {name} on device {node} in {root}");
        let mut tools = self.clone();
        // Gateway secrets never answer a prompt supplied by another machine.
        tools.secrets = None;
        tools.device = Some(Device {
            node: node.clone(),
            check: source.authorize.clone(),
        });
        let action = context.action_id.clone();
        let expected = (name.to_owned(), input.clone());
        let effect: ToolDelegate = Arc::new(move |name, input, context, permit| {
            let matches = action == context.action_id && name == expected.0 && *input == expected.1;
            let tools = tools.clone();
            let source = source.clone();
            let node = node.clone();
            let args = target["input"].clone();
            Box::pin(async move {
                let _permit = permit;
                if !matches || context.cancellation.is_cancelled() {
                    return Ok(unavailable());
                }
                if !(source.authorize)().await {
                    return Ok(device_denial(&source));
                }
                let value = if terminal {
                    let runner = TerminalTools::<ToolExecutionContext>::new(Arc::new(
                        move |method, spec, ctx| {
                            let tools = tools.clone();
                            Box::pin(async move {
                                if method != "terminalRun" {
                                    return Err(crate::tools::core_io::HostError::Error(
                                        "Unsupported terminal operation".into(),
                                    ));
                                }
                                crate::runtime::chat_tools::terminal_spec(
                                    Some(tools),
                                    None,
                                    spec.first().cloned().unwrap_or_default(),
                                    ctx,
                                )
                                .await
                            })
                        },
                    ));
                    runner.run(&args, &json!({}), context).await
                } else {
                    let Some(hub) = tools.hub_snapshot() else {
                        return Ok(unavailable());
                    };
                    let response = tokio::select! {biased;
                        _=context.cancellation.wait_cancelled()=>return Ok(ToolResult::message(false,"Device operation cancelled.")),
                        value=hub.request_tool_op(&context.user_id,&node,name,args,&context.session_id,context.project_root.to_str(),source.authorize.clone())=>value,
                    };
                    let Ok(result) = response else {
                        return Ok(device_denial(&source));
                    };
                    result
                };
                if source.denied() {
                    return Ok(device_denial(&source));
                }
                Ok(serde_json::from_value(value)
                    .unwrap_or_else(|_| ToolResult::message(false, "Invalid device tool result.")))
            })
        });
        Ok(ReviewedAction {
            summary,
            preview,
            effect,
        })
    }
}
