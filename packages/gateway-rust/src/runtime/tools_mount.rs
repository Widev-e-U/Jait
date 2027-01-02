//! `GET /api/tools` and `POST /api/tools/execute` on the tools the gateway can really run.
//!
//! Execution goes through the same `ConsentAwareExecutor` the chat uses, so consent, path
//! confinement and cancellation are unchanged. Unlike the Node route, the caller cannot pick the
//! project root or run on the shared "default" session: the session must be owned by the caller and
//! its stored project path (or the gateway project root) is the only root. A direct, explicitly
//! addressed operator request additionally needs the paired device's matching capability grant.
use crate::services::messenger_bridge::MessengerBridge;
use crate::{
    execution::process_runner::ProcessCancellation,
    routes::auth::{self, AuthState},
    runtime::chat_tools,
    security::{
        consent_executor::{
            ACCOUNT_TOOL_SETTINGS_UNAVAILABLE, ExecuteOptions, ExecutionOrigin, RuntimeMode,
            ToolExecutionContext, ToolResult,
        },
        consent_manager::ConsentManager,
        project_source_restrictions::{ProjectSourceRestrictions, RESTRICTED},
    },
    services::{sessions::SessionService, users::UserService},
    ws::ProviderDispatchCheck,
};
use axum::{
    Router,
    extract::{Request, State},
    response::Response,
    routing::{get, post},
};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Clone)]
struct ToolsState {
    auth: AuthState,
    consent: ConsentManager,
    project_root: PathBuf,
    ws_hub: std::sync::Arc<std::sync::Mutex<Option<std::sync::Arc<crate::ws::WsHub>>>>,
    services: InteractiveTools,
}

#[derive(Clone)]
pub(crate) struct PersonalTools {
    pub mail_questions: crate::services::input_requests::UserQuestionService,
    pub utcp_dir: PathBuf,
    pub utcp_review: super::utcp::PendingReview,
    pub account: super::account_tools::AccountTools,
    pub plans: super::plan_tools::PlanTools,
    pub mail: super::mail_tools::MailTools,
}

/// Tools advertised to interactive HTTP and MCP clients use the same services.
/// Scheduled jobs and scoped ACP calls retain separate authority checks.
#[derive(Clone)]
pub(crate) struct InteractiveTools {
    pub personal_tools: PersonalTools,
    pub query_tools: super::query_tools::QueryTools,
    #[cfg(target_os = "linux")]
    pub secret_files: super::secret_files::SecretFiles,
    pub external_mcp: super::external_mcp::Hub,
    pub plugins: super::plugins_host::PluginHub,
    pub messenger: Arc<MessengerBridge>,
    pub calendar: Arc<crate::tools::calendar::CalendarTools>,
    pub browser_tools: super::browser_tools::BrowserTools,
    pub floorplan: Arc<crate::services::floorplan::FloorplanService>,
    pub homeassistant: Arc<super::homeassistant::HomeAssistant>,
    pub team_tools: super::team_chat_mount::TeamTools,
    pub thread_control: Arc<crate::routes::threads::ThreadRoutes>,
    pub chat_terminals: Option<super::chat_terminal::ChatTerminals>,
}

impl InteractiveTools {
    pub(super) fn options(
        &self,
        auth: &AuthState,
        memory: super::chat_memory::Binding,
    ) -> chat_tools::ProjectToolOptions<'static> {
        chat_tools::ProjectToolOptions {
            file_backups: Some(auth.file_backups.clone()),
            decision_db: Some(auth.worker()),
            account_tool_db: Some(auth.worker()),
            attachment_db: Some(auth.worker()),
            meeting_notes_db: Some(auth.worker()),
            messenger: Some(self.messenger.clone()),
            calendar: Some(self.calendar.clone()),
            browser_tools: Some(self.browser_tools.clone()),
            query_tools: Some(self.query_tools.clone()),
            floorplan: Some(self.floorplan.clone()),
            homeassistant: Some(self.homeassistant.clone()),
            team_tools: Some(self.team_tools.clone()),
            thread_read_db: Some(auth.worker()),
            thread_control: Some(self.thread_control.clone()),
            memory_db: Some((auth.worker(), memory.clone())),
            conversation_db: Some((auth.worker(), memory)),
            terminals: self.chat_terminals.clone(),
            ..Default::default()
        }
    }
}

pub(crate) fn tools_routes(
    auth: &AuthState,
    consent: ConsentManager,
    project_root: PathBuf,
    ws_hub: std::sync::Arc<std::sync::Mutex<Option<std::sync::Arc<crate::ws::WsHub>>>>,
    services: InteractiveTools,
) -> Router {
    Router::new()
        .route("/api/tools", get(list_tools))
        .route("/api/tools/execute", post(execute_tool))
        .with_state(Arc::new(ToolsState {
            auth: auth.clone(),
            consent,
            project_root,
            ws_hub,
            services,
        }))
}

/// Name of the per-user session scheduled runs use, so their consent prompts are owner-scoped.
const SCHEDULED_SESSION_NAME: &str = "Scheduled jobs";

/// Runs a scheduled job's tool through the chat's consent executor. The job's stored session id
/// (the shared "default") is never trusted: the run uses the owner's own session, creating a
/// "Scheduled jobs" one on demand. Only the tools the gateway can really run are available;
/// anything else fails the run. Consent, disabled tools and path confinement are unchanged.
/// The application token stops these executions during shutdown; effect revocation keeps its
/// separate per-effect token.
#[allow(clippy::too_many_arguments)]
pub(crate) fn scheduled_tool_executor(
    auth: AuthState,
    consent: ConsentManager,
    project_root: PathBuf,
    cancellation: ProcessCancellation,
    messenger: Arc<MessengerBridge>,
    calendar: Option<Arc<crate::tools::calendar::CalendarTools>>,
    homeassistant: Option<Arc<super::homeassistant::HomeAssistant>>,
    chat_terminals: Option<super::chat_terminal::ChatTerminals>,
    thread_control: Option<Arc<crate::routes::threads::ThreadRoutes>>,
) -> crate::scheduler::service::ExecuteTool {
    std::sync::Arc::new(move |execution: Value| {
        let (auth, consent, gateway_root) = (auth.clone(), consent.clone(), project_root.clone());
        let cancellation = cancellation.clone();
        let messenger = messenger.clone();
        let calendar = calendar.clone();
        let homeassistant = homeassistant.clone();
        let chat_terminals = chat_terminals.clone();
        let thread_control = thread_control.clone();
        Box::pin(async move {
            if cancellation.is_cancelled() {
                return Ok(json!({"ok":false,"message":"Cancelled"}));
            }
            let Some(user_id) = execution["userId"]
                .as_str()
                .filter(|u| !u.is_empty())
                .map(str::to_owned)
            else {
                return Err("Scheduled tool execution needs an owning user".to_string());
            };
            let tool = execution["toolName"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            // Only the scheduler sets ownerApproved; job input cannot reach this field.
            let scheduler_approved = execution["ownerApproved"] == Value::Bool(true);
            if tool == super::skill_review::NAME {
                if !scheduler_approved {
                    return serde_json::to_value(ToolResult::schedule_review_required())
                        .map_err(|e| e.to_string());
                }
                let job = execution["jobId"]
                    .as_str()
                    .filter(|id| !id.is_empty())
                    .ok_or("Skill review requires an explicit scheduled job")?;
                let mut input = execution["input"].clone();
                if let Some(map) = input.as_object_mut() {
                    map.remove("__jaitJobMeta");
                }
                return super::skill_review::execute(
                    auth,
                    user_id,
                    job.to_owned(),
                    input,
                    cancellation,
                )
                .await;
            }
            let requested = execution["sessionId"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            let (owner, wanted) = (user_id.clone(), requested);
            let session = auth
                .with_database(move |db| {
                    let users = UserService::new(db);
                    if users.find_by_id(&owner)?.is_none() {
                        return Ok(None);
                    }
                    let sessions = SessionService::new(db);
                    let session = match sessions
                        .get(&wanted, Some(&owner))?
                        .filter(|s| s.status.as_deref() == Some("active"))
                    {
                        Some(session) => session,
                        None if wanted != "default" => {
                            return Ok(Some(Err(
                                "The scheduled job's chat is no longer available.",
                            )));
                        }
                        None => {
                            let existing = sessions
                                .list(crate::services::sessions::SessionFilter {
                                    user_id: Some(&owner),
                                    ..Default::default()
                                })?
                                .into_iter()
                                .find(|s| {
                                    s.status.as_deref() == Some("active")
                                        && s.name.as_deref() == Some(SCHEDULED_SESSION_NAME)
                                });
                            match existing {
                                Some(session) => session,
                                None => {
                                    sessions.create(crate::services::sessions::CreateSession {
                                        user_id: Some(owner.clone()),
                                        name: Some(SCHEDULED_SESSION_NAME.into()),
                                        ..Default::default()
                                    })?
                                }
                            }
                        }
                    };
                    let Ok(disabled) = users.get_disabled_tools(&owner) else {
                        return Ok(Some(Err(ACCOUNT_TOOL_SETTINGS_UNAVAILABLE)));
                    };
                    Ok(Some(Ok((session.id, session.project_path, disabled))))
                })
                .await
                .map_err(|e| e.to_string())?
                .ok_or_else(|| "Scheduled tool owner is no longer available".to_owned())?;
            let (session_id, project_path, disabled) = match session {
                Ok(scope) => scope,
                Err(message) => return Ok(json!({"ok":false,"message":message})),
            };
            let root = project_path
                .map(PathBuf::from)
                .unwrap_or(gateway_root.clone());
            if execution["projectRoot"].as_str().map(std::path::Path::new) != Some(root.as_path()) {
                return Ok(
                    json!({"ok":false,"message":"The scheduled job's project changed. Recreate the job for the current project."}),
                );
            }
            if !root.is_absolute() {
                return Err("Scheduled session project root is invalid".into());
            }
            let (_, mut executor) = chat_tools::project_tools_with_terminals(
                &user_id,
                &session_id,
                consent,
                chat_tools::ProjectToolOptions {
                    disabled_tools: disabled.into_iter().collect(),
                    account_tool_db: Some(auth.worker()),
                    decision_db: Some(auth.worker()),
                    messenger: Some(messenger),
                    calendar,
                    homeassistant,
                    terminals: chat_terminals,
                    thread_read_db: Some(auth.worker()),
                    thread_control,
                    ..Default::default()
                },
            )?;
            chat_tools::enforce_session_authority(&mut executor, auth, gateway_root);
            let context = ToolExecutionContext {
                user_id,
                session_id,
                action_id: format!("sched-{}", uuid::Uuid::new_v4()),
                project_root: root,
                origin: ExecutionOrigin::Scheduler,
                runtime_mode: RuntimeMode::Guarded,
                cancellation,
                on_output: None,
                on_nested_event: None,
            };
            let mut input = execution["input"].clone();
            if let Some(map) = input.as_object_mut() {
                map.remove("__jaitJobMeta");
            }
            let options = ExecuteOptions {
                scheduler_approved,
                ..ExecuteOptions::default()
            };
            let result = executor.execute(&tool, &input, &context, options).await?;
            serde_json::to_value(result).map_err(|e| e.to_string())
        })
    })
}

fn summarize_tool_definition(d: &Value) -> Value {
    let mut tool = json!({});
    for key in [
        "name",
        "description",
        "page",
        "category",
        "risk",
        "source",
        "sourceMetadata",
    ] {
        if let Some(value) = d.get(key) {
            tool[key] = value.clone();
        }
    }
    tool
}

struct CachedToolList {
    entries: Vec<Value>,
    body: axum::body::Bytes,
}

fn static_tool_list(
    include_management: bool,
    include_chat_actions: bool,
) -> Result<&'static CachedToolList, ()> {
    static CACHE: std::sync::LazyLock<Result<[CachedToolList; 4], ()>> =
        std::sync::LazyLock::new(|| {
            let base = chat_tools::project_tool_definitions_cached().map_err(|_| ())?;
            let management = super::external_mcp::Hub::management_definitions();
            #[cfg(target_os = "linux")]
            let secret = [super::secret_files::definition()];
            #[cfg(not(target_os = "linux"))]
            let secret: [Value; 0] = [];
            let chat_actions = crate::routes::chat::actions::definitions();
            let account = super::account_tools::definitions();
            let plan = crate::tools::plan::definitions();
            let email = crate::tools::email_tools::definitions();

            let build = |with_mgmt: bool, with_chat: bool| -> Result<CachedToolList, ()> {
                let mut entries: Vec<Value> = base.iter().map(summarize_tool_definition).collect();
                if with_mgmt {
                    entries.extend(management.iter().map(summarize_tool_definition));
                }
                entries.extend(secret.iter().map(summarize_tool_definition));
                if with_chat {
                    entries.extend(chat_actions.iter().map(summarize_tool_definition));
                }
                entries.extend(account.iter().map(summarize_tool_definition));
                entries.extend(plan.iter().map(summarize_tool_definition));
                entries.push(summarize_tool_definition(super::utcp::definition()));
                entries.extend(email.iter().map(summarize_tool_definition));
                let body = serde_json::to_vec(&json!({ "tools": entries })).map_err(|_| ())?;
                Ok(CachedToolList {
                    entries,
                    body: axum::body::Bytes::from(body),
                })
            };
            Ok([
                build(false, false)?,
                build(true, false)?,
                build(false, true)?,
                build(true, true)?,
            ])
        });
    let slots = CACHE.as_ref().map_err(|_| ())?;
    let idx = usize::from(include_management) + usize::from(include_chat_actions) * 2;
    Ok(&slots[idx])
}

async fn list_tools(State(state): State<Arc<ToolsState>>, request: Request) -> Response {
    use axum::{
        http::{StatusCode, header},
        response::IntoResponse,
    };
    let headers = request.headers();
    if !state.auth.origin_allowed(headers) {
        return auth::response(403, json!({"error":"ORIGIN_FORBIDDEN"}));
    }
    let Some(user) = state.auth.resolve_user(headers) else {
        return auth::denied();
    };
    let owner = user.id.clone();
    let is_owner = match state
        .auth
        .with_read_database(move |db| {
            let users = UserService::new(db);
            if !users.exists(&owner)? {
                return Ok(None);
            }
            Ok(Some(users.is_owner(&owner)?))
        })
        .await
    {
        Ok(Some(is_owner)) => is_owner,
        Ok(None) => return auth::denied(),
        Err(e) => return auth::database_failure(&e),
    };
    let include_chat_actions = state.services.team_tools.chat_reviewer().is_some();
    let Ok(cached) = static_tool_list(is_owner, include_chat_actions) else {
        return auth::internal_error();
    };
    let external = if is_owner && state.services.external_mcp.has_servers() {
        state.services.external_mcp.tools(&user.id).await
    } else {
        Vec::new()
    };
    let plugin_tools = if is_owner && state.services.plugins.has_tools() {
        state.services.plugins.tools(&user.id).await
    } else {
        Vec::new()
    };
    let active_utcp =
        super::utcp::active_for_owner(&state.services.personal_tools.utcp_review, &user.id);
    let available = |definition: &Value| state.services.query_tools.supports(definition);
    if external.is_empty()
        && plugin_tools.is_empty()
        && active_utcp.is_empty()
        && cached.entries.iter().all(available)
    {
        return (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/json")],
            cached.body.clone(),
        )
            .into_response();
    }
    let mut tools: Vec<_> = cached
        .entries
        .iter()
        .filter(|tool| available(tool))
        .cloned()
        .collect();
    tools.extend(
        external
            .iter()
            .map(|tool| summarize_tool_definition(&tool.definition)),
    );
    tools.extend(
        plugin_tools
            .iter()
            .map(|tool| summarize_tool_definition(&tool.definition)),
    );
    tools.extend(
        active_utcp
            .iter()
            .map(|tool| summarize_tool_definition(&tool.definition)),
    );
    auth::response(200, json!({ "tools": tools }))
}

pub(crate) const OUTLOOK_PROJECT_UPLOAD: &str = "email_draft_attachment_add";

#[derive(Clone, PartialEq, Eq)]
struct PairedAttachmentProject {
    project: String,
    root: String,
    node: String,
}

/// The session path alone is caller-settable. Bind the read to the same
/// persisted, active workspace and device before and during the consented effect.
fn paired_attachment_project(
    db: &rusqlite::Connection,
    owner: &str,
    session: &crate::services::sessions::SessionRecord,
) -> rusqlite::Result<Option<PairedAttachmentProject>> {
    let (Some(project), Some(root)) = (
        session.project_id.as_deref(),
        session.project_path.as_deref(),
    ) else {
        return Ok(None);
    };
    if root.is_empty() || root.chars().any(char::is_control) {
        return Ok(None);
    }
    let projects = crate::services::projects::ProjectService::new(db);
    let Some(workspace) = projects.get(project, Some(owner))? else {
        return Ok(None);
    };
    let Some(node) = workspace
        .node_id
        .filter(|node| !node.is_empty() && node != "gateway")
    else {
        return Ok(None);
    };
    let Some(workspace_root) = workspace.root_path.as_deref() else {
        return Ok(None);
    };
    if workspace.status.as_deref() != Some("active")
        || !crate::providers::paired_mcp::path_within_root(root, workspace_root)
    {
        return Ok(None);
    }
    let mut seen = std::collections::HashSet::from([project.to_owned()]);
    let mut parent = workspace.parent_id;
    while let Some(id) = parent {
        if seen.len() >= 64 || !seen.insert(id.clone()) {
            return Ok(None);
        }
        let Some(ancestor) = projects.get(&id, Some(owner))? else {
            return Ok(None);
        };
        if ancestor.status.as_deref() != Some("active")
            || ancestor
                .node_id
                .as_deref()
                .is_some_and(|id| id != "gateway" && id != node.as_str())
        {
            return Ok(None);
        }
        parent = ancestor.parent_id;
    }
    Ok(Some(PairedAttachmentProject {
        project: project.to_owned(),
        root: workspace_root.to_owned(),
        node,
    }))
}

fn paired_repository_root(
    db: &rusqlite::Connection,
    owner: &str,
    node: &str,
    working_directory: &str,
) -> rusqlite::Result<Option<String>> {
    Ok(crate::services::repositories::RepositoryService::new(db)
        .list(Some(owner))?
        .into_iter()
        .filter(|repo| {
            repo.device_id.as_deref() == Some(node)
                && crate::providers::paired_mcp::path_within_root(
                    working_directory,
                    &repo.local_path,
                )
        })
        .max_by_key(|repo| repo.local_path.len())
        .map(|repo| repo.local_path))
}

/// Revalidate the paired provider's original binding using persisted authority.
pub(super) fn paired_mcp_scope_is_current(
    db: &rusqlite::Connection,
    scope: &crate::providers::paired_mcp::Scope,
) -> rusqlite::Result<bool> {
    use crate::services::{
        agent_control::AgentControlService,
        node_credentials::NodeCredentialsService,
        node_permissions::{NodeCapability, NodePermissionsService},
    };

    let bound: bool = db.query_row(
        "SELECT EXISTS (SELECT 1 FROM agent_threads AS thread
         WHERE thread.id = ?1 AND thread.user_id = ?2 AND thread.session_id = ?3
           AND thread.execution_node_id = ?4 AND thread.provider_session_id = ?5
           AND thread.status = 'running'
           AND NOT EXISTS (SELECT 1 FROM agent_threads AS other
             WHERE other.user_id = thread.user_id AND other.id <> thread.id
               AND other.execution_node_id = thread.execution_node_id
               AND other.provider_session_id = thread.provider_session_id))",
        rusqlite::params![
            scope.thread,
            scope.owner,
            scope.chat_session,
            scope.node,
            scope.provider_session
        ],
        |row| row.get(0),
    )?;
    if !bound
        || AgentControlService::new(db, &String::new).is_halted(&scope.owner)?
        || NodeCredentialsService::new(Some(db))
            .owner(&scope.node)?
            .as_deref()
            != Some(scope.owner.as_str())
        || !NodePermissionsService::new(Some(db)).is_granted(&scope.node, NodeCapability::Agent)
    {
        return Ok(false);
    }
    let current = paired_mcp_scope(
        db,
        &scope.owner,
        &scope.thread,
        &scope.chat_session,
        &scope.node,
        &scope.provider_session,
    )?;
    Ok(current.as_ref() == Some(scope))
}

/// Resolve the scope from the active workspace or owned paired repository,
/// never from a startup payload.
pub(crate) fn paired_mcp_scope(
    db: &rusqlite::Connection,
    owner: &str,
    thread: &str,
    chat_session: &str,
    node: &str,
    provider_session: &str,
) -> rusqlite::Result<Option<crate::providers::paired_mcp::Scope>> {
    paired_mcp_scope_for_provider(
        db,
        owner,
        thread,
        chat_session,
        node,
        provider_session,
        None,
    )
}

/// Resolve paired MCP scope, optionally checking a candidate replacement provider
/// before a selection change is committed to `agent_threads`.
pub(crate) fn paired_mcp_scope_for_provider(
    db: &rusqlite::Connection,
    owner: &str,
    thread: &str,
    chat_session: &str,
    node: &str,
    provider_session: &str,
    override_provider: Option<&str>,
) -> rusqlite::Result<Option<crate::providers::paired_mcp::Scope>> {
    use rusqlite::OptionalExtension;
    // Re-resolve the selection for every grant check. A missing account must
    // never fall back to a device's default credentials.
    let Some((stored_provider_id, persona_agent_id, working_directory)) = db
        .query_row(
            "SELECT provider_id, NULLIF(persona_agent_id, ''), working_directory FROM agent_threads
         WHERE id=?1 AND user_id=?2 AND provider_id IS NOT NULL",
            [thread, owner],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, Option<String>>(2)?,
                ))
            },
        )
        .optional()?
    else {
        return Ok(None);
    };
    let provider_id = override_provider
        .map(str::to_owned)
        .unwrap_or(stored_provider_id);
    // Compute and recheck team handoff and persona permissions on every use,
    // including after consent, so narrowed tool allowlists and source consent
    // scopes cannot be bypassed if permissions change after startup.
    use crate::services::team_handoff_authority::{PersonaBinding, for_thread, restrict_profile};
    let thread_handoff = for_thread(db, owner, thread)?;
    let handoff = if let Some(agent) = &persona_agent_id {
        let effective = restrict_profile(db, owner, agent, chat_session, thread_handoff)?;
        let binding = PersonaBinding {
            agent: agent.clone(),
            delivery: thread.to_owned(),
            thread: true,
        };
        if !binding.current(db, owner, chat_session, effective.as_ref())? {
            return Ok(None);
        }
        effective
    } else {
        thread_handoff
    };
    let Some(kind) = crate::providers::paired_mcp::provider_type(&provider_id) else {
        return Ok(None);
    };
    let allowed: bool = db.query_row(
        "SELECT CASE WHEN ?1=?2 THEN NOT EXISTS (SELECT 1 FROM provider_accounts WHERE id=?1)
         ELSE EXISTS (SELECT 1 FROM provider_accounts WHERE id=?1 AND provider_type=?2 AND user_id=?3 AND node_id=?4) END",
        [provider_id.as_str(), kind, owner, node], |row| row.get(0),
    )?;
    if !allowed {
        return Ok(None);
    }
    let Some(session) = SessionService::new(db)
        .get(chat_session, Some(owner))?
        .filter(|session| session.status.as_deref() == Some("active"))
    else {
        return Ok(None);
    };
    let (project, project_root, resolved_cwd) =
        if let Some(project) = paired_attachment_project(db, owner, &session)? {
            if project.node != node {
                return Ok(None);
            }
            let project_root = project.root;
            let cwd = working_directory
                .as_deref()
                .filter(|dir| !dir.is_empty())
                .unwrap_or(&project_root);
            if !crate::providers::paired_mcp::path_within_root(cwd, &project_root) {
                return Ok(None);
            }
            let resolved_cwd = cwd.to_owned();
            (Some(project.project), project_root, resolved_cwd)
        } else if session.project_id.is_none() {
            // Repository-only device selection: authorize when the thread's
            // working directory matches (or is a subdirectory of) an owned
            // repository pinned to this paired device.
            let Some(cwd) = working_directory.as_deref().filter(|dir| !dir.is_empty()) else {
                return Ok(None);
            };
            let Some(repo_root) = paired_repository_root(db, owner, node, cwd)? else {
                return Ok(None);
            };
            (None, repo_root, cwd.to_owned())
        } else {
            return Ok(None);
        };
    Ok(Some(crate::providers::paired_mcp::Scope {
        owner: owner.to_owned(),
        thread: thread.to_owned(),
        chat_session: chat_session.to_owned(),
        provider_session: provider_session.to_owned(),
        provider_id,
        persona_agent_id,
        project,
        project_root,
        working_directory: resolved_cwd,
        node: node.to_owned(),
        handoff,
    }))
}

/// Check persisted provider authority and lease revocation together. Callers must
/// run this again after any consent wait, before dispatching a paired effect.
pub(crate) async fn paired_mcp_grant_is_current(
    auth: &AuthState,
    grant: &crate::providers::paired_mcp::Grant,
) -> Result<bool, String> {
    if grant.revoked.is_cancelled() {
        return Ok(false);
    }
    let scope = grant.scope.clone();
    let current = auth
        .with_database(move |db| Ok(paired_mcp_scope_is_current(db, &scope)?))
        .await
        .map_err(|_| "Could not verify paired provider authority".to_owned())?;
    Ok(current && !grant.revoked.is_cancelled())
}

pub(crate) fn enforce_paired_mcp_authority(
    auth: AuthState,
    grant: crate::providers::paired_mcp::Grant,
) -> crate::security::consent_executor::EffectAuthority {
    Arc::new(move |context| {
        let matches_scope = context.user_id == grant.scope.owner
            && context.session_id == grant.scope.chat_session
            && (context.project_root == std::path::Path::new(&grant.scope.project_root)
                || context.project_root == std::path::Path::new(&grant.scope.working_directory));
        let (auth, grant) = (auth.clone(), grant.clone());
        Box::pin(async move {
            if matches_scope && paired_mcp_grant_is_current(&auth, &grant).await? {
                Ok(())
            } else {
                Err("Paired provider execution authority is no longer available".into())
            }
        })
    })
}

/// The device and its grant are checked at the WS boundary. Recheck the
/// account, session and exact project binding again when the frame leaves
/// the queue, not just when the HTTP request was admitted.
pub(super) fn device_authority(
    auth: AuthState,
    owner: String,
    session: crate::services::sessions::SessionRecord,
    tool: String,
) -> crate::ws::ProviderDispatchCheck {
    Arc::new(move || {
        let auth = auth.clone();
        let owner = owner.clone();
        let session = session.clone();
        let tool = tool.clone();
        Box::pin(async move {
            auth.with_database(move |db| {
                let Some(live) = SessionService::new(db).get(&session.id, Some(&owner))? else {
                    return Ok(false);
                };
                if live.status.as_deref() != Some("active")
                    || live.user_id.as_deref() != Some(owner.as_str())
                    || live.project_id != session.project_id
                    || live.project_path != session.project_path
                    || live.metadata != session.metadata
                {
                    return Ok(false);
                }
                let users = UserService::new(db);
                let exists: bool = db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM users WHERE id=?1)",
                    [&owner],
                    |r| r.get(0),
                )?;
                if !exists {
                    return Ok(false);
                }
                let disabled = users.get_disabled_tools(&owner)?.into_iter().collect();
                Ok(!crate::tools::remote_executor::disabled(&tool, &disabled))
            })
            .await
            .unwrap_or(false)
        })
    })
}

#[derive(Clone)]
pub(super) struct PairedSourceCheck {
    pub(super) authorize: ProviderDispatchCheck,
    denied: Arc<AtomicBool>,
}

impl PairedSourceCheck {
    pub(super) fn new(
        auth: &AuthState,
        owner: &str,
        tool: &str,
        authorize: ProviderDispatchCheck,
    ) -> Self {
        let denied = Arc::new(AtomicBool::new(false));
        // The paired OS snapshot only reports fixed system information.
        if tool == "os.query" {
            return Self { authorize, denied };
        }
        let database = auth.worker();
        let owner = owner.to_owned();
        let blocked = denied.clone();
        let authorize: ProviderDispatchCheck = Arc::new(move || {
            let (database, owner, authorize, blocked) = (
                database.clone(),
                owner.clone(),
                authorize.clone(),
                blocked.clone(),
            );
            Box::pin(async move {
                if !authorize().await || blocked.load(Ordering::Relaxed) {
                    return false;
                }
                // The device grant bounds the destination. Its protocol cannot
                // prove that a file, search or command excludes the saved source.
                if ProjectSourceRestrictions::require_unrestricted_reads(&database, &owner)
                    .await
                    .is_err()
                {
                    blocked.store(true, Ordering::Relaxed);
                }
                !blocked.load(Ordering::Relaxed)
            })
        });
        Self { authorize, denied }
    }

    pub(super) fn denied(&self) -> bool {
        self.denied.load(Ordering::Relaxed)
    }
}

async fn execute_tool(State(state): State<Arc<ToolsState>>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let user = match auth::require_user(&state.auth, &parts.headers).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    let bytes = match axum::body::to_bytes(body, 256 * 1024).await {
        Ok(bytes) => bytes,
        Err(_) => return auth::response(413, json!({"error": "PAYLOAD_TOO_LARGE"})),
    };
    let body = match auth::parse_body(axum::body::Body::from(bytes), &parts.headers).await {
        Ok(body) => body,
        Err(response) => return *response,
    };
    let tool = body["tool"].as_str().unwrap_or_default().to_owned();
    if tool.is_empty() {
        return auth::response(
            400,
            json!({"error": "VALIDATION_ERROR", "details": "tool name is required"}),
        );
    }
    let remote_node = body["nodeId"]
        .as_str()
        .map(str::trim)
        .filter(|n| !n.is_empty() && *n != "gateway")
        .map(str::to_owned);
    if let Some(node_id) = remote_node {
        let session_id = body["sessionId"].as_str().unwrap_or_default().to_owned();
        let hub = state.ws_hub.lock().ok().and_then(|g| g.clone());
        let Some(hub) = hub else {
            return auth::response(
                503,
                json!({"error": "REMOTE_NODE_UNAVAILABLE", "details": "Remote node execution is not available"}),
            );
        };
        if session_id.is_empty()
            || session_id.len() > 256
            || session_id.chars().any(char::is_control)
        {
            return auth::response(
                503,
                json!({"error": "REMOTE_NODE_UNAVAILABLE", "details": "Remote node execution is not available"}),
            );
        }
        if !crate::tools::remote_executor::supports_target(&tool) {
            return auth::response(
                400,
                json!({"error":"VALIDATION_ERROR","details":"This tool cannot run on another device"}),
            );
        }
        let (owner, lookup) = (user.id.clone(), session_id.clone());
        let owned_session = state
            .auth
            .with_database(move |db| {
                Ok(SessionService::new(db)
                    .get(&lookup, Some(&owner))?
                    .filter(|s| s.status.as_deref() == Some("active")))
            })
            .await;
        let Ok(Some(session)) = owned_session else {
            return auth::response(
                503,
                json!({"error": "REMOTE_NODE_UNAVAILABLE", "details": "Remote node execution is not available"}),
            );
        };
        let args = body
            .get("input")
            .or_else(|| body.get("args"))
            .cloned()
            .unwrap_or_else(|| json!({}));
        if !args.is_object()
            || crate::tools::remote_executor::has_ssh_target(&args)
            || args
                .get("sessionId")
                .is_some_and(|id| id != &session_id && id != "default")
            || args.get("nodeId").is_some_and(|id| id != &node_id)
            || args
                .get("projectRoot")
                .is_some_and(|root| root.as_str() != session.project_path.as_deref())
            || args.get("terminalId").is_some_and(|id| !id.is_null())
        {
            return auth::response(404, json!({"error":"Resource not found"}));
        }
        let authority = device_authority(
            state.auth.clone(),
            user.id.clone(),
            session.clone(),
            tool.clone(),
        );
        if !authority().await {
            return auth::response(
                403,
                json!({"error":"PERMISSION_DENIED","details":"Device tool access is unavailable"}),
            );
        }
        if body["dryRun"] == true {
            return auth::response(
                200,
                json!({"ok":true,"message":"Dry-run: showing plan without executing",
                "data":{"dryRun":true,"toolName":tool,"input":args,"nodeId":node_id}}),
            );
        }
        let source = PairedSourceCheck::new(&state.auth, &user.id, &tool, authority);
        return match hub
            .request_tool_op(
                &user.id,
                &node_id,
                &tool,
                args,
                &session_id,
                session.project_path.as_deref(),
                source.authorize.clone(),
            )
            .await
        {
            Ok(result) if result["ok"].is_boolean() && result["message"].is_string() => {
                auth::response(200, result)
            }
            // Older clients acknowledge a command with only its raw execution result.
            Ok(result) => auth::response(200, json!({"ok": true, "result": result})),
            Err(_) if source.denied() => auth::response(
                403,
                json!({"error":"SOURCE_RESTRICTED","details":RESTRICTED}),
            ),
            Err(crate::ws::FilesystemRequestError::Permission) => auth::response(
                403,
                json!({"error": "PERMISSION_DENIED", "details": format!("permission_denied: node {node_id}")}),
            ),
            Err(_) => auth::response(
                503,
                json!({"error": "REMOTE_NODE_UNAVAILABLE", "details": "Remote node execution is not available"}),
            ),
        };
    }
    let session_id = body["sessionId"].as_str().unwrap_or_default().to_owned();
    if session_id.is_empty() || session_id.len() > 256 || session_id.chars().any(char::is_control) {
        return auth::response(
            400,
            json!({"error": "VALIDATION_ERROR", "details": "an owned sessionId is required"}),
        );
    }
    let (owner, lookup) = (user.id.clone(), session_id.clone());
    let (session, disabled_tools) = match state
        .auth
        .with_database(move |db| {
            let session = SessionService::new(db)
                .get(&lookup, Some(&owner))?
                .filter(|s| s.status.as_deref() == Some("active"));
            let Some(session) = session else {
                return Ok(None);
            };
            let local = session.allows_local_execution(db, &owner)?;
            let disabled_tools = if local {
                Some(UserService::new(db).get_disabled_tools(&owner)?)
            } else {
                None
            };
            Ok(Some((session, disabled_tools)))
        })
        .await
    {
        Ok(Some((session, Some(disabled_tools)))) => (session, disabled_tools),
        Ok(Some((_, None))) => {
            return auth::response(
                503,
                json!({"error": "REMOTE_NODE_UNAVAILABLE", "details": "Project execution node is not available"}),
            );
        }
        Ok(None) => return auth::response(404, json!({"error": "Resource not found"})),
        Err(_) => return auth::internal_error(),
    };
    let project_root = session
        .project_path
        .as_ref()
        .map(PathBuf::from)
        .unwrap_or_else(|| state.project_root.clone());
    if !project_root.is_absolute() {
        return auth::response(409, json!({"error": "SESSION_PROJECT_ROOT_INVALID"}));
    }
    let mut executor = match chat_tools::project_tools_for_call(
        &user.id,
        &session_id,
        state.consent.clone(),
        chat_tools::ProjectToolOptions {
            disabled_tools: disabled_tools.into_iter().collect(),
            proposal_db: session.project_id.as_ref().map(|_| state.auth.worker()),
            #[cfg(target_os = "linux")]
            secret_files: Some(state.services.secret_files.clone()),
            mcp_manager: state.services.external_mcp.manager(&user.id).await,
            chat_reviewer: state.services.team_tools.chat_reviewer(),
            personal_tools: Some(state.services.personal_tools.clone()),
            external: state.services.external_mcp.tools(&user.id).await,
            plugin_tools: state.services.plugins.tools(&user.id).await,
            ..state
                .services
                .options(&state.auth, super::chat_memory::Binding::local(&session))
        },
        &tool,
    ) {
        Ok(pair) => pair,
        Err(_) => return auth::internal_error(),
    };
    chat_tools::enforce_session_authority(
        &mut executor,
        state.auth.clone(),
        state.project_root.clone(),
    );
    let context = ToolExecutionContext {
        user_id: user.id,
        session_id,
        action_id: uuid::Uuid::new_v4().to_string(),
        project_root,
        origin: ExecutionOrigin::User,
        runtime_mode: RuntimeMode::Guarded,
        cancellation: ProcessCancellation::default(),
        on_output: None,
        on_nested_event: None,
    };
    let options = ExecuteOptions {
        dry_run: body["dryRun"].as_bool() == Some(true),
        consent_timeout_ms: body["consentTimeoutMs"].as_f64(),
        ..ExecuteOptions::default()
    };
    let input = body
        .get("input")
        .filter(|value| !value.is_null())
        .cloned()
        .unwrap_or_else(|| json!({}));
    let dry_run = options.dry_run;
    match executor.execute(&tool, &input, &context, options).await {
        Ok(result) => {
            use super::floorplan_tools::{BUILD, QUERY, SCAN, STATUS, project_root_text};

            let include_root = !dry_run
                && match tool.as_str() {
                    QUERY | STATUS => result.ok,
                    SCAN | BUILD => true,
                    _ => false,
                };
            let mut response = serde_json::to_value(result).unwrap_or(Value::Null);
            if include_root {
                response["projectRoot"] = json!(project_root_text(&input, &context.project_root));
                if tool == STATUS
                    && let Some(status) = response
                        .as_object_mut()
                        .and_then(|object| object.remove("data"))
                {
                    response["status"] = status;
                }
                if matches!(tool.as_str(), SCAN | BUILD) {
                    let data = response
                        .as_object_mut()
                        .and_then(|object| object.remove("data"));
                    if let Some(data) = data {
                        if let Some(status) = data.get("status") {
                            response["status"] = status.clone();
                        }
                        if let Some(output) = data.get("output") {
                            response["output"] = output.clone();
                        }
                    }
                }
            }
            auth::response(200, response)
        }
        Err(_) => auth::internal_error(),
    }
}

#[cfg(test)]
mod paired_authority_tests {
    use super::*;

    #[test]
    fn paired_mcp_authority_denies_an_ambiguous_binding_or_halted_owner() {
        let db = crate::db::open_database(std::path::Path::new(":memory:")).unwrap();
        crate::db::migrate_database(&db).unwrap();
        db.execute_batch(
            "INSERT INTO users (id, username, password_hash, created_at, updated_at)
                VALUES ('owner', 'owner', 'fixture', 'old', 'old');
             INSERT INTO nodes (node_id, user_id, first_seen_at, last_seen_at, created_at, updated_at)
                VALUES ('node', 'owner', 'old', 'old', 'old', 'old');
             INSERT INTO node_permissions (node_id, capability, granted, updated_at)
                VALUES ('node', 'agent', 1, 'old');
             INSERT INTO projects (id, user_id, title, root_path, node_id, created_at, last_active_at, status)
                VALUES ('project', 'owner', 'Fixture', '/remote/work', 'node', 'old', 'old', 'active');
             INSERT INTO sessions (id, user_id, project_id, project_path, created_at, last_active_at, status)
                VALUES ('chat', 'owner', 'project', '/remote/work', 'old', 'old', 'active');
             INSERT INTO agent_threads (id, user_id, session_id, title, provider_id, provider_session_id,
                                        execution_node_id, status, created_at, updated_at)
                VALUES ('thread', 'owner', 'chat', 'Work', 'codex', 'provider-session',
                        'node', 'running', 'old', 'old');",
        )
        .unwrap();
        let scope = paired_mcp_scope(&db, "owner", "thread", "chat", "node", "provider-session")
            .unwrap()
            .unwrap();
        assert!(paired_mcp_scope_is_current(&db, &scope).unwrap());

        let account = "claude-code-019f7eb3-bc14-784a-ad1d-e24718b934d6";
        let resolve = || {
            paired_mcp_scope(&db, "owner", "thread", "chat", "node", "provider-session").unwrap()
        };
        db.execute_batch(
            r#"
            INSERT INTO persona_agents VALUES('helper','owner','{"name":"Helper"}','now');
            UPDATE agent_threads SET persona_agent_id='helper';
        "#,
        )
        .unwrap();
        assert!(!paired_mcp_scope_is_current(&db, &scope).unwrap());
        let bound = resolve().unwrap();
        assert!(paired_mcp_scope_is_current(&db, &bound).unwrap());
        db.execute("UPDATE persona_agents SET data=?1", [r#"{"paused":true}"#])
            .unwrap();
        assert!(!paired_mcp_scope_is_current(&db, &bound).unwrap());
        assert!(resolve().is_none());

        // The old scope is stale. An active profile can still obtain a new
        // scope limited by both the profile and paired gateway policy.
        db.execute(
            "UPDATE persona_agents SET data=?1",
            [r#"{"allowedTools":["file.read"]}"#],
        )
        .unwrap();
        assert!(!paired_mcp_scope_is_current(&db, &bound).unwrap());
        let restricted = resolve().unwrap();
        assert!(paired_mcp_scope_is_current(&db, &restricted).unwrap());
        let handoff = restricted.handoff.as_ref().unwrap();
        assert!(handoff.requires_supervision());
        assert_eq!(handoff.consent_session_id, "chat");
        let allows =
            |tool| crate::providers::paired_mcp::paired_mcp_tool_allowed(tool, Some(handoff));
        assert!(allows("todo"));
        for tool in ["memory.search", "memory.save", "memory.forget", "file.read"] {
            assert!(!allows(tool), "{tool}");
        }
        db.execute("DELETE FROM persona_agents", []).unwrap();
        assert!(!paired_mcp_scope_is_current(&db, &restricted).unwrap());
        assert!(resolve().is_none());
        db.execute("UPDATE agent_threads SET persona_agent_id=NULL", [])
            .unwrap();
        assert!(!paired_mcp_scope_is_current(&db, &bound).unwrap());
        db.execute("UPDATE agent_threads SET provider_id=?1", [account])
            .unwrap();
        assert!(resolve().is_none());
        db.execute("INSERT INTO users (id,username,password_hash,created_at,updated_at) VALUES ('other','other','fixture','old','old')",[]).unwrap();
        db.execute("INSERT INTO provider_accounts(id,user_id,provider_type,node_id,label,created_at,updated_at) VALUES (?1,'other','claude-code','node','Work','old','old')",[account]).unwrap();
        assert!(resolve().is_none());
        db.execute(
            "UPDATE provider_accounts SET user_id='owner',provider_type='codex'",
            [],
        )
        .unwrap();
        assert!(resolve().is_none());
        db.execute(
            "UPDATE provider_accounts SET provider_type='claude-code'",
            [],
        )
        .unwrap();
        let saved = resolve().unwrap();
        assert!(paired_mcp_scope_is_current(&db, &saved).unwrap());
        assert!(!paired_mcp_scope_is_current(&db, &scope).unwrap());
        db.execute("UPDATE agent_threads SET provider_id='codex'", [])
            .unwrap();
        assert!(!paired_mcp_scope_is_current(&db, &saved).unwrap());

        db.execute_batch(
            "INSERT INTO agent_threads (id, user_id, title, provider_id, provider_session_id,
                                        execution_node_id, status, created_at, updated_at)
                VALUES ('duplicate', 'owner', 'Duplicate', 'codex', 'provider-session',
                        'node', 'completed', 'old', 'old');",
        )
        .unwrap();
        assert!(!paired_mcp_scope_is_current(&db, &scope).unwrap());
        db.execute("DELETE FROM agent_threads WHERE id = 'duplicate'", [])
            .unwrap();
        assert!(paired_mcp_scope_is_current(&db, &scope).unwrap());

        db.execute(
            "INSERT INTO agent_control (user_id, halted, updated_at) VALUES ('owner', 1, 'now')",
            [],
        )
        .unwrap();
        assert!(!paired_mcp_scope_is_current(&db, &scope).unwrap());
    }
}

#[cfg(test)]
mod scheduler_owner_tests {
    use super::*;

    #[tokio::test]
    async fn scheduled_execution_refuses_a_removed_owner_before_preparing_effects() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/gateway-rust/scheduler-owner")
            .join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let database = crate::db::open_database(std::path::Path::new(":memory:")).unwrap();
        crate::db::migrate_database(&database).unwrap();
        database.execute(
            "INSERT INTO sessions(id,user_id,name,project_path,created_at,last_active_at,status) VALUES('orphan','removed-owner','orphan',?1,'now','now','active')",
            [root.to_string_lossy().as_ref()],
        ).unwrap();
        let auth = AuthState::new(database, "scheduler-owner-fixture".into()).unwrap();
        let execute = scheduled_tool_executor(
            auth.clone(),
            ConsentManager::default(),
            root.clone(),
            ProcessCancellation::default(),
            Arc::new(MessengerBridge::default()),
            None,
            None,
            None,
            None,
        );
        let result = execute(json!({
            "userId":"removed-owner","sessionId":"orphan","toolName":"file.write",
            "input":{"path":"unexpected.txt","content":"must not execute"},
        }))
        .await;
        let settings: i64 = auth
            .with_database(|db| {
                Ok(db.query_row("SELECT count(*) FROM user_settings", [], |row| row.get(0))?)
            })
            .await
            .unwrap();
        auth.shutdown().await.unwrap();
        let wrote = root.join("unexpected.txt").exists();
        std::fs::remove_dir_all(root).unwrap();
        assert_eq!(
            result.unwrap_err(),
            "Scheduled tool owner is no longer available"
        );
        assert_eq!(settings, 0);
        assert!(!wrote, "a removed owner's scheduled effect must not run");
    }
}
