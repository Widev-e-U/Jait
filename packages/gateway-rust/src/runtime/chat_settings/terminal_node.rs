use crate::{
    routes::{auth::AuthState, chat::PrepareError, terminal_chat::terminal_session_matches},
    runtime::{
        chat_tools::{borrowed_turn_tool, default_project_permissions, project_tool_definitions_cached},
        chat_turn::{TurnTool, TurnTools},
    },
    security::{
        consent_executor::{ConsentAwareExecutor, ConsentExecutorOptions, ToolDelegate, ToolResult},
        consent_manager::ConsentManager,
        tool_permissions::ConsentLevel,
        trust_worker::TrustWorker,
    },
    services::{
        node_permissions::{NodeCapability, NodePermissionsService},
        sessions::{SessionRecord, SessionService},
        users::UserService,
    },
    tools::remote_executor,
    ws::WsHub,
};
use serde_json::Value;
use std::{collections::HashSet, num::NonZeroU16, sync::Arc};

const READ_TOOLS: &[&str] = &["file.read", "file.list", "file.stat", "search"];
const WRITE_TOOLS: &[&str] = &["file.write", "file.patch"];
const TERMINAL_TOOL: &str = "terminal.run";

pub(super) async fn prepare_tools(
    auth: &AuthState,
    consent: &ConsentManager,
    hub: Arc<WsHub>,
    session: &SessionRecord,
    owner: &str,
    node: &str,
    disabled_tools: &HashSet<String>,
    read_only: bool,
) -> Result<(Vec<TurnTool>, Arc<dyn TurnTools>), PrepareError> {
    let root = session
        .project_path
        .as_deref()
        .ok_or("The terminal node has no project root")?;
    let (filesystem, terminal) = {
        let node = node.to_owned();
        auth.with_read_database(move |db| {
            let permissions = NodePermissionsService::new(Some(db));
            Ok((
                permissions.is_granted(&node, NodeCapability::Filesystem),
                permissions.is_granted(&node, NodeCapability::Terminal),
            ))
        })
        .await
        .map_err(|error| error.to_string())?
    };
    let allowed: HashSet<_> = READ_TOOLS
        .iter()
        .copied()
        .filter(|_| filesystem)
        .chain(WRITE_TOOLS.iter().copied().filter(|_| filesystem && !read_only))
        .chain((terminal && !read_only).then_some(TERMINAL_TOOL))
        .filter(|tool| !remote_executor::disabled(tool, disabled_tools))
        .map(str::to_owned)
        .collect();
    let tools = project_tool_definitions_cached()?
        .iter()
        .filter_map(|definition| {
            let name = definition["name"].as_str()?;
            allowed.contains(name).then(|| borrowed_turn_tool(definition, name))
        })
        .collect();
    let permissions = default_project_permissions()
        .into_iter()
        .filter(|permission| allowed.contains(&permission.tool_name))
        .map(|mut permission| {
            if WRITE_TOOLS.contains(&permission.tool_name.as_str())
                || permission.tool_name == TERMINAL_TOOL
            {
                permission.consent_level = ConsentLevel::Always;
            }
            (permission.tool_name.clone(), permission)
        })
        .collect();
    let delegate: ToolDelegate = {
        let (auth, owner, session, node, root) = (
            auth.clone(),
            owner.to_owned(),
            session.id.clone(),
            node.to_owned(),
            root.to_owned(),
        );
        Arc::new(move |name, input, context, _permit| {
            let (auth, owner, session, node, root) = (
                auth.clone(),
                owner.clone(),
                session.clone(),
                node.clone(),
                root.clone(),
            );
            let hub = hub.clone();
            Box::pin(async move {
                if context.user_id != owner || context.session_id != session {
                    return Err("The terminal chat scope changed".into());
                }
                let mut args = input.as_object().cloned().ok_or("Expected tool arguments")?;
                if name == TERMINAL_TOOL {
                    if args.get("elevated") == Some(&Value::Bool(true))
                        || args.get("isBackground") == Some(&Value::Bool(true))
                        || args.get("timeout").and_then(Value::as_f64).is_some_and(|timeout| timeout <= 0.0)
                    {
                        return Err("Terminal chat requires a foreground command with a positive timeout and normal privileges".into());
                    }
                    args.remove("terminalId");
                }
                let check = {
                    let owner = owner.clone();
                    let session = session.clone();
                    let node = node.clone();
                    let root = root.clone();
                    let name = name.to_owned();
                    Arc::new(move || -> futures_util::future::BoxFuture<'static, bool> {
                        let (owner, session, node, root, name) = (
                            owner.clone(), session.clone(), node.clone(), root.clone(), name.clone(),
                        );
                        let auth = auth.clone();
                        Box::pin(async move {
                            auth.with_read_database(move |db| {
                                let Some(live) = SessionService::new(db).get(&session, Some(&owner))? else {
                                    return Ok(false);
                                };
                                let disabled = UserService::new(db)
                                    .get_disabled_tools(&owner)?
                                    .into_iter()
                                    .collect();
                                Ok(live.project_path.as_deref() == Some(root.as_str())
                                    && terminal_session_matches(db, &live, &owner, &node)?
                                    && !remote_executor::disabled(&name, &disabled))
                            })
                            .await
                            .unwrap_or(false)
                        })
                    })
                };
                let result = tokio::select! {
                    biased;
                    _ = context.cancellation.wait_cancelled() => return Err("The terminal chat turn was cancelled".into()),
                    result = hub.request_terminal_chat_tool(
                        &owner, &node, name, Value::Object(args), &session, &root, check,
                    ) => result,
                }
                .map_err(|_| "The node declined the request or went offline")?;
                serde_json::from_value::<ToolResult>(result)
                    .map_err(|_| "The node returned an invalid tool response".into())
            })
        })
    };
    let executor = ConsentAwareExecutor::new(
        ConsentExecutorOptions {
            user_id: owner.to_owned(),
            session_id: session.id.clone(),
            permissions,
            session_approvals: HashSet::new(),
            profile_name: None,
            max_concurrent: NonZeroU16::MIN,
        },
        consent.clone(),
        Arc::new(TrustWorker::from_worker(auth.worker())),
        delegate,
    )
    .with_allowed_tools(Some(allowed));
    Ok((tools, Arc::new(executor)))
}
