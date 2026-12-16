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
            ExecuteOptions, ExecutionOrigin, RuntimeMode, ToolExecutionContext, ToolResult,
        },
        consent_manager::ConsentManager,
    },
    services::{sessions::SessionService, users::UserService},
};
use axum::{
    Router,
    extract::{Request, State},
    response::Response,
    routing::{get, post},
};
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc};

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
    pub messenger: Arc<MessengerBridge>,
    pub calendar: Arc<crate::tools::calendar::CalendarTools>,
    pub browser_tools: super::browser_tools::BrowserTools,
    pub floorplan: Arc<crate::services::floorplan::FloorplanService>,
    pub homeassistant: Arc<super::homeassistant::HomeAssistant>,
    pub team_tools: super::team_chat_mount::TeamTools,
    pub chat_terminals: Option<super::chat_terminal::ChatTerminals>,
}

impl InteractiveTools {
    pub(super) fn options(&self, auth: &AuthState) -> chat_tools::ProjectToolOptions<'static> {
        chat_tools::ProjectToolOptions {
            decision_db: Some(auth.worker()),
            attachment_db: Some(auth.worker()),
            messenger: Some(self.messenger.clone()),
            calendar: Some(self.calendar.clone()),
            browser_tools: Some(self.browser_tools.clone()),
            query_tools: Some(self.query_tools.clone()),
            floorplan: Some(self.floorplan.clone()),
            homeassistant: Some(self.homeassistant.clone()),
            team_tools: Some(self.team_tools.clone()),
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
        .with_state(ToolsState {
            auth: auth.clone(),
            consent,
            project_root,
            ws_hub,
            services,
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
) -> crate::scheduler::service::ExecuteTool {
    std::sync::Arc::new(move |execution: Value| {
        let (auth, consent, gateway_root) = (auth.clone(), consent.clone(), project_root.clone());
        let cancellation = cancellation.clone();
        let messenger = messenger.clone();
        let calendar = calendar.clone();
        let homeassistant = homeassistant.clone();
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
                    homeassistant,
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
    let user = match auth::require_user(&state.auth, request.headers()).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    let mut definitions = match chat_tools::project_tool_definitions() {
        Ok(definitions) => definitions,
        Err(_) => return auth::internal_error(),
    };
    definitions.extend(
        state
            .services
            .external_mcp
            .tools(&user.id)
            .await
            .into_iter()
            .map(|t| t.definition),
    );
    if state
        .services
        .external_mcp
        .manager(&user.id)
        .await
        .is_some()
    {
        definitions.extend(super::external_mcp::Hub::management_definitions());
    }
    #[cfg(target_os = "linux")]
    definitions.push(super::secret_files::definition());
    if state.services.team_tools.chat_reviewer().is_some() {
        definitions.extend(crate::routes::chat::actions::definitions());
    }
    definitions.extend(super::account_tools::definitions());
    definitions.extend(crate::tools::plan::definitions());
    definitions.extend(crate::tools::email_tools::definitions());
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
                let disabled = users
                    .get_settings(&owner)?
                    .disabled_tools
                    .into_iter()
                    .collect();
                Ok(!crate::tools::remote_executor::disabled(&tool, &disabled))
            })
            .await
            .unwrap_or(false)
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
        return match hub
            .request_tool_op(
                &user.id,
                &node_id,
                &tool,
                args,
                &session_id,
                session.project_path.as_deref(),
                authority,
            )
            .await
        {
            Ok(result) if result["ok"].is_boolean() && result["message"].is_string() => {
                auth::response(200, result)
            }
            // Older clients acknowledge a command with only its raw execution result.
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
    let session = match state
        .auth
        .with_database(move |db| {
            let session = SessionService::new(db)
                .get(&lookup, Some(&owner))?
                .filter(|s| s.status.as_deref() == Some("active"));
            let Some(session) = session else {
                return Ok(None);
            };
            let local = session.allows_local_execution(db, &owner)?;
            Ok(Some((session, local)))
        })
        .await
    {
        Ok(Some((session, true))) => session,
        Ok(Some((_, false))) => {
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
            #[cfg(target_os = "linux")]
            secret_files: Some(state.services.secret_files.clone()),
            mcp_manager: state.services.external_mcp.manager(&user.id).await,
            chat_reviewer: state.services.team_tools.chat_reviewer(),
            personal_tools: Some(state.services.personal_tools.clone()),
            external: state.services.external_mcp.tools(&user.id).await,
            ..state.services.options(&state.auth)
        },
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
            use super::floorplan_tools::{QUERY, STATUS, project_root_text};

            let include_root = result.ok && !dry_run && matches!(tool.as_str(), QUERY | STATUS);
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
            }
            auth::response(200, response)
        }
        Err(_) => auth::internal_error(),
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
