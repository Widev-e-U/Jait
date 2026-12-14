//! `GET /api/tools` and `POST /api/tools/execute` on the tools the gateway can really run.
//!
//! Execution goes through the same `ConsentAwareExecutor` the chat uses, so consent, path
//! confinement and cancellation are unchanged. Unlike the Node route, the caller cannot pick the
//! project root or run on the shared "default" session: the session must be owned by the caller and
//! its stored project path (or the gateway project root) is the only root. Remote nodes are refused.
use crate::services::messenger_bridge::MessengerBridge;
use crate::{
    execution::process_runner::ProcessCancellation,
    routes::auth::{self, AuthState},
    runtime::chat_tools,
    security::{
        consent_executor::{
            EffectAuthority, ExecuteOptions, ExecutionOrigin, RuntimeMode, ToolExecutionContext,
            ToolResult,
        },
        consent_manager::ConsentManager,
    },
    services::{
        projects::{ProjectService, local_execution_allowed},
        sessions::{SessionRecord, SessionService},
        users::UserService,
    },
};
use axum::{
    Router,
    extract::{Request, State},
    response::Response,
    routing::{get, post},
};
use serde_json::{Value, json};
use std::{collections::HashSet, path::PathBuf, sync::Arc};

#[derive(Clone)]
struct ToolsState {
    auth: AuthState,
    consent: ConsentManager,
    project_root: PathBuf,
    ws_hub: std::sync::Arc<std::sync::Mutex<Option<std::sync::Arc<crate::ws::WsHub>>>>,
    messenger: Arc<MessengerBridge>,
    mail_and_calendar: chat_tools::MailAndCalendarTools,
    chat_terminals: Option<super::chat_terminal::ChatTerminals>,
}

pub(crate) fn tools_routes(
    auth: &AuthState,
    consent: ConsentManager,
    project_root: PathBuf,
    ws_hub: std::sync::Arc<std::sync::Mutex<Option<std::sync::Arc<crate::ws::WsHub>>>>,
    messenger: Arc<MessengerBridge>,
    mail_and_calendar: chat_tools::MailAndCalendarTools,
    chat_terminals: Option<super::chat_terminal::ChatTerminals>,
) -> Router {
    Router::new()
        .route("/api/tools", get(list_tools))
        .route("/api/tools/execute", post(execute_tool))
        .with_state(ToolsState {
            auth: auth.clone(),
            consent,
            project_root,
            ws_hub,
            messenger,
            mail_and_calendar,
            chat_terminals,
        })
}

/// Name of the per-user session scheduled runs use, so their consent prompts are owner-scoped.
const SCHEDULED_SESSION_NAME: &str = "Scheduled jobs";

/// Runs a scheduled job's tool through the chat's consent executor. The job's stored session id
/// (the shared "default") is never trusted: the run uses the owner's own session, creating a
/// "Scheduled jobs" one on demand. Only the tools the gateway can really run are available;
/// anything else fails the run. Consent, disabled tools and path confinement are unchanged.
/// The application token stops these executions during shutdown; effect revocation keeps its
/// separate per-effect token.
pub(crate) fn scheduled_tool_executor(
    auth: AuthState,
    consent: ConsentManager,
    project_root: PathBuf,
    cancellation: ProcessCancellation,
    messenger: Arc<MessengerBridge>,
    mail_and_calendar: Option<chat_tools::MailAndCalendarTools>,
    chat_terminals: Option<super::chat_terminal::ChatTerminals>,
) -> crate::scheduler::service::ExecuteTool {
    std::sync::Arc::new(move |execution: Value| {
        let (auth, consent, gateway_root) = (auth.clone(), consent.clone(), project_root.clone());
        let cancellation = cancellation.clone();
        let messenger = messenger.clone();
        let calendar = mail_and_calendar
            .as_ref()
            .map(|tools| tools.calendar.clone());
        let email = mail_and_calendar.as_ref().map(|tools| tools.email.clone());
        let chat_terminals = chat_terminals.clone();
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
                    let disabled: Vec<String> = users.get_settings(&owner)?.disabled_tools;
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
                    decision_db: Some(auth.worker()),
                    messenger: Some(messenger),
                    calendar,
                    email,
                    terminals: chat_terminals,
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

async fn list_tools(State(state): State<ToolsState>, request: Request) -> Response {
    if let Err(response) = auth::require_user(&state.auth, request.headers()).await {
        return *response;
    }
    let definitions = match chat_tools::project_tool_definitions() {
        Ok(definitions) => definitions,
        Err(_) => return auth::internal_error(),
    };
    let tools: Vec<Value> = definitions
        .iter()
        .map(|d| {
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
        })
        .collect();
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
    session: &SessionRecord,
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
    let projects = ProjectService::new(db);
    let Some(workspace) = projects.get(project, Some(owner))? else {
        return Ok(None);
    };
    let Some(node) = workspace
        .node_id
        .filter(|node| !node.is_empty() && node != "gateway")
    else {
        return Ok(None);
    };
    if workspace.status.as_deref() != Some("active") || workspace.root_path.as_deref() != Some(root)
    {
        return Ok(None);
    }
    let mut seen = HashSet::from([project.to_owned()]);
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
        root: root.to_owned(),
        node,
    }))
}

/// Revalidate the paired provider's original binding using persisted authority.
fn paired_mcp_scope_is_current(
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

/// Resolve the scope from the active workspace, never from a startup payload.
pub(crate) fn paired_mcp_scope(
    db: &rusqlite::Connection,
    owner: &str,
    thread: &str,
    chat_session: &str,
    node: &str,
    provider_session: &str,
) -> rusqlite::Result<Option<crate::providers::paired_mcp::Scope>> {
    use rusqlite::OptionalExtension;
    // Re-resolve the selection for every grant check. A missing account must
    // never fall back to a device's default credentials.
    let Some((provider_id, persona_agent_id)) = db
        .query_row(
            "SELECT provider_id, NULLIF(persona_agent_id, '') FROM agent_threads
         WHERE id=?1 AND user_id=?2 AND provider_id IS NOT NULL",
            [thread, owner],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?)),
        )
        .optional()?
    else {
        return Ok(None);
    };
    // A paired provider cannot enforce a handoff tool list. Recheck on every
    // use, including after consent, in case permissions changed after startup.
    use crate::services::team_handoff_authority::{PersonaBinding, for_thread};
    if let Some(agent) = &persona_agent_id {
        let binding = PersonaBinding {
            agent: agent.clone(),
            delivery: thread.to_owned(),
            thread: true,
        };
        if !binding.current(db, owner, chat_session, None)? {
            return Ok(None);
        }
    } else if for_thread(db, owner, thread)?.is_some() {
        return Ok(None);
    }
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
    Ok(paired_attachment_project(db, owner, &session)?
        .filter(|project| project.node == node)
        .map(|project| crate::providers::paired_mcp::Scope {
            owner: owner.to_owned(),
            thread: thread.to_owned(),
            chat_session: chat_session.to_owned(),
            provider_session: provider_session.to_owned(),
            provider_id,
            persona_agent_id,
            project: project.project,
            project_root: project.root,
            node: project.node,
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
) -> EffectAuthority {
    Arc::new(move |context| {
        let matches_scope = context.user_id == grant.scope.owner
            && context.session_id == grant.scope.chat_session
            && context.project_root == std::path::Path::new(&grant.scope.project_root);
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

fn enforce_paired_attachment_authority(
    auth: AuthState,
    expected: PairedAttachmentProject,
) -> EffectAuthority {
    Arc::new(move |context| {
        let (auth, expected) = (auth.clone(), expected.clone());
        let (owner, id) = (context.user_id.clone(), context.session_id.clone());
        Box::pin(async move {
            let current = auth
                .with_database(move |db| {
                    let session = SessionService::new(db)
                        .get(&id, Some(&owner))?
                        .filter(|session| session.status.as_deref() == Some("active"));
                    match session {
                        Some(session) => Ok(paired_attachment_project(db, &owner, &session)?),
                        None => Ok(None),
                    }
                })
                .await
                .map_err(|_| "Could not verify project execution authority")?;
            if current.as_ref() == Some(&expected) {
                Ok(())
            } else {
                Err("Project execution authority is no longer available".into())
            }
        })
    })
}

async fn execute_tool(State(state): State<ToolsState>, request: Request) -> Response {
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
        return match hub
            .request_tool_op(
                &user.id,
                &node_id,
                &tool,
                args,
                &session_id,
                session.project_path.as_deref(),
            )
            .await
        {
            Ok(result) => auth::response(200, json!({"ok": true, "result": result})),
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
    let gateway_attachment = tool == OUTLOOK_PROJECT_UPLOAD;
    let (session, paired_attachment) = match state
        .auth
        .with_database(move |db| {
            let session = SessionService::new(db)
                .get(&lookup, Some(&owner))?
                .filter(|s| s.status.as_deref() == Some("active"));
            let Some(session) = session else {
                return Ok(None);
            };
            let local = local_execution_allowed(db, &owner, session.project_id.as_deref())?;
            let paired = if gateway_attachment && !local {
                paired_attachment_project(db, &owner, &session)?
            } else {
                None
            };
            Ok(Some((session, local, paired)))
        })
        .await
    {
        Ok(Some((session, true, _))) => (session, None),
        Ok(Some((session, false, Some(paired)))) => (session, Some(paired)),
        Ok(Some((_, false, None))) => {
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
    // The device opens its own path using native confinement. Only gateway-local
    // effects may interpret a project path as a path on this host.
    if paired_attachment.is_none() && !project_root.is_absolute() {
        return auth::response(409, json!({"error": "SESSION_PROJECT_ROOT_INVALID"}));
    }
    let email = state.mail_and_calendar.email.clone();
    let email = if let Some(paired) = &paired_attachment {
        let Some(hub) = state.ws_hub.lock().ok().and_then(|g| g.clone()) else {
            return auth::response(
                503,
                json!({"error": "REMOTE_NODE_UNAVAILABLE", "details": "Project execution node is not available"}),
            );
        };
        email.with_paired_attachment(paired.root.clone(), paired.node.clone(), hub)
    } else {
        email
    };
    let allowed_tools = paired_attachment
        .as_ref()
        .map(|_| HashSet::from([OUTLOOK_PROJECT_UPLOAD.to_owned()]));
    let user_id = user.id.clone();
    let disabled_tools = match state
        .auth
        .with_database(move |db| Ok(UserService::new(db).get_settings(&user_id)?.disabled_tools))
        .await
    {
        Ok(disabled_tools) => disabled_tools.into_iter().collect(),
        Err(_) => return auth::internal_error(),
    };
    let (_, mut executor) = match chat_tools::project_tools_with_terminals(
        &user.id,
        &session_id,
        state.consent.clone(),
        chat_tools::ProjectToolOptions {
            disabled_tools,
            proposal_db: session.project_id.as_ref().map(|_| state.auth.worker()),
            decision_db: Some(state.auth.worker()),
            messenger: Some(state.messenger.clone()),
            calendar: Some(state.mail_and_calendar.calendar.clone()),
            email: Some(email),
            allowed_tools: allowed_tools.as_ref(),
            terminals: state.chat_terminals.clone(),
            ..Default::default()
        },
    ) {
        Ok(pair) => pair,
        Err(_) => return auth::internal_error(),
    };
    if let Some(paired) = paired_attachment {
        Arc::get_mut(&mut executor)
            .expect("new executor must be uniquely owned")
            .set_effect_authority(enforce_paired_attachment_authority(
                state.auth.clone(),
                paired,
            ));
    } else {
        chat_tools::enforce_session_authority(
            &mut executor,
            state.auth.clone(),
            state.project_root.clone(),
        );
    }
    let context = ToolExecutionContext {
        user_id: user.id,
        session_id,
        action_id: uuid::Uuid::new_v4().to_string(),
        project_root,
        origin: ExecutionOrigin::User,
        runtime_mode: RuntimeMode::Guarded,
        cancellation: ProcessCancellation::default(),
        on_output: None,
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
    match executor.execute(&tool, &input, &context, options).await {
        Ok(result) => auth::response(200, serde_json::to_value(result).unwrap_or(Value::Null)),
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
        for profile in [r#"{"paused":true}"#, r#"{"allowedTools":["file.read"]}"#] {
            db.execute("UPDATE persona_agents SET data=?1", [profile])
                .unwrap();
            assert!(!paired_mcp_scope_is_current(&db, &bound).unwrap());
            assert!(resolve().is_none());
        }
        db.execute("DELETE FROM persona_agents", []).unwrap();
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
