//! Chat factory driven by the authenticated user's own saved settings.
//!
//! Credentials come only from the user's stored `api_keys` (never from the environment or the
//! request), and the model is exactly the one the user selected: a turn without a selected model
//! fails instead of falling back to a backend default. The turn mounts the project tools in chat_tools
//! (file read, list and patch, and commands in the session's terminal); writes and commands wait
//! for consent.
//!
//! A request may name a model, an effort or a registered provider. Each choice is checked against
//! this owner's configuration, and a choice that cannot be honored is refused, never replaced.
use super::chat_turn::{
    MAX_CHECKPOINT_INTERVAL, MAX_TOOL_CALLS_PER_ROUND, TurnConfig, TurnProvider, TurnRounds,
    TurnTools,
};
use super::{
    chat_acp::{AcpModel, Authority},
    chat_compaction::INPUT_WINDOW_SHARE,
};
use crate::{
    execution::process_runner::ProcessCancellation,
    providers::{
        acp_adapter::AcpLaunch,
        acp_provider::AcpProviderConfig,
        contracts::RuntimeMode,
        model_fetchers::ModelFetchers,
        openai_stream::{EventSink, OpenAiHttp, ParsedStream, StreamFailure},
        registry::{ProviderAdapter, ProviderRegistry, local_acp_launch},
    },
    routes::auth::AuthState,
    routes::chat::{ChatFactory, ChatNotificationModel, PrepareError, PreparedChat, TurnSelection},
    security::{
        consent_executor::{ConsentAwareExecutor, ToolExecutionContext, ToolResult},
        consent_manager::ConsentManager,
        http_auth::AuthUser,
    },
    services::{
        chat_loops::LoopRuntime,
        jait_llm::{JaitLlmConfig, ResolveJaitLlmOptions, resolve_jait_llm_config},
        jait_models::JaitBackend,
        model_context_limit::{MODEL_CONTEXT_LIMITS, effective_context_window, model_context_key},
        projects::ProjectService,
        sessions::{SessionRecord, SessionService},
        system_one::{Cancellation, HttpDecisionTransport, SystemOne},
        users::UserService,
    },
    tools::{
        chat_modes::{ask_mode_tools, get_system_prompt_for_mode},
        loop_tools::{self, LoopContext, MonitoredLoopTools},
        request_context::fit_request_context,
        token_estimator::compute_context_usage,
        tool_names::is_tool_disabled,
    },
};
use futures_util::future::BoxFuture;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

const PROMPT: &str = "You are Jait, a coding and security workbench assistant. Be concise, distinguish observations from assumptions, and never claim tools ran without evidence.";

const DEFAULT_TOOL_ROUND_CHECKPOINT: usize = 64;

fn checkpoint_interval(setting: Option<&str>, fallback: usize) -> usize {
    setting
        .and_then(crate::app_config::parse_js_int)
        .filter(|rounds| *rounds > 0)
        .map_or(fallback, |rounds| {
            rounds.min(MAX_CHECKPOINT_INTERVAL as i64) as usize
        })
}

/// The system prompt for a turn: the base prompt, then the response style the user chose.
fn system_prompt(response_style: Option<&str>, question_branch: bool, mode: &str) -> String {
    let prompt = if question_branch {
        get_system_prompt_for_mode(&json!("ask"))
    } else if mode == "agent" {
        PROMPT
    } else {
        get_system_prompt_for_mode(&json!(mode))
    };
    match crate::prompts::response_style_block(response_style) {
        Some(block) => format!("{prompt}\n\n{block}"),
        None => prompt.to_owned(),
    }
}

pub struct SettingsChatFactory {
    default_checkpoint_interval: usize,
    auth: AuthState,
    consent: ConsentManager,
    project_root: std::path::PathBuf,
    acp: Option<AcpProviderConfig>,
    acp_mcp: Option<super::acp_mcp::Grants>,
    acp_sessions: Option<super::chat_acp::AcpSessionPool>,
    external_mcp: Option<super::external_mcp::Hub>,
    personal_tools: Option<super::tools_mount::PersonalTools>,
    #[cfg(target_os = "linux")]
    secret_files: Option<super::secret_files::SecretFiles>,
    questions: Option<crate::services::input_requests::UserQuestionService>,
    providers: Option<ProviderRegistry>,
    model_fetchers: Option<ModelFetchers>,
    terminals: Option<super::chat_terminal::ChatTerminals>,
    messenger: Option<Arc<crate::services::messenger_bridge::MessengerBridge>>,
    calendar: Option<Arc<crate::tools::calendar::CalendarTools>>,
    team_tools: Option<super::team_chat_mount::TeamTools>,
    thread_control: Option<Arc<crate::routes::threads::ThreadRoutes>>,
    browser_tools: Option<super::browser_tools::BrowserTools>,
    query_tools: Option<super::query_tools::QueryTools>,
    floorplan: Option<Arc<crate::services::floorplan::FloorplanService>>,
    homeassistant: Option<Arc<super::homeassistant::HomeAssistant>>,
    thread_control: Option<Arc<crate::routes::threads::ThreadRoutes>>,
    loops: Option<Arc<MonitoredLoopTools>>,
}

struct MonitoredChatTools {
    tools: Arc<dyn TurnTools>,
    terminals: super::chat_terminal::ChatTerminals,
}
impl TurnTools for MonitoredChatTools {
    fn execution_snapshots(
        &self,
        context: &ToolExecutionContext,
    ) -> Vec<crate::services::background_command_monitor::ExecutionSnapshot> {
        self.terminals.scheduler_views(context)
    }
    fn execute<'a>(
        &'a self,
        name: &'a str,
        input: &'a Value,
        context: &'a ToolExecutionContext,
    ) -> BoxFuture<'a, Result<ToolResult, String>> {
        self.tools.execute(name, input, context)
    }
}

pub(super) struct SavedLoopTools {
    pub(super) project: Arc<ConsentAwareExecutor>,
    pub(super) loops: Arc<MonitoredLoopTools>,
    pub(super) api_keys: HashMap<String, String>,
    pub(super) questions: Option<crate::services::input_requests::UserQuestionService>,
}

// A turn timeout or cancellation can drop the tool future while the final
// database operation is queued. Signal the worker before it applies the review.
struct CancelLoopReviewOnDrop(Cancellation);

impl Drop for CancelLoopReviewOnDrop {
    fn drop(&mut self) {
        self.0
            .abort("The chat turn ended during loop verification.");
    }
}

impl TurnTools for SavedLoopTools {
    fn execute<'a>(
        &'a self,
        name: &'a str,
        input: &'a Value,
        context: &'a ToolExecutionContext,
    ) -> BoxFuture<'a, Result<ToolResult, String>> {
        if !loop_tools::is_loop_tool(name) {
            return TurnTools::execute(self.project.as_ref(), name, input, context);
        }
        Box::pin(async move {
            if let Some(reason) = self.project.tool_policy_denial(name) {
                return Ok(ToolResult::message(false, reason));
            }
            if name == "loop.check"
                && input["outcome"] == "waiting"
                && !self.questions.as_ref().is_some_and(|questions| {
                    questions
                        .list_pending(Some(&context.session_id), Some(&context.user_id))
                        .iter()
                        .any(|question| {
                            question.user_id.as_deref() == Some(context.user_id.as_str())
                        })
                })
            {
                return Ok(ToolResult::message(
                    false,
                    "Waiting requires a pending user.ask Q&A request in this chat",
                ));
            }
            let signal = CancelLoopReviewOnDrop(Cancellation::default());
            let loop_context = LoopContext {
                session_id: context.session_id.clone(),
                user_id: Some(context.user_id.clone()),
                project_root: Some(context.project_root.clone()),
                api_keys: Some(self.api_keys.clone()),
                runtime_mode: context.runtime_mode,
                gate_cancellation: context.cancellation.clone(),
                ..Default::default()
            };
            let result = self
                .loops
                .execute(name, input, &loop_context, Some(&signal.0));
            let result = tokio::select! {
                biased;
                _ = context.cancellation.wait_cancelled() => {
                    return Ok(ToolResult::message(false, "The chat turn ended during loop verification."));
                }
                result = result => result,
            };
            Ok(ToolResult {
                ok: result.ok,
                message: result.message,
                data: result.data.map(|state| json!(state)),
            })
        })
    }
}

impl SettingsChatFactory {
    pub(crate) fn with_gateway_tools(
        mut self,
        hub: super::external_mcp::Hub,
        personal_tools: super::tools_mount::PersonalTools,
        #[cfg(target_os = "linux")] secret_files: super::secret_files::SecretFiles,
    ) -> Self {
        #[cfg(target_os = "linux")]
        {
            self.secret_files = Some(secret_files);
        }
        self.external_mcp = Some(hub);
        self.personal_tools = Some(personal_tools);
        self
    }

    /// Run `terminal.run` in the session's terminal instead of a hidden one-shot shell. `None`
    /// keeps the one-shot runner, for builds without a local terminal runtime.
    pub(crate) fn with_terminals(
        mut self,
        terminals: Option<super::chat_terminal::ChatTerminals>,
    ) -> Self {
        self.terminals = terminals;
        self
    }

    /// `consent` is the queue the consent routes serve, so approvals reach waiting tool calls.
    pub fn new(auth: AuthState, consent: ConsentManager, project_root: std::path::PathBuf) -> Self {
        Self {
            default_checkpoint_interval: checkpoint_interval(
                std::env::var("JAIT_MAX_ROUNDS").ok().as_deref(),
                DEFAULT_TOOL_ROUND_CHECKPOINT,
            ),
            auth,
            consent,
            project_root,
            acp: None,
            acp_mcp: None,
            acp_sessions: None,
            external_mcp: None,
            personal_tools: None,
            #[cfg(target_os = "linux")]
            secret_files: None,
            questions: None,
            providers: None,
            model_fetchers: None,
            terminals: None,
            messenger: None,
            calendar: None,
            team_tools: None,
            thread_control: None,
            browser_tools: None,
            query_tools: None,
            floorplan: None,
            homeassistant: None,
            thread_control: None,
            loops: None,
        }
    }

    pub(crate) fn with_acp_mcp(mut self, grants: super::acp_mcp::Grants) -> Self {
        self.acp_mcp = Some(grants);
        self
    }

    pub(crate) fn with_acp_sessions(mut self, pool: super::chat_acp::AcpSessionPool) -> Self {
        self.acp_sessions = Some(pool);
        self
    }

    pub(super) fn saved_loops(&self) -> Option<Arc<MonitoredLoopTools>> {
        self.loops.clone()
    }

    pub(crate) fn with_saved_loops(
        mut self,
        events: crate::routes::repositories::RepositoryEventSink,
        wake: crate::services::chat_loops::Wake,
        _state_dir: std::path::PathBuf,
        terminal_monitor: crate::services::background_command_monitor::BackgroundCommandMonitor,
        session_waits: Option<super::session_waits_host::SessionWaits>,
    ) -> Self {
        self.loops = HttpDecisionTransport::new(1 << 20).ok().map(|transport| {
            Arc::new(MonitoredLoopTools {
                database: self.auth.worker(),
                terminal_monitor,
                runtime: LoopRuntime {
                    wake: Some(wake),
                    broadcast: Some(Arc::new(move |owner, event| {
                        events(owner, "chat.updated", event["payload"].clone());
                        Ok(())
                    })),
                    pending_blocking_question: session_waits.map(|waits| {
                        Arc::new(move |session: &str| {
                            waits.snapshot_blocking().iter().any(|wait| {
                                wait.blocking
                                    && matches!(
                                        wait.kind,
                                        crate::services::session_waits::SessionWaitKind::Question
                                    )
                                    && String::from_utf16_lossy(&wait.session_id.0) == session
                            })
                        })
                            as crate::services::chat_loops::PendingBlockingQuestion
                    }),
                    ..LoopRuntime::default()
                },
                engine: Arc::new(SystemOne::new(Arc::new(transport))),
                #[cfg(target_os = "linux")]
                gate: Some(Arc::new(
                    crate::runtime::chat_loop_gate::LoopGateRunner::new(
                        self.auth.clone(),
                        self.consent.clone(),
                        crate::runtime::chat_loop_guard::LoopGuardStore::new(_state_dir.clone()),
                    ),
                )),
            })
        });
        self
    }

    pub(crate) fn with_messenger(
        mut self,
        messenger: Arc<crate::services::messenger_bridge::MessengerBridge>,
    ) -> Self {
        self.messenger = Some(messenger);
        self
    }

    pub(crate) fn with_team_tools(mut self, tools: super::team_chat_mount::TeamTools) -> Self {
        self.team_tools = Some(tools);
        self
    }

    pub(crate) fn with_thread_control(
        mut self,
        threads: Arc<crate::routes::threads::ThreadRoutes>,
    ) -> Self {
        self.thread_control = Some(threads);
        self
    }

    pub(crate) fn with_floorplan(
        mut self,
        floorplan: Arc<crate::services::floorplan::FloorplanService>,
    ) -> Self {
        self.floorplan = Some(floorplan);
        self
    }

    pub(crate) fn with_browser_tools(mut self, store: super::browser_tools::BrowserTools) -> Self {
        self.browser_tools = Some(store);
        self
    }

    pub(crate) fn with_query_tools(mut self, tools: super::query_tools::QueryTools) -> Self {
        self.query_tools = Some(tools);
        self
    }

    pub(crate) fn with_calendar(
        mut self,
        calendar: Arc<crate::tools::calendar::CalendarTools>,
    ) -> Self {
        self.calendar = Some(calendar);
        self
    }

    pub(crate) fn with_homeassistant(
        mut self,
        tools: Arc<super::homeassistant::HomeAssistant>,
    ) -> Self {
        self.homeassistant = Some(tools);
        self
    }

    pub fn with_questions(
        mut self,
        questions: crate::services::input_requests::UserQuestionService,
    ) -> Self {
        self.questions = Some(questions);
        self
    }

    /// Operator-chosen ACP agent. Users opt in with `JAIT_CHAT_PROVIDER=acp` in their saved
    /// settings but can never supply the command.
    pub fn with_acp(mut self, acp: Option<AcpProviderConfig>) -> Self {
        self.acp = acp;
        self
    }

    /// The gateway's provider registry and the ACP agents the operator defined. A request's provider
    /// is looked up here for the owner, and a request never supplies a command of its own.
    pub fn with_registered_acp(mut self, registry: ProviderRegistry) -> Self {
        self.providers = Some(registry);
        self
    }

    pub(crate) fn with_model_fetchers(mut self, fetchers: ModelFetchers) -> Self {
        self.model_fetchers = Some(fetchers);
        self
    }

    /// `JAIT_ACP_COMMAND`, optional `JAIT_ACP_ARGS` (JSON string array) and `JAIT_ACP_TYPE`.
    pub fn acp_from_env() -> Option<AcpProviderConfig> {
        let command = std::env::var("JAIT_ACP_COMMAND")
            .ok()
            .filter(|c| !c.is_empty())?;
        let args = std::env::var("JAIT_ACP_ARGS")
            .ok()
            .and_then(|a| serde_json::from_str(&a).ok())
            .unwrap_or_default();
        Some(AcpProviderConfig {
            id: "operator-acp".into(),
            command,
            args,
            provider_type: std::env::var("JAIT_ACP_TYPE").unwrap_or_default(),
            execution_node_id: None,
        })
    }

    fn acp_turn(
        &self,
        user: &AuthUser,
        session: &SessionRecord,
        launch: AcpLaunch,
        selection: &TurnSelection,
        disabled_tools: HashSet<String>,
        question_branch: bool,
        delivery_allowed_tools: Option<HashSet<String>>,
    ) -> Result<PreparedChat, PrepareError> {
        let cwd = self.acp_cwd(session);
        let handoff = selection.handoff.as_ref();
        let handoff_allowed: Option<HashSet<String>> = handoff
            .and_then(|grant| grant.allowed_tools.clone())
            .map(|tools| tools.into_iter().collect());
        let handoff_allowed = match (handoff_allowed, delivery_allowed_tools) {
            (Some(mut handoff), Some(delivery)) => {
                handoff.retain(|name| delivery.contains(name));
                Some(handoff)
            }
            (Some(handoff), None) => Some(handoff),
            (None, delivery) => delivery,
        };
        let handoff_consent = handoff.map(|grant| grant.consent_session_id.clone());
        let supervised_handoff = handoff.is_some_and(|grant| grant.requires_supervision());
        let (tools, mut executor) = super::chat_tools::project_tools_with_terminals(
            &user.id,
            &session.id,
            self.consent.clone(),
            super::chat_tools::ProjectToolOptions {
                #[cfg(target_os = "linux")]
                secret_files: None,
                mcp_manager: None,
                chat_reviewer: None,
                personal_tools: None,
                external: Vec::new(),
                questions: self.questions.clone(),
                disabled_tools,
                terminals: self.terminals.clone(),
                file_backups: Some(self.auth.file_backups.clone()),
                proposal_db: session.project_id.as_ref().map(|_| self.auth.worker()),
                decision_db: Some(self.auth.worker()),
                attachment_db: Some(self.auth.worker()),
                meeting_notes_db: Some(self.auth.worker()),
                messenger: self.messenger.clone(),
                calendar: self.calendar.clone(),
                thread_read_db: Some(self.auth.worker()),
                thread_control: self.thread_control.clone(),
                team_tools: self.team_tools.clone(),
                thread_read_db: Some(self.auth.worker()),
                thread_control: self.thread_control.clone(),
                memory_db: Some(self.auth.worker()),
                conversation_db: Some(self.auth.worker()),
                query_tools: self.query_tools.clone(),
                browser_tools: self.browser_tools.clone(),
                floorplan: self.floorplan.clone(),
                homeassistant: self.homeassistant.clone(),
                allowed_tools: handoff_allowed.as_ref(),
                consent_session_id: handoff_consent,
                supervised_team_handoff: supervised_handoff,
                unattended_project_read: false,
                question_resume: None,
            },
        )?;
        super::chat_tools::enforce_session_authority(
            &mut executor,
            self.auth.clone(),
            self.project_root.clone(),
        );
        drop(tools);
        let mcp = self.acp_mcp.as_ref().map(|grants| {
            let mut selection = selection.clone();
            // Operator ACP is selected by account default on its first turn.
            // Remember that branch so a subsequent preference change can't reroute it.
            selection.operator_acp = selection.provider.is_none();
            let scope = crate::services::input_requests::QuestionResume {
                project_id: session.project_id.clone(),
                project_root: cwd.to_string_lossy().into_owned(),
                selection,
            };
            (grants.clone(), user.id.clone(), scope)
        });
        let (steering, steering_input) = tokio::sync::mpsc::channel(16);
        Ok(PreparedChat {
            steering: Some(steering),
            notification_model: None,
            config: TurnConfig {
                spawn_host: None,
                initial_tool_names: None,
                model: "acp-agent".into(),
                tools: Vec::new(),
                rounds: TurnRounds::Bounded(1),
                max_tool_calls: 1,
                max_history_bytes: 1024 * 1024,
                max_tool_result_bytes: 16 * 1024,
                timeout: None,
            },
            provider: Arc::new(super::chat_acp::AcpModel {
                text_only: None,
                workflow: None,
                account: launch.account,
                pool: self.acp_sessions.clone(),
                owner_id: Some(user.id.clone()),
                config: launch.config,
                env: launch.env,
                cwd,
                consent: self.consent.clone(),
                session_id: session.id.clone(),
                model: selection.model.clone(),
                reasoning_effort: selection.reasoning_effort.clone(),
                response_style: selection.response_style.clone(),
                runtime_mode: selection.runtime_mode,
                persona: selection.persona.instructions().map(str::to_owned),
                question_branch,
                mcp,
                steering: std::sync::Mutex::new(Some(steering_input)),
            }),
            tools: executor,
        })
    }

    fn acp_cwd(&self, session: &SessionRecord) -> PathBuf {
        session
            .project_path
            .as_deref()
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .unwrap_or_else(|| self.project_root.clone())
    }

    fn acp_notification_model(
        &self,
        user: &AuthUser,
        session: &SessionRecord,
        selection: &TurnSelection,
        launch: AcpLaunch,
        registration: Option<(ProviderRegistry, Arc<dyn ProviderAdapter>)>,
    ) -> ChatNotificationModel {
        let owner = user.id.clone();
        let cwd = self.acp_cwd(session);
        let authority: Authority = {
            let auth = self.auth.clone();
            let owner = owner.clone();
            let session_id = session.id.clone();
            let project_id = session.project_id.clone();
            let project_path = session.project_path.clone();
            let default_root = self.project_root.clone();
            let cwd = cwd.clone();
            let provider_tool = format!("acp.{}", launch.config.id);
            Arc::new(move || {
                let (
                    auth,
                    owner,
                    session_id,
                    project_id,
                    project_path,
                    default_root,
                    cwd,
                    provider_tool,
                ) = (
                    auth.clone(),
                    owner.clone(),
                    session_id.clone(),
                    project_id.clone(),
                    project_path.clone(),
                    default_root.clone(),
                    cwd.clone(),
                    provider_tool.clone(),
                );
                let registration = registration.clone();
                Box::pin(async move {
                    if let Some((registry, adapter)) = registration
                        && !registry
                            .get_for_user(adapter.id(), &owner)
                            .is_some_and(|registered| Arc::ptr_eq(&registered, &adapter))
                    {
                        return false;
                    }
                    let root = auth
                        .with_database(move |db| {
                            let current = SessionService::new(db).get(&session_id, Some(&owner))?;
                            let Some(current) = current.filter(|session| {
                                session.user_id.as_deref() == Some(&owner)
                                    && session.status.as_deref() == Some("active")
                                    && session.project_id == project_id
                                    && session.project_path == project_path
                            }) else {
                                return Ok(None);
                            };
                            if !current.allows_local_execution(db, &owner)? {
                                return Ok(None);
                            }
                            let disabled =
                                UserService::new(db).get_settings(&owner)?.disabled_tools;
                            if is_tool_disabled(&provider_tool, &disabled.into_iter().collect()) {
                                return Ok(None);
                            }
                            let Some(project_id) = project_id else {
                                return Ok(Some(default_root));
                            };
                            Ok(ProjectService::new(db)
                                .get(&project_id, Some(&owner))?
                                .filter(|row| row.status.as_deref() == Some("active"))
                                .and_then(|row| row.root_path)
                                .map(PathBuf::from)
                                .filter(|path| path.is_absolute()))
                        })
                        .await;
                    let Ok(Some(root)) = root else {
                        return false;
                    };
                    let (cwd, root) =
                        tokio::join!(tokio::fs::canonicalize(cwd), tokio::fs::canonicalize(root));
                    matches!((cwd, root), (Ok(cwd), Ok(root)) if cwd.starts_with(&root))
                })
            })
        };
        let runner = Arc::new(AcpModel {
            text_only: Some(authority.clone()),
            workflow: None,
            account: launch.account,
            pool: None,
            owner_id: Some(owner),
            config: launch.config,
            env: launch.env,
            cwd,
            consent: self.consent.clone(),
            session_id: crate::db::identifiers::uuidv7().to_string(),
            model: selection.model.clone().filter(|model| !model.is_empty()),
            reasoning_effort: None,
            response_style: None,
            runtime_mode: Some(RuntimeMode::Supervised),
            persona: None,
            question_branch: false,
            mcp: None,
            steering: Mutex::new(None),
        });
        ChatNotificationModel::Provider(Arc::new(move |request, cancellation| {
            let (runner, authority) = (runner.clone(), authority.clone());
            Box::pin(async move {
                let messages = request.messages.into_iter().map(|message| {
                    json!({"role": message.role, "content": String::from_utf16_lossy(&message.content.0)})
                }).collect::<Vec<_>>();
                let result = runner
                    .stream(
                        json!({"messages": messages}),
                        &cancellation,
                        Arc::new(|_| Box::pin(async { Ok(()) })),
                    )
                    .await
                    .map_err(|_| "Notification provider did not finish its turn".to_owned())?;
                if result.interrupted || cancellation.is_cancelled() || !authority().await {
                    return Err(
                        "Notification provider authority changed or the turn was cancelled".into(),
                    );
                }
                Ok(result.content_text)
            })
        }))
    }

    /// A provider the owner can use on this gateway, chosen by its id. It must be an ACP agent the
    /// operator defined, visible to this owner, and available now.
    async fn registered_acp_turn(
        &self,
        user: &AuthUser,
        session: &SessionRecord,
        provider: &str,
        selection: &TurnSelection,
        disabled_tools: HashSet<String>,
        question_branch: bool,
        delivery_allowed_tools: Option<HashSet<String>>,
    ) -> Result<PreparedChat, PrepareError> {
        let not_configured = || PrepareError::refused(400, "PROVIDER_NOT_CONFIGURED");
        let registry = self.providers.as_ref().ok_or_else(not_configured)?;
        let adapter = registry
            .get_for_user(provider, &user.id)
            .ok_or_else(not_configured)?;
        let launch = adapter.acp_launch().ok_or_else(not_configured)?;
        if adapter.check_availability().await.is_err() {
            return Err(PrepareError::refused(409, "PROVIDER_UNAVAILABLE"));
        }
        let mut prepared = self.acp_turn(
            user,
            session,
            launch,
            selection,
            disabled_tools,
            question_branch,
            delivery_allowed_tools,
        )?;
        if let Some(launch) = local_acp_launch(adapter.as_ref(), &user.id, RuntimeMode::Supervised)
        {
            prepared.notification_model = Some(self.acp_notification_model(
                user,
                session,
                selection,
                launch,
                Some((registry.clone(), adapter)),
            ));
        }
        Ok(prepared)
    }
}

#[derive(Clone)]
struct Model {
    http: OpenAiHttp,
    cache_route: Value,
    cache_budget: Value,
    context_window: f64,
    context_identity: String,
    reasoning_effort: Option<String>,
    /// The turn's system prompt, which carries the response style the user chose.
    system: String,
}
impl Model {
    fn context_capacity(&self) -> (f64, f64) {
        let observed = MODEL_CONTEXT_LIMITS.observed(
            &self.context_identity,
            chrono::Utc::now().timestamp_millis(),
        );
        (
            effective_context_window(self.context_window, observed.map(|entry| entry.window)),
            observed.map_or(1.0, |entry| entry.scale),
        )
    }
}

impl TurnProvider for Model {
    fn input_token_budget(&self) -> usize {
        let observed = MODEL_CONTEXT_LIMITS.observed(
            &self.context_identity,
            chrono::Utc::now().timestamp_millis(),
        );
        let window = effective_context_window(self.context_window, observed.map(|o| o.window));
        if window <= 0.0 {
            return usize::MAX;
        }
        let scale = observed.map_or(1.0, |o| o.scale.max(1.0));
        let total = ((window * 0.85).floor() / scale).floor() as usize;
        total.saturating_sub(4 + crate::tools::token_estimator::estimate_tokens(&self.system))
    }
    fn compact_history<'a>(
        &'a self,
        input: super::chat_turn::CompactionInput<'a>,
        cancellation: &'a ProcessCancellation,
    ) -> Option<BoxFuture<'a, Option<super::chat_turn::GeneratedCheckpoint>>> {
        let (window, scale) = self.context_capacity();
        super::chat_compaction::schedule(
            &self.http,
            input,
            window,
            scale,
            &self.system,
            &self.cache_budget,
            cancellation,
        )
    }

    fn uses_saved_history_checkpoints(&self) -> bool {
        true
    }

    fn stream<'a>(
        &'a self,
        body: Value,
        cancellation: &'a ProcessCancellation,
        sink: EventSink,
    ) -> BoxFuture<'a, Result<ParsedStream, StreamFailure>> {
        let current_prompt = body["messages"]
            .as_array()
            .and_then(|messages| {
                messages
                    .iter()
                    .rposition(|message| message["role"] == "user")
            })
            .unwrap_or_default();
        self.stream_for_turn(body, current_prompt, f64::INFINITY, cancellation, sink)
    }

    fn stream_for_turn<'a>(
        &'a self,
        mut body: Value,
        current_prompt: usize,
        input_budget: f64,
        cancellation: &'a ProcessCancellation,
        sink: EventSink,
    ) -> BoxFuture<'a, Result<ParsedStream, StreamFailure>> {
        Box::pin(async move {
            let object = body
                .as_object_mut()
                .ok_or_else(|| StreamFailure::Other("Invalid model request".into()))?;
            let mut tools = match object.remove("tools") {
                Some(Value::Array(tools)) => tools,
                _ => Vec::new(),
            };
            let messages = object
                .get_mut("messages")
                .and_then(Value::as_array_mut)
                .ok_or_else(|| StreamFailure::Other("Invalid model request".into()))?;
            let current_prompt = current_prompt.min(messages.len()) + 1;
            messages.insert(0, json!({"role":"system","content":self.system}));
            let (window, scale) = self.context_capacity();
            let window_budget = if window > 0.0 {
                (window * INPUT_WINDOW_SHARE).floor()
            } else {
                f64::INFINITY
            };
            let token_limit = input_budget.min(window_budget) / scale;
            let mut usage = compute_context_usage(messages, &tools, window);
            let total = usage["total"].as_u64().unwrap_or_default() as f64;
            if total > token_limit || token_limit.is_nan() {
                if !fit_request_context(messages, &mut tools, current_prompt, token_limit) {
                    return Err(StreamFailure::RequestTooLarge);
                }
                usage = compute_context_usage(messages, &tools, window);
            }
            let estimated = usage["total"].as_u64().unwrap_or_default();
            if !tools.is_empty() {
                object.insert("tools".into(), Value::Array(tools));
            }
            // Sent only when the user chose a level, as the Node gateway does.
            if let Some(effort) = &self.reasoning_effort {
                body["reasoning_effort"] = json!(effort);
            }
            crate::services::context_budget::apply_context_caching(
                &mut body,
                &self.cache_route,
                &self.cache_budget,
            );
            if window > 0.0 {
                usage["type"] = json!("context_usage");
                sink(usage).await.map_err(StreamFailure::Other)?;
            }
            let mut rejected = None;
            let result = self
                .http
                .stream_observing_context(body, cancellation, sink, |rejection| {
                    rejected = Some(rejection);
                })
                .await;
            // The transport reports a context rejection as ContextTooLarge,
            // which carries the same status, message and parsed window as the
            // HTTP failure below. Normalize it so the remembered-window retry
            // budget (reported * 0.85, capped by the previous budget and the
            // scaled estimate, as in agent-loop.ts) actually runs on this
            // native path instead of falling through to a weaker refit.
            let result = match result {
                Err(StreamFailure::ContextTooLarge {
                    status,
                    message,
                    window,
                    input,
                }) => {
                    rejected = Some(crate::services::model_context_limit::ContextRejection {
                        window,
                        input,
                    });
                    Err(StreamFailure::Http { status, message })
                }
                other => other,
            };
            match (result, rejected) {
                (
                    Err(
                        StreamFailure::Http { status, message }
                        | StreamFailure::RetryableHttp {
                            status, message, ..
                        },
                    ),
                    Some(rejection),
                ) if !cancellation.is_cancelled() => {
                    let now = chrono::Utc::now().timestamp_millis();
                    if let Some(reported) = rejection.window {
                        MODEL_CONTEXT_LIMITS.remember(
                            &self.context_identity,
                            now,
                            reported,
                            rejection.input,
                            Some(estimated),
                        );
                    }
                    let observed = MODEL_CONTEXT_LIMITS.observed(&self.context_identity, now);
                    let retry_estimate =
                        estimated as f64 * observed.map_or(1.0, |entry| entry.scale);
                    let tighter = rejection.window.map_or(retry_estimate * 0.8, |reported| {
                        reported as f64 * INPUT_WINDOW_SHARE
                    });
                    let budget = tighter
                        .min(input_budget * 0.8)
                        .min(retry_estimate * 0.9)
                        .floor();
                    Err(StreamFailure::ContextRejected {
                        status,
                        message,
                        input_budget: budget,
                        reported_window: rejection.window.is_some(),
                    })
                }
                (result, _) => result,
            }
        })
    }
}

impl ChatFactory for SettingsChatFactory {
    fn record_user_message(&self, session_id: &str) {
        if let Some(pool) = &self.acp_sessions {
            pool.record_user_message(session_id);
        }
    }

    fn shutdown_sessions(&self) -> BoxFuture<'_, ()> {
        match &self.acp_sessions {
            Some(pool) => {
                let pool = pool.clone();
                Box::pin(async move {
                    pool.shutdown().await;
                })
            }
            None => Box::pin(async {}),
        }
    }

    fn prepare(
        &self,
        user: AuthUser,
        session: SessionRecord,
        selection: TurnSelection,
    ) -> BoxFuture<'_, Result<PreparedChat, PrepareError>> {
        Box::pin(async move {
            let id = user.id.clone();
            let (settings, is_owner) = match self
                .auth
                .with_read_database(move |db| {
                    let users = UserService::new(db);
                    let settings = users.get_settings_if_present(&id)?;
                    let is_owner = users.is_owner(&id)?;
                    Ok((settings, is_owner))
                })
                .await
                .map_err(|e| e.to_string())?
            {
                (Some(settings), is_owner) => (settings, is_owner),
                (None, is_owner) => {
                    let id = user.id.clone();
                    let settings = self
                        .auth
                        .worker()
                        .run(move |db| Ok(UserService::new(db).get_settings(&id)?))
                        .await
                        .map_err(|e| e.to_string())?;
                    (settings, is_owner)
                }
            };
            let disabled_tools: HashSet<String> = settings.disabled_tools.into_iter().collect();
            let api_keys: HashMap<String, String> = settings.api_keys.into_iter().collect();
            let checkpoint_every = checkpoint_interval(
                api_keys.get("JAIT_MAX_ROUNDS").map(String::as_str),
                self.default_checkpoint_interval,
            );
            let metadata: Value = session
                .metadata
                .as_deref()
                .and_then(|raw| serde_json::from_str(raw).ok())
                .unwrap_or_default();
            let todo_delivery = metadata.get("todoDelivery");
            let team_delivery = metadata.get("teamDelivery");
            // A persisted team scope must never disappear on subsequent turns or recovery.
            if let Some(team) = team_delivery
                && !team["allowedTools"].is_null()
                && !team["allowedTools"]
                    .as_array()
                    .is_some_and(|tools| tools.iter().all(Value::is_string))
            {
                return Err(PrepareError::refused(403, "TEAM_TOOL_SCOPE_INVALID"));
            }
            let explicit_native = selection.provider.as_deref() == Some("jait");
            let default_acp = selection.operator_acp
                || (!explicit_native
                    && api_keys.get("JAIT_CHAT_PROVIDER").map(String::as_str) == Some("acp"));
            let external_provider = selection.provider.as_deref().filter(|id| *id != "jait");
            if todo_delivery.is_some() && (external_provider.is_some() || default_acp) {
                return Err(PrepareError::refused(409, "TODO_REQUIRES_NATIVE_JAIT"));
            }

            let question_branch = metadata["branch"]["kind"] == "question";
            // ACP adapters can act directly on the host without an ACP permission callback.
            if selection.ask_mode && (external_provider.is_some() || default_acp) {
                return Err(PrepareError::refused(
                    400,
                    "CHAT_OPTION_UNSUPPORTED_FOR_PROVIDER",
                ));
            }
            let read_only = question_branch || selection.ask_mode;
            let delivery_allowed_tools: Option<HashSet<String>> = [todo_delivery, team_delivery]
                .into_iter()
                .flatten()
                .filter_map(|scope| scope["allowedTools"].as_array())
                .filter(|tools| !tools.is_empty())
                .map(|tools| {
                    tools
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect::<HashSet<_>>()
                })
                .reduce(|mut allowed, tools| {
                    allowed.retain(|name| tools.contains(name));
                    allowed
                });
            let llm_defaults = JaitLlmConfig::from_environment();
            let jait_backend = selection
                .routed_backend
                .or_else(|| JaitBackend::parse(&settings.jait_backend));
            if let Some(provider) = external_provider {
                return self
                    .registered_acp_turn(
                        &user,
                        &session,
                        provider,
                        &selection,
                        disabled_tools,
                        question_branch,
                        delivery_allowed_tools,
                    )
                    .await;
            }
            if default_acp {
                let config = self
                    .acp
                    .clone()
                    .ok_or("ACP chat is not enabled by the gateway operator")?;
                let mut prepared = self.acp_turn(
                    &user,
                    &session,
                    AcpLaunch {
                        account: None,
                        config: config.clone(),
                        env: Vec::new(),
                    },
                    &selection,
                    disabled_tools,
                    question_branch,
                    delivery_allowed_tools,
                )?;
                prepared.notification_model = Some(self.acp_notification_model(
                    &user,
                    &session,
                    &selection,
                    AcpLaunch {
                        account: None,
                        config,
                        env: Vec::new(),
                    },
                    None,
                ));
                return Ok(prepared);
            }
            let allowed_tools = if read_only {
                Some(
                    ask_mode_tools()
                        .iter()
                        .filter(|tool| {
                            delivery_allowed_tools
                                .as_ref()
                                .is_none_or(|allowed| allowed.contains(*tool))
                        })
                        .cloned()
                        .collect(),
                )
            } else {
                delivery_allowed_tools
            };
            // A stored team handoff narrows the turn's tools to its exact list
            // (reference index.ts intersections handoff tools with the turn's).
            let handoff = selection.handoff.clone();
            let allowed_tools = match (&handoff, &allowed_tools) {
                (Some(grant), Some(turn_tools)) if grant.allowed_tools.is_some() => Some(
                    grant
                        .allowed_tools
                        .as_ref()
                        .unwrap()
                        .iter()
                        .filter(|tool| turn_tools.contains(*tool))
                        .cloned()
                        .collect(),
                ),
                (Some(grant), None) => grant
                    .allowed_tools
                    .clone()
                    .map(|tools| tools.into_iter().collect()),
                _ => allowed_tools,
            };
            let consent_session_id = handoff
                .as_ref()
                .map(|grant| grant.consent_session_id.clone());
            let supervised_team_handoff = handoff
                .as_ref()
                .is_some_and(|grant| grant.requires_supervision());
            // A model the user picked for this turn replaces the saved one, and is refused when this
            // owner's backend cannot serve it.
            let resolved = resolve_jait_llm_config(ResolveJaitLlmOptions {
                config: &llm_defaults,
                api_keys: &api_keys,
                requested_model: selection
                    .model
                    .as_deref()
                    .or(settings.selected_model.as_deref()),
                jait_backend,
                strict_model: true,
            })
            .map_err(|error| {
                if selection.model.is_some() {
                    PrepareError::refused(400, "MODEL_NOT_CONFIGURED")
                } else {
                    PrepareError::from(error)
                }
            })?;
            let advertised = self.model_fetchers.as_ref().and_then(|fetchers| {
                fetchers.cached_context_window(
                    &resolved.openai_base_url,
                    &resolved.openai_api_key,
                    &resolved.openai_model,
                )
            });
            let context_window = effective_context_window(resolved.context_window, advertised);
            let context_identity = model_context_key(
                Some(resolved.backend.as_str()),
                &resolved.openai_base_url,
                &resolved.openai_model,
                Some(&resolved.openai_api_key),
                Some(&user.id),
            );
            let interactive = !read_only
                && handoff.is_none()
                && todo_delivery.is_none()
                && team_delivery.is_none();
            let (mut tools, mut executor) = super::chat_tools::project_tools_with_terminals(
                &user.id,
                &session.id,
                self.consent.clone(),
                super::chat_tools::ProjectToolOptions {
                    #[cfg(target_os = "linux")]
                    secret_files: self.secret_files.clone().filter(|_| interactive),
                    personal_tools: self.personal_tools.clone().filter(|_| {
                        interactive && allowed_tools.is_none() && selection.persona.id().is_none()
                    }),
                    chat_reviewer: self
                        .team_tools
                        .as_ref()
                        .filter(|_| {
                            interactive
                                && allowed_tools.is_none()
                                && selection.persona.id().is_none()
                        })
                        .and_then(|tools| tools.chat_reviewer()),
                    mcp_manager: match &self.external_mcp {
                        Some(hub) if interactive => hub.manager_if_owner(is_owner),
                        _ => None,
                    },
                    external: match &self.external_mcp {
                        Some(hub) if interactive && is_owner && hub.has_servers() => {
                            hub.tools(&user.id).await
                        }
                        _ => Vec::new(),
                    },
                    questions: self.questions.clone(),
                    disabled_tools: disabled_tools.clone(),
                    terminals: self.terminals.clone(),
                    file_backups: Some(self.auth.file_backups.clone()),
                    proposal_db: session.project_id.as_ref().map(|_| self.auth.worker()),
                    decision_db: Some(self.auth.worker()),
                    attachment_db: Some(self.auth.worker()),
                    meeting_notes_db: Some(self.auth.worker()),
                    messenger: self.messenger.clone(),
                    calendar: self.calendar.clone(),
                    thread_read_db: Some(self.auth.worker()),
                    thread_control: self.thread_control.clone(),
                    team_tools: self.team_tools.clone(),
                thread_read_db: Some(self.auth.worker()),
                thread_control: self.thread_control.clone(),
                memory_db: Some(self.auth.worker()),
                conversation_db: Some(self.auth.worker()),
                    query_tools: self.query_tools.clone(),
                    browser_tools: self
                        .browser_tools
                        .as_ref()
                        .map(|tools| tools.for_jait_turn(&user.id, &session.id, resolved.clone())),
                    floorplan: self.floorplan.clone(),
                    homeassistant: self.homeassistant.clone(),
                    allowed_tools: allowed_tools.as_ref(),
                    consent_session_id,
                    supervised_team_handoff,
                    unattended_project_read: unattended_project_read(&selection),
                    question_resume: None,
                },
            )?;
            super::chat_tools::enforce_session_authority(
                &mut executor,
                self.auth.clone(),
                self.project_root.clone(),
            );
            // Loop tools are mounted below only for top-level chats without a persona,
            // matching TS; a fresh chat can create its first goal by tool call.
            let mode_name = if selection.plan_mode {
                "plan"
            } else if selection.swarm_mode {
                "swarm"
            } else if selection.ask_mode {
                "ask"
            } else {
                "agent"
            };
            let mut system = system_prompt(selection.response_style.as_deref(), question_branch, mode_name);
            if let Some(instructions) = selection.persona.instructions() {
                system.push_str("\n\n");
                system.push_str(instructions);
            }
            if tools.iter().any(|tool| tool.name == "decision.evaluate")
                && crate::services::system_one::resolve_system_one(Some(&api_keys)).is_some()
            {
                system.push_str("\n\n");
                system.push_str(crate::services::system_one::SYSTEM_ONE_PROMPT);
            }
            // Loop tools are top-level-chat only, matching TS
            // `withoutLoopToolsForAgent` in tools/meta-tools.ts.
            let turn_tools: Arc<dyn TurnTools> = if let Some(loops) = &self.loops
                && selection.persona.id().is_none()
            {
                tools.extend(mounted_loop_tools(allowed_tools.as_ref(), &disabled_tools));
                Arc::new(SavedLoopTools {
                    project: executor,
                    loops: loops.clone(),
                    api_keys,
                    questions: self.questions.clone(),
                })
            } else {
                executor
            };
            let delegation_eligible = !read_only
                && allowed_tools.is_none()
                && !disabled_tools.contains("agent.spawn")
                && !disabled_tools.contains("agent");
            let mut initial_tool_names = if interactive
                && selection.persona.id().is_none()
                && allowed_tools.is_none()
                && tools.iter().any(|tool| tool.name == "tools.search")
            {
                system.push_str(
                    "\n\nUse tools.search to find additional tools when the request needs them.",
                );
                Some(super::chat_tools::initial_chat_tool_names()?)
            } else {
                None
            };
            if delegation_eligible
                && let Some(names) = &mut initial_tool_names
            {
                names.insert("agent".to_owned());
                names.insert("agent.spawn".to_owned());
            }
            // Project chats can reach the provider's limit after adding loop
            // tools. Keep the optional navigation card discoverable in the
            // registry without consuming a provider slot in that case.
            if initial_tool_names.is_none()
                && tools.iter().filter(|tool| !tool.compatibility_only).count()
                    > super::chat_turn::MAX_ADVERTISED_TOOLS
                && tools.iter().any(|tool| tool.name == "tools.search")
                && let Some(link) = tools.iter_mut().find(|tool| tool.name == "jait.link")
            {
                link.compatibility_only = true;
            }
            let provider_model = Model {
                context_window,
                context_identity,
                cache_route: json!({"backend":resolved.backend,"model":resolved.openai_model,"sessionId":session.id}),
                cache_budget: crate::services::context_budget::context_budget(
                    &std::env::var("JAIT_CONTEXT_BUDGET")
                        .ok()
                        .and_then(|raw| serde_json::from_str(&raw).ok())
                        .unwrap_or(Value::Null),
                ),
                http: OpenAiHttp::configured_for_backend(
                    &resolved.openai_base_url,
                    &resolved.openai_api_key,
                    &session.id,
                    Some(resolved.backend),
                )?,
                // Ollama's native endpoint rejects this field, so only other backends receive it.
                reasoning_effort: (resolved.backend != JaitBackend::Ollama)
                    .then(|| selection.reasoning_effort.clone())
                    .flatten(),
                system,
            };
            // Delegation is available to interactive agent/swarm turns whose
            // tool scope is unrestricted; children inherit this turn's
            // provider and executor, restricted per spawn request.
            static AGENT_SPAWN_DEFS: std::sync::LazyLock<Option<[Value; 2]>> =
                std::sync::LazyLock::new(|| {
                    let definition = crate::tools::agent_tools::definition("agent.spawn")?;
                    let mut agent = definition.clone();
                    agent["name"] = json!("agent");
                    let mut agent_spawn = definition.clone();
                    agent_spawn["name"] = json!("agent.spawn");
                    Some([agent, agent_spawn])
                });
            let spawn_host: Option<Arc<dyn super::chat_turn::SpawnHost>> =
                if delegation_eligible
                    && let Some([agent_def, agent_spawn_def]) = AGENT_SPAWN_DEFS.as_ref()
                {
                    let child_definitions = tools.clone();
                    tools.push(super::chat_tools::borrowed_turn_tool(agent_def, "agent"));
                    tools.push(super::chat_tools::borrowed_turn_tool(
                        agent_spawn_def,
                        "agent.spawn",
                    ));
                    let template = provider_model.clone();
                    let provider_for: super::sub_agent::ChildProviderFactory =
                        Arc::new(move |child_system, sub_agent_id| {
                            let mut model = template.clone();
                            model.system = child_system;
                            model.cache_route["sessionId"] = json!(sub_agent_id);
                            Arc::new(model)
                                as Arc<dyn super::chat_turn::TurnProvider>
                        });
                    Some(Arc::new(super::sub_agent::NativeSpawnHost::new(
                        provider_for,
                        turn_tools.clone(),
                        child_definitions,
                        resolved.openai_model.clone(),
                    )) as Arc<dyn super::chat_turn::SpawnHost>)
                } else {
                    None
                };
            Ok(PreparedChat {
                steering: None,
                config: TurnConfig {
                    spawn_host,
                    initial_tool_names,
                    model: resolved.openai_model.clone(),
                    tools,
                    rounds: TurnRounds::Continuous { checkpoint_every },
                    max_tool_calls: MAX_TOOL_CALLS_PER_ROUND,
                    max_history_bytes: 1024 * 1024,
                    max_tool_result_bytes: 16 * 1024,
                    timeout: None,
                },
                provider: Arc::new(provider_model),
                tools: if let Some(terminals) = self.terminals.clone() {
                    Arc::new(MonitoredChatTools {
                        tools: turn_tools,
                        terminals,
                    })
                } else {
                    turn_tools
                },
                notification_model: Some(ChatNotificationModel::Jait(resolved)),
            })
        })
    }
}

fn mounted_loop_tools(
    allowed_tools: Option<&HashSet<String>>,
    disabled_tools: &HashSet<String>,
) -> Vec<super::chat_turn::TurnTool> {
    loop_tools::definitions()
        .filter_map(|definition| {
            let name = definition["name"].as_str()?;
            (allowed_tools.is_none_or(|allowed| allowed.contains(name))
                && !is_tool_disabled(name, disabled_tools))
            .then(|| super::chat_tools::borrowed_turn_tool(definition, name))
        })
        .collect()
}

// Only gateway-resolved profiles and recorded self-checks can inherit the
// project read policy. A self-check can outlive its profile.
fn unattended_project_read(selection: &TurnSelection) -> bool {
    selection.persona.id().is_some()
        || selection
            .handoff
            .as_ref()
            .is_some_and(|grant| grant.self_check)
}

#[cfg(test)]
mod tests {
    use super::{PROMPT, mounted_loop_tools, system_prompt};
    use std::collections::HashSet;

    #[test]
    fn composed_registry_mounts_loop_tools_with_allow_and_disable_filters() {
        let all: Vec<String> = mounted_loop_tools(None, &HashSet::new())
            .into_iter()
            .map(|tool| tool.name)
            .collect();
        let mut sorted = all.clone();
        sorted.sort();
        assert_eq!(
            sorted,
            vec![
                "loop.check",
                "loop.goal",
                "loop.pause",
                "loop.progress",
                "loop.resume",
                "loop.status"
            ]
        );
        let allowed = HashSet::from(["loop.goal".to_owned()]);
        let allowed_names: Vec<String> = mounted_loop_tools(Some(&allowed), &HashSet::new())
            .into_iter()
            .map(|tool| tool.name)
            .collect();
        assert_eq!(allowed_names, vec!["loop.goal"]);
        let disabled = HashSet::from(["loop.resume".to_owned()]);
        let mut enabled: Vec<String> = mounted_loop_tools(None, &disabled)
            .into_iter()
            .map(|tool| tool.name)
            .collect();
        assert_eq!(enabled.len(), all.len() - 1);
        assert!(!enabled.iter().any(|name| name == "loop.resume"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn composed_runtime_installs_loop_gate_for_terminal_verification() {
        let factory = super::SettingsChatFactory::new(
            crate::routes::auth::AuthState::new(
                rusqlite::Connection::open_in_memory().unwrap(),
                "fixture-secret".into(),
            )
            .unwrap(),
            crate::security::consent_manager::ConsentManager::default(),
            std::env::temp_dir(),
        )
        .with_saved_loops(
            std::sync::Arc::new(|_, _, _| {}),
            std::sync::Arc::new(|_| Ok(())),
            std::env::temp_dir(),
            crate::services::background_command_monitor::BackgroundCommandMonitor::new(),
            None,
        );
        let loops = factory.loops.as_ref().expect("saved loops configured");
        assert!(
            loops.gate.is_some(),
            "composed loop tools must evaluate terminal verification checks"
        );
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn stored_self_check_reads_only_project_without_a_persona() {
        use super::{TurnSelection, unattended_project_read};
        use crate::{
            runtime::chat_tools::{ProjectToolOptions, project_tools_with_terminals},
            security::{
                consent_executor::{
                    ExecuteOptions, ExecutionOrigin, RuntimeMode, ToolExecutionContext,
                },
                consent_manager::ConsentManager,
            },
            services::team_handoff_authority::ThreadHandoff,
        };
        use serde_json::json;

        let mut grant = ThreadHandoff::relay(false, None, "origin", None);
        let ordinary_handoff = TurnSelection {
            handoff: Some(grant.clone()),
            ..Default::default()
        };
        assert!(!unattended_project_read(&ordinary_handoff));
        grant.self_check = true;
        let selection = TurnSelection {
            handoff: Some(grant),
            ..Default::default()
        };
        assert!(selection.persona.id().is_none());
        let consent = ConsentManager::default();
        let allowed = HashSet::from(["read".to_owned()]);
        let (_, executor) = project_tools_with_terminals(
            "owner",
            "self-check",
            consent.clone(),
            ProjectToolOptions {
                allowed_tools: Some(&allowed),
                consent_session_id: Some("origin".into()),
                supervised_team_handoff: true,
                unattended_project_read: unattended_project_read(&selection),
                ..Default::default()
            },
        )
        .unwrap();
        let context = ToolExecutionContext {
            user_id: "owner".into(),
            session_id: "self-check".into(),
            action_id: "read".into(),
            project_root: std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")),
            origin: ExecutionOrigin::Agent,
            runtime_mode: RuntimeMode::Supervised,
            cancellation: Default::default(),
            on_output: None,
            on_nested_event: None,
        };
        let input = json!({"path":"."});
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(3),
            executor.execute("read", &input, &context, ExecuteOptions::default()),
        )
        .await
        .expect("a project read should finish without prompting")
        .unwrap();
        assert!(result.ok, "{}", result.message);
        let data = result.data.unwrap();
        assert!(
            data["entries"]
                .as_array()
                .unwrap()
                .iter()
                .any(|entry| entry == "Cargo.toml")
        );
        assert_eq!(consent.pending_count(), 0);
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn stored_self_check_refuses_device_bound_project_in_composed_chat() {
        use super::{AuthUser, ChatFactory, SettingsChatFactory, TurnSelection, UserService};
        use crate::{
            db,
            routes::auth::AuthState,
            security::{
                consent_executor::{ExecutionOrigin, RuntimeMode, ToolExecutionContext},
                consent_manager::ConsentManager,
            },
            services::{sessions::SessionService, team_handoff_authority},
        };
        use serde_json::json;
        use std::{path::PathBuf, time::Duration};

        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let db = db::open_database(std::path::Path::new(":memory:")).unwrap();
        db::migrate_database(&db).unwrap();
        db.execute_batch(
            "INSERT INTO users (id, username, password_hash, created_at, updated_at)
                VALUES ('owner', 'owner', 'fixture', 'old', 'old');
             INSERT INTO nodes (node_id, user_id, first_seen_at, last_seen_at, created_at, updated_at)
                VALUES ('fixture-device', 'owner', 'old', 'old', 'old', 'old');
             INSERT INTO agent_threads (id, user_id, title, provider_id, model, runtime_mode,
                                        kind, skill_ids, status, created_at, updated_at)
                VALUES ('check', 'owner', 'Check', 'jait', 'fixture-model', 'full-access',
                        'delivery', '[]', 'idle', 1, 1);",
        )
        .unwrap();
        db.execute(
            "INSERT INTO projects (id, user_id, title, root_path, created_at, last_active_at, status)
             VALUES ('project', 'owner', 'Fixture', ?1, 'old', 'old', 'active')",
            [root.to_str().unwrap()],
        )
        .unwrap();
        db.execute(
            "INSERT INTO sessions (id, user_id, project_id, project_path, created_at, last_active_at, status)
             VALUES ('check', 'owner', 'project', ?1, 'old', 'old', 'active')",
            [root.to_str().unwrap()],
        )
        .unwrap();
        db.execute(
            "INSERT INTO session_state (session_id, key, value, updated_at)
             VALUES ('check', 'thread.personaSelfCheck', ?1, 1)",
            [json!(["read"]).to_string()],
        )
        .unwrap();
        UserService::new(&db).get_settings("owner").unwrap();
        db.execute(
            "UPDATE user_settings SET api_keys=?1 WHERE user_id='owner'",
            [
                json!({"OPENAI_API_KEY":"fixture-key", "OPENAI_BASE_URL":"http://127.0.0.1:9/v1"})
                    .to_string(),
            ],
        )
        .unwrap();

        let session = SessionService::new(&db)
            .get("check", Some("owner"))
            .unwrap()
            .unwrap();
        let handoff = team_handoff_authority::for_thread(&db, "owner", "check")
            .unwrap()
            .unwrap();
        assert!(handoff.self_check);
        let auth = AuthState::new(db, "fixture-secret".into()).unwrap();
        let consent = ConsentManager::default();
        let prepared = SettingsChatFactory::new(auth.clone(), consent.clone(), root.clone())
            .prepare(
                AuthUser {
                    id: "owner".into(),
                    username: "owner".into(),
                },
                session,
                TurnSelection {
                    provider: Some("jait".into()),
                    handoff: Some(handoff),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert!(prepared.config.tools.iter().any(|tool| tool.name == "read"));
        let context = ToolExecutionContext {
            user_id: "owner".into(),
            session_id: "check".into(),
            action_id: "read".into(),
            project_root: root,
            origin: ExecutionOrigin::Agent,
            runtime_mode: RuntimeMode::Supervised,
            cancellation: Default::default(),
            on_output: None,
            on_nested_event: None,
        };
        let input = json!({"path":"."});
        let read = || async {
            tokio::time::timeout(
                Duration::from_secs(3),
                prepared.tools.execute("read", &input, &context),
            )
            .await
            .expect("project read must settle without prompting")
            .unwrap()
        };
        let local = read().await;
        assert!(local.ok, "{}", local.message);
        assert!(
            local.data.unwrap()["entries"]
                .as_array()
                .unwrap()
                .iter()
                .any(|entry| entry == "Cargo.toml")
        );
        auth.with_database(|db| {
            db.execute(
                "UPDATE projects SET node_id='fixture-device' WHERE id='project'",
                [],
            )?;
            Ok(())
        })
        .await
        .unwrap();
        let remote = read().await;
        assert!(!remote.ok);
        assert_eq!(
            remote.message,
            "Project execution authority is no longer available"
        );
        assert!(remote.data.is_none());
        assert_eq!(consent.pending_count(), 0);
    }

    #[test]
    fn the_response_style_follows_the_base_prompt() {
        assert_eq!(system_prompt(None, false, "agent"), PROMPT);
        let caveman = system_prompt(Some("caveman"), false, "agent");
        assert!(
            caveman.starts_with(&format!(
                "{PROMPT}\n\n<responseStyle>\nWrite in concise caveman style."
            )),
            "{caveman}"
        );
        assert!(caveman.ends_with("\n</responseStyle>"), "{caveman}");
    }
}
