use crate::{
    execution::command_timeout::MAX_COMMAND_TIMEOUT_MS,
    routes::{
        auth::AuthState,
        chat::{PrepareError, TerminalNode},
        terminal_chat::terminal_session_matches,
    },
    runtime::{
        chat_tools::{
            borrowed_turn_tool, default_project_permissions, project_tool_definitions_cached,
        },
        chat_turn::{TurnTool, TurnTools},
        tools_mount::PairedSourceCheck,
    },
    security::{
        consent_executor::{
            ConsentAwareExecutor, ConsentExecutorOptions, ToolDelegate, ToolResult,
        },
        consent_manager::ConsentManager,
        project_source_restrictions::{ProjectSourceRestrictions, RESTRICTED},
        trust_worker::TrustWorker,
    },
    services::{
        node_permissions::{NodeCapability, NodePermissionsService},
        sessions::{SessionRecord, SessionService},
        users::UserService,
    },
    tools::remote_executor,
    ws::{ProviderDispatchCheck, WsHub},
};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    num::NonZeroU16,
    sync::Arc,
};

const READ_TOOLS: &[&str] = &["file.read", "file.list", "file.stat", "search"];
const WRITE_TOOLS: &[&str] = &["file.write", "file.patch"];
const TERMINAL_TOOL: &str = "terminal.run";
const DEVICE_WRITES: &[&str] = &["file.write", "file.patch", TERMINAL_TOOL];

pub(crate) struct TerminalProject {
    auth: AuthState,
    pub(crate) owner: String,
    pub(crate) node: String,
    pub(crate) session: String,
    project_id: String,
    pub(crate) root: String,
}

impl TerminalProject {
    pub(crate) fn new(
        auth: &AuthState,
        owner: &str,
        node: &str,
        session: &SessionRecord,
    ) -> Result<Arc<Self>, &'static str> {
        Ok(Arc::new(Self {
            auth: auth.clone(),
            owner: owner.to_owned(),
            node: node.to_owned(),
            session: session.id.clone(),
            project_id: session
                .project_id
                .clone()
                .ok_or("Missing terminal project")?,
            root: session
                .project_path
                .clone()
                .ok_or("The terminal node has no project root")?,
        }))
    }

    pub(crate) fn matches_session(
        &self,
        db: &rusqlite::Connection,
        session: &SessionRecord,
    ) -> rusqlite::Result<bool> {
        Ok(session.id == self.session
            && session.project_id.as_deref() == Some(self.project_id.as_str())
            && session.project_path.as_deref() == Some(self.root.as_str())
            && terminal_session_matches(db, session, &self.owner, &self.node)?)
    }

    pub(crate) async fn permits_unverified_source_reads(&self) -> bool {
        let owner = self.owner.clone();
        self.auth
            .with_read_database(move |db| {
                Ok(ProjectSourceRestrictions::load(db, &owner)?.is_empty())
            })
            .await
            .unwrap_or(false)
    }

    pub(crate) fn dispatch_check(self: &Arc<Self>, name: &str) -> ProviderDispatchCheck {
        let project = self.clone();
        let name = name.to_owned();
        Arc::new(move || {
            let (project, name) = (project.clone(), name.clone());
            let auth = project.auth.clone();
            Box::pin(async move {
                auth.with_read_database(move |db| {
                    let Some(live) =
                        SessionService::new(db).get(&project.session, Some(&project.owner))?
                    else {
                        return Ok(false);
                    };
                    let disabled = UserService::new(db)
                        .get_disabled_tools(&project.owner)?
                        .into_iter()
                        .collect();
                    Ok(project.matches_session(db, &live)?
                        && !remote_executor::disabled(&name, &disabled))
                })
                .await
                .unwrap_or(false)
            })
        })
    }
}

pub(super) async fn prepare_tools(
    auth: &AuthState,
    consent: &ConsentManager,
    hub: Arc<WsHub>,
    session: &SessionRecord,
    owner: &str,
    target: &TerminalNode,
    disabled_tools: &HashSet<String>,
    allowed_tools: Option<&HashSet<String>>,
    read_only: bool,
) -> Result<(Vec<TurnTool>, Arc<dyn TurnTools>), PrepareError> {
    let node = target.id.as_str();
    let project = TerminalProject::new(auth, owner, node, session)?;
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
    let allowed = READ_TOOLS
        .iter()
        .copied()
        .filter(|_| filesystem)
        .chain(
            WRITE_TOOLS
                .iter()
                .copied()
                .filter(|_| filesystem && !read_only),
        )
        .chain((terminal && !read_only).then_some(TERMINAL_TOOL))
        .filter(|tool| allowed_tools.is_none_or(|allowed| allowed.contains(*tool)))
        .filter(|tool| !remote_executor::disabled(tool, disabled_tools));

    // Pin the reviewed socket and grant before the model can request an action.
    // Reconnecting or changing the project's node invalidates the effect.
    let mut checks = HashMap::new();
    for tool in allowed {
        if let Some(check) = hub
            .review_device(owner, node, tool, project.dispatch_check(tool))
            .await
        {
            checks.insert(tool.to_owned(), check);
        }
    }

    // The browser must still be talking to the same folder-aware client
    // after the asynchronous permission checks. Each review pins its socket.
    if let Some(client) = &target.web_client
        && !hub.supports_terminal_chat(node, client)
    {
        return Err(PrepareError::refused(503, "REMOTE_NODE_UNAVAILABLE"));
    }
    let tools = project_tool_definitions_cached()?
        .iter()
        .filter_map(|definition| {
            let name = definition["name"].as_str()?;
            checks
                .contains_key(name)
                .then(|| borrowed_turn_tool(definition, name))
        })
        .collect();
    let permissions = default_project_permissions()
        .into_iter()
        .filter(|permission| checks.contains_key(&permission.tool_name))
        .map(|permission| (permission.tool_name.clone(), permission))
        .collect();
    let allowed = checks.keys().cloned().collect();
    let delegate: ToolDelegate = Arc::new(move |name, input, context, _permit| {
        let check = checks.get(name).cloned();
        let (hub, project) = (hub.clone(), project.clone());
        Box::pin(async move {
            let check = check.ok_or("This terminal chat tool is unavailable")?;
            if context.user_id != project.owner || context.session_id != project.session {
                return Err("The terminal chat scope changed".into());
            }
            let mut args = input
                .as_object()
                .cloned()
                .ok_or("Expected tool arguments")?;
            if name == TERMINAL_TOOL {
                if args.get("elevated") == Some(&Value::Bool(true))
                    || args.get("isBackground") == Some(&Value::Bool(true))
                    || args.get("timeout").is_some_and(|timeout| {
                        !timeout
                            .as_f64()
                            .is_some_and(|value| value > 0.0 && value <= MAX_COMMAND_TIMEOUT_MS)
                    })
                {
                    return Err("Terminal chat requires a foreground command with a bounded timeout and normal privileges".into());
                }
                args.remove("terminalId");
            }
            let source = PairedSourceCheck::new(&project.auth, &project.owner, name, check);
            let result = tokio::select! {
                biased;
                _ = context.cancellation.wait_cancelled() => return Err("The terminal chat turn was cancelled".into()),
                result = hub.request_terminal_chat_tool(
                    &project.owner, &project.node, name, Value::Object(args), &project.session, &project.root, source.authorize.clone(),
                ) => result,
            };
            let result = match result {
                Ok(result) => result,
                Err(_) if source.denied() => return Ok(ToolResult::message(false, RESTRICTED)),
                Err(_) => return Err("The node declined the request or went offline".into()),
            };
            serde_json::from_value::<ToolResult>(result)
                .map_err(|_| "The node returned an invalid tool response".into())
        })
    });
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
    .with_allowed_tools(Some(allowed))
    .with_individual_tools(DEVICE_WRITES);
    Ok((tools, Arc::new(executor)))
}
