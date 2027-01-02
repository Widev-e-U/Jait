//! Consent-aware dispatch. Only authenticated server code constructs execution context;
//! model arguments never choose ownership, scheduler origin, or full-access mode.
//! The mandatory delegate supplies the local registry or remote routing implementation.
//! It captures its authenticated audit writer, matching the reference executor's audit
//! forwarding; this layer never duplicates tool audit entries or records dry-run effects.
//! The delegate retains node/path/sandbox/assessment boundaries and output limits.
use crate::{
    db::worker::DatabaseWorker,
    execution::process_runner::ProcessCancellation,
    security::{
        consent_manager::{ConsentManager, ConsentRequestPolicy, DecisionVia, RequestConsent},
        contracts::Risk,
        tool_permissions::{self, ConsentLevel, ToolPermission},
        trust_worker::TrustWorker,
    },
    services::users::UserService,
    tools::{remote_executor, tool_names::is_tool_disabled},
};
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{
    collections::{HashMap, HashSet},
    num::NonZeroU16,
    path::PathBuf,
    sync::{Arc, Mutex},
};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

const TOOL_DISABLED: &str = "Tool is disabled in user settings";
pub(crate) const ACCOUNT_TOOL_SETTINGS_UNAVAILABLE: &str = "Could not verify account tool settings";
const BROWSER_EVAL_TOOLS: [&str; 5] = [
    "browser.navigate",
    "browser.click",
    "browser.type",
    "browser.select",
    "browser.network",
];

/// A named task is an exact command the owner has approved. Never turn
/// recognized outgoing, privileged or irreversible actions into a routine.
pub(crate) fn machine_routine_allowed(command: &str) -> bool {
    !tool_permissions::classify_irreversible_command(command).irreversible
        && !super::agent_outgoing::outgoing("terminal.run", &json!({"command":command}), false)
        && !command
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .any(|word| {
                matches!(
                    word.to_ascii_lowercase().as_str(),
                    "sudo" | "doas" | "pkexec" | "runas" | "su"
                )
            })
}

pub fn supports_permanent_tool_approval(tool_name: &str) -> bool {
    !crate::tools::plan::CHANGES.contains(&tool_name)
        && !matches!(
            tool_name,
            "settings.update"
                | "machine.exec"
                | "machine.run"
                | "email_send"
                | "browser.eval"
                | "browser.profiles"
                | "browser.click"
        )
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ToolResult {
    pub ok: bool,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}
impl ToolResult {
    pub(crate) fn schedule_review_required() -> Self {
        Self {
            ok: false,
            message: "Review this job's action in Jobs before it can run.".into(),
            data: Some(json!({"scheduleReviewRequired":true})),
        }
    }

    pub fn message(ok: bool, message: impl Into<String>) -> Self {
        Self {
            ok,
            message: message.into(),
            data: None,
        }
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ExecutionOrigin {
    #[default]
    Agent,
    Mcp,
    /// Only settings.get/update on an authenticated personal session.
    McpAccount,
    PairedUpload,
    /// A foreground-only command on a turn-scoped ACP lease.
    AcpTerminal,
    User,
    Scheduler,
    Workflow,
    /// A step in a browser task or workflow started from an interactive chat.
    /// Never granted to scheduled jobs or the background plan runner.
    InteractiveBrowser,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RuntimeMode {
    #[default]
    Guarded,
    FullAccess,
    /// A team handoff running under the origin session's stored authority. Like
    /// `Guarded`, nothing is inherited: approve-all and prior session approvals
    /// never apply, and consent prompts route to the origin session.
    Supervised,
}
/// Internal context, deliberately not deserializable from model/tool arguments.
#[derive(Clone)]
pub struct ToolExecutionContext {
    pub user_id: String,
    pub session_id: String,
    pub action_id: String,
    pub project_root: PathBuf,
    pub origin: ExecutionOrigin,
    pub runtime_mode: RuntimeMode,
    pub cancellation: ProcessCancellation,
    pub on_output: Option<Arc<dyn Fn(String) + Send + Sync>>,
    pub on_nested_event: Option<Arc<dyn Fn(Value) + Send + Sync>>,
}
/// Keeps executor capacity and the bound effect authority with queued work.
#[derive(Clone)]
pub struct ToolDispatchPermit {
    _capacity: Arc<OwnedSemaphorePermit>,
    pub(crate) authority: Option<EffectAuthority>,
}

impl ToolDispatchPermit {
    pub(crate) fn new(
        capacity: Arc<OwnedSemaphorePermit>,
        authority: Option<EffectAuthority>,
    ) -> Self {
        Self {
            _capacity: capacity,
            authority,
        }
    }
}

pub type ToolDelegate = Arc<
    dyn for<'a> Fn(
            &'a str,
            &'a Value,
            &'a ToolExecutionContext,
            ToolDispatchPermit,
        ) -> BoxFuture<'a, Result<ToolResult, String>>
        + Send
        + Sync,
>;
/// The operator sees the exact destination and settings observed before
/// prompting. Only this bound effect can consume the individual decision.
pub(crate) struct ReviewedAction {
    pub summary: String,
    pub preview: Map<String, Value>,
    pub effect: ToolDelegate,
}
pub(crate) type ActionReviewer = Arc<
    dyn for<'a> Fn(
            &'a str,
            &'a Value,
            &'a ToolExecutionContext,
        ) -> BoxFuture<'a, Result<ReviewedAction, ToolResult>>
        + Send
        + Sync,
>;

/// Only the gateway can bind the reviewed browser action to its effect. No
/// review, consent decision or browser handle is accepted from tool arguments.
pub(crate) struct ReviewedBrowserAction {
    pub summary: String,
    pub preview: Map<String, Value>,
    pub navigates: bool,
    pub revoked: ProcessCancellation,
    pub effect: ToolDelegate,
}

pub(crate) type BrowserActionReviewer = Arc<
    dyn for<'a> Fn(
            &'a str,
            &'a Value,
            &'a ToolExecutionContext,
        ) -> BoxFuture<'a, Option<ReviewedBrowserAction>>
        + Send
        + Sync,
>;

/// Long-running browser operations stay on the gateway runtime. Only the
/// authenticated executor supplies the caller and the shorter effect context.
#[cfg(unix)]
pub(crate) type BrowserOperation = Arc<
    dyn for<'a> Fn(
            &'a ConsentAwareExecutor,
            &'a str,
            &'a Value,
            &'a ToolExecutionContext,
            &'a ToolExecutionContext,
        ) -> BoxFuture<'a, Result<ToolResult, String>>
        + Send
        + Sync,
>;

pub(crate) use super::agent_outgoing::Actor as AgentActor;
pub(crate) type AgentScope = Arc<
    dyn for<'a> Fn(&'a ToolExecutionContext) -> BoxFuture<'a, Result<Option<AgentActor>, String>>
        + Send
        + Sync,
>;

pub type EffectAuthority = Arc<
    dyn for<'a> Fn(&'a ToolExecutionContext) -> BoxFuture<'a, Result<(), String>> + Send + Sync,
>;

pub trait ToolTrust: Send + Sync {
    fn level<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<f64, String>>;
    fn record_approval<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<(), String>>;
}
impl ToolTrust for TrustWorker {
    fn level<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<f64, String>> {
        Box::pin(async move {
            self.get(name.into())
                .await
                .map(|state| f64::from(state.current_level))
                .map_err(|e| e.to_string())
        })
    }
    fn record_approval<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            self.approve(name.into())
                .await
                .map(|_| ())
                .map_err(|e| e.to_string())
        })
    }
}
#[derive(Clone, Copy, Default)]
pub struct ExecuteOptions {
    pub dry_run: bool,
    pub consent_timeout_ms: Option<f64>,
    /// Set only by the scheduler when the owner approved this job's exact revision,
    /// or the job is read-only or built in. Never derived from tool input.
    pub scheduler_approved: bool,
}
pub struct ConsentExecutorOptions {
    pub user_id: String,
    pub session_id: String,
    pub permissions: HashMap<String, ToolPermission>,
    pub session_approvals: HashSet<String>,
    pub profile_name: Option<String>,
    pub max_concurrent: NonZeroU16,
}
pub struct ConsentAwareExecutor {
    options: ConsentExecutorOptions,
    approvals: Mutex<HashSet<String>>,
    consent: ConsentManager,
    trust: Arc<dyn ToolTrust>,
    delegate: ToolDelegate,
    authority: Option<EffectAuthority>,
    agent_scope: Option<AgentScope>,
    external_tools: HashSet<String>,
    mcp_reviewer: Option<ActionReviewer>,
    chat_reviewer: Option<ActionReviewer>,
    mail_questions: Option<crate::services::input_requests::UserQuestionService>,
    personal_reviewer: Option<ActionReviewer>,
    web_reviewer: Option<ActionReviewer>,
    machine_reviewer: Option<ActionReviewer>,
    device_reviewer: Option<ActionReviewer>,
    browser_action_reviewer: Option<BrowserActionReviewer>,
    #[cfg(unix)]
    browser_operation: Option<BrowserOperation>,
    permits: Arc<Semaphore>,
    disabled_tools: HashSet<String>,
    account_tool_db: Option<DatabaseWorker>,
    allowed_tools: Option<HashSet<String>>,
    individual_tools: &'static [&'static str],
    /// Origin session of a team handoff: consent prompts and approve-all lookups
    /// are keyed to it instead of the executing thread session, as in the reference.
    consent_session_id: Option<String>,
    supervised_team_handoff: bool,
    thread_execution: bool,
    review_cached_status: bool,
}
impl ConsentAwareExecutor {
    pub fn new(
        options: ConsentExecutorOptions,
        consent: ConsentManager,
        trust: Arc<dyn ToolTrust>,
        delegate: ToolDelegate,
    ) -> Self {
        let approvals = Mutex::new(options.session_approvals.clone());
        let permits = Arc::new(Semaphore::new(usize::from(options.max_concurrent.get())));
        Self {
            options,
            approvals,
            consent,
            trust,
            delegate,
            authority: None,
            agent_scope: None,
            external_tools: HashSet::new(),
            mcp_reviewer: None,
            chat_reviewer: None,
            mail_questions: None,
            personal_reviewer: None,
            web_reviewer: None,
            machine_reviewer: None,
            device_reviewer: None,
            browser_action_reviewer: None,
            #[cfg(unix)]
            browser_operation: None,
            permits,
            disabled_tools: HashSet::new(),
            account_tool_db: None,
            allowed_tools: None,
            individual_tools: &[],
            consent_session_id: None,
            supervised_team_handoff: false,
            thread_execution: false,
            review_cached_status: false,
        }
    }
    pub(crate) fn with_reviewed_cached_status(mut self, enabled: bool) -> Self {
        self.review_cached_status = enabled;
        self
    }

    pub fn with_disabled_tools(mut self, disabled_tools: HashSet<String>) -> Self {
        self.disabled_tools = disabled_tools;
        self
    }
    #[cfg(unix)]
    pub(crate) fn with_browser_action_reviewer(
        mut self,
        review: Option<BrowserActionReviewer>,
    ) -> Self {
        self.browser_action_reviewer = review;
        self
    }

    #[cfg(unix)]
    pub(crate) fn with_browser_operation(mut self, op: Option<BrowserOperation>) -> Self {
        self.browser_operation = op;
        self
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn recording_authority(&self) -> Option<EffectAuthority> {
        self.authority.clone()
    }

    pub(crate) fn with_allowed_tools(mut self, allowed_tools: Option<HashSet<String>>) -> Self {
        self.allowed_tools = allowed_tools;
        self
    }
    /// Routes consent to the handoff's origin session. Set once at construction
    /// by the turn preparation path from the stored grant; never from tool input.
    pub(crate) fn with_individual_tools(mut self, names: &'static [&'static str]) -> Self {
        self.individual_tools = names;
        self
    }

    pub(crate) fn with_consent_session(mut self, consent_session_id: Option<String>) -> Self {
        self.consent_session_id = consent_session_id;
        self
    }
    /// Supervised handoffs inherit no trust: approve-all is ignored and
    /// approvals granted during the turn are not recorded for later calls.
    pub(crate) fn with_supervised_team_handoff(mut self, supervised: bool) -> Self {
        self.supervised_team_handoff = supervised;
        self
    }
    pub(crate) fn with_thread_execution(mut self, thread_execution: bool) -> Self {
        self.thread_execution = thread_execution;
        self
    }

    fn consent_session_id(&self, context: &ToolExecutionContext) -> String {
        self.consent_session_id
            .clone()
            .unwrap_or_else(|| context.session_id.clone())
    }

    fn turn_tool_denial(&self, name: &str) -> Option<&'static str> {
        if is_tool_disabled(name, &self.disabled_tools) {
            return Some(TOOL_DISABLED);
        }
        self.allowed_tools
            .as_ref()
            .filter(|allowed| !allowed.contains(name))
            .map(|_| "Tool is outside this session's allowed tool scope")
    }

    pub(crate) async fn tool_policy_denial(
        &self,
        name: &str,
        input: &Value,
    ) -> Option<&'static str> {
        if let Some(reason) = self.turn_tool_denial(name) {
            return Some(reason);
        }
        self.current_tool_denial(name, input, None).await
    }

    async fn current_tool_denial(
        &self,
        name: &str,
        input: &Value,
        reviewed_dependency: Option<&str>,
    ) -> Option<&'static str> {
        let database = self.account_tool_db.as_ref()?;
        let owner = self.options.user_id.clone();
        let Ok(disabled) = database
            .run(move |db| Ok(UserService::new(db).get_disabled_tools(&owner)?))
            .await
        else {
            return Some(ACCOUNT_TOOL_SETTINGS_UNAVAILABLE);
        };
        let disabled = disabled.into_iter().collect();
        let denies = |tool| is_tool_disabled(tool, &disabled);
        let blocked = denies(name)
            || (name == "read" && ["file.read", "file.list"].into_iter().any(denies))
            || (browser_opens_url(name, input) && denies("browser.navigate"))
            || (name == "browser.eval" && BROWSER_EVAL_TOOLS.into_iter().any(denies))
            || reviewed_dependency.is_some_and(denies)
            || (remote_executor::supports_target(name)
                && paired_tool_target(input)
                && remote_executor::disabled(name, &disabled));
        blocked.then_some(TOOL_DISABLED)
    }

    pub(crate) fn with_account_tool_db(mut self, database: Option<DatabaseWorker>) -> Self {
        self.account_tool_db = database;
        self
    }

    pub(crate) fn set_agent_scope(&mut self, scope: AgentScope) {
        self.agent_scope = Some(scope);
    }

    pub(crate) fn with_machine_reviewer(mut self, reviewer: Option<ActionReviewer>) -> Self {
        self.machine_reviewer = reviewer;
        self
    }

    pub(crate) fn with_device_reviewer(mut self, reviewer: Option<ActionReviewer>) -> Self {
        self.device_reviewer = reviewer;
        self
    }

    pub(crate) fn with_web_reviewer(mut self, reviewer: Option<ActionReviewer>) -> Self {
        self.web_reviewer = reviewer;
        self
    }

    pub(crate) fn with_mail_questions(
        mut self,
        questions: Option<crate::services::input_requests::UserQuestionService>,
    ) -> Self {
        self.mail_questions = questions;
        self
    }

    pub(crate) fn with_personal_reviewer(mut self, reviewer: Option<ActionReviewer>) -> Self {
        self.personal_reviewer = reviewer;
        self
    }

    pub(crate) fn with_chat_reviewer(mut self, reviewer: Option<ActionReviewer>) -> Self {
        self.chat_reviewer = reviewer;
        self
    }

    pub(crate) fn with_mcp_reviewer(mut self, reviewer: Option<ActionReviewer>) -> Self {
        self.mcp_reviewer = reviewer;
        self
    }

    pub(crate) fn with_external_tools(mut self, names: HashSet<String>) -> Self {
        self.external_tools = names;
        self
    }

    async fn agent_actor(
        &self,
        context: &ToolExecutionContext,
    ) -> Result<Option<AgentActor>, String> {
        let actor = match &self.agent_scope {
            Some(lookup) => lookup(context).await?,
            None => None,
        };
        // An unknown delegated actor still requires a new individual decision.
        if self.supervised_team_handoff
            || self.consent_session_id.is_some()
            || context.origin == ExecutionOrigin::Workflow
        {
            return Ok(Some(actor.unwrap_or_default()));
        }
        Ok(actor)
    }

    pub fn set_effect_authority(&mut self, authority: EffectAuthority) {
        self.authority = Some(authority);
    }
    pub fn session_approvals(&self) -> HashSet<String> {
        self.approvals.lock().unwrap().clone()
    }
    pub async fn execute(
        &self,
        name: &str,
        input: &Value,
        context: &ToolExecutionContext,
        options: ExecuteOptions,
    ) -> Result<ToolResult, String> {
        self.execute_with_delegate(name, input, context, options, &self.delegate)
            .await
    }

    /// Admit a host-supplied effect under the same policy as ordinary tool calls.
    /// A model can supply arguments to the registered delegate only.
    pub(crate) async fn execute_with_delegate(
        &self,
        name: &str,
        input: &Value,
        context: &ToolExecutionContext,
        options: ExecuteOptions,
        delegate: &ToolDelegate,
    ) -> Result<ToolResult, String> {
        if context.user_id != self.options.user_id || context.session_id != self.options.session_id
        {
            return Ok(ToolResult::message(
                false,
                "Tool context does not belong to this session",
            ));
        }
        if context.cancellation.is_cancelled() {
            return Ok(cancelled());
        }
        if let Some(reason) = self.tool_policy_denial(name, input).await {
            return Ok(ToolResult::message(false, reason));
        }
        if name == super::project_tool_batch::NAME && self.options.permissions.contains_key(name) {
            if context.origin == ExecutionOrigin::Scheduler {
                return Ok(ToolResult::message(
                    false,
                    "File batches require an interactive session",
                ));
            }
            return Ok(self.execute_project_batch(input, context, options).await);
        }
        self.execute_single(name, input, context, options, delegate)
            .await
    }

    async fn execute_project_batch(
        &self,
        input: &Value,
        context: &ToolExecutionContext,
        options: ExecuteOptions,
    ) -> ToolResult {
        let batch = match super::project_tool_batch::Batch::parse(input) {
            Ok(batch) => batch,
            Err(message) => return ToolResult::message(false, message),
        };
        let mut results = Vec::with_capacity(batch.steps.len());
        let mut ok = true;
        for (index, step) in batch.steps.iter().enumerate() {
            if context.cancellation.is_cancelled() {
                ok = false;
                break;
            }
            let mut action = context.clone();
            action.action_id = uuid::Uuid::new_v4().to_string();
            let result =
                if let Some(reason) = self.tool_policy_denial(&step.tool, &step.input).await {
                    ToolResult::message(false, reason)
                } else {
                    self.execute_single(&step.tool, &step.input, &action, options, &self.delegate)
                        .await
                        .unwrap_or_else(|_| ToolResult::message(false, "Step execution failed"))
                };
            ok = result.ok;
            results.push(step.report(index, result));
            if !ok {
                break;
            }
        }
        let message = if ok {
            "File batch completed"
        } else {
            "File batch stopped"
        };
        ToolResult {
            ok,
            message: message.into(),
            data: Some(json!({"results": results, "totalSteps": batch.steps.len()})),
        }
    }

    async fn execute_single(
        &self,
        name: &str,
        input: &Value,
        context: &ToolExecutionContext,
        options: ExecuteOptions,
        delegate: &ToolDelegate,
    ) -> Result<ToolResult, String> {
        // ToolParametersSchema.type is "object" in the shared tool contract.
        // Reject malformed model arguments before they can reach policy previews or a delegate.
        if !input.is_object() {
            return Ok(ToolResult::message(
                false,
                "Tool arguments must be an object",
            ));
        }
        // A persona's project-only read grant must never reach the device reviewer
        // or a remote delegate, even if a model supplies a hidden nodeId.
        if name == "read"
            && input.get("nodeId").is_some()
            && self
                .options
                .permissions
                .get(name)
                .is_some_and(|p| p.consent_level == ConsentLevel::None)
        {
            return Ok(ToolResult::message(false, "Expected a local project path."));
        }
        let targeted =
            crate::tools::remote_executor::supports_target(name) || name == "file.write_secret";
        // This terminal host has no SSH transport. Never drop an SSH
        // selector and execute the submitted command on the gateway or on
        // a paired device, even under a saved approval or full access.
        if targeted && crate::tools::remote_executor::has_ssh_target(input) {
            if input.get("nodeId").is_some_and(|node| !node.is_null()) {
                return Ok(ToolResult::message(
                    false,
                    crate::tools::remote_executor::CONFLICTING_TARGETS,
                ));
            }
            if crate::tools::remote_executor::terminal(name) {
                return Ok(ToolResult::message(
                    false,
                    "SSH terminal execution is unavailable on this host.",
                ));
            }
        }
        if targeted
            && input.get("nodeId").is_some_and(|node| {
                !node.is_null()
                    && node
                        .as_str()
                        .is_none_or(|id| id.trim().is_empty() || id.chars().any(char::is_control))
            })
        {
            return Ok(ToolResult::message(false, "Invalid device target."));
        }
        let machine_work = matches!(name, "machine.run" | "machine.exec");
        if crate::runtime::machines::tools::NAMES.contains(&name)
            && (self.authority.is_none()
                || self.machine_reviewer.is_none()
                || !self.options.permissions.contains_key(name)
                || !self.options.permissions.contains_key("terminal.run")
                || self.turn_tool_denial("terminal.run").is_some()
                || self.supervised_team_handoff
                || self.consent_session_id.is_some()
                || !matches!(
                    context.origin,
                    ExecutionOrigin::Agent | ExecutionOrigin::User | ExecutionOrigin::Mcp
                )
                || context.session_id.starts_with("channel:")
                || context.session_id != self.options.session_id
                || context.user_id != self.options.user_id
                || (name == "machine.run"
                    && self
                        .options
                        .permissions
                        .get("terminal.run")
                        .is_some_and(|p| {
                            p.allowed_commands.is_some() || p.denied_commands.is_some()
                        })))
        {
            return Ok(ToolResult::message(
                false,
                "Machine work requires an authorized project session with terminal access.",
            ));
        }
        let device_request = targeted && paired_tool_target(input);
        if device_request
            && (self.device_reviewer.is_none()
                || self.authority.is_none()
                || !self.options.permissions.contains_key(name)
                || !crate::tools::remote_executor::supports_target(name)
                || crate::tools::remote_executor::disabled(name, &self.disabled_tools)
                || self.supervised_team_handoff
                || self.consent_session_id.is_some()
                || !matches!(
                    context.origin,
                    ExecutionOrigin::Agent | ExecutionOrigin::User | ExecutionOrigin::Mcp
                )
                || context.session_id.starts_with("channel:"))
        {
            return Ok(ToolResult::message(
                false,
                "Device access requires a permitted tool in an interactive chat.",
            ));
        }
        let paired_upload = context.origin == ExecutionOrigin::PairedUpload;
        if paired_upload
            && (name != crate::runtime::tools_mount::OUTLOOK_PROJECT_UPLOAD
                || self.authority.is_none()
                || self.personal_reviewer.is_none())
        {
            return Ok(ToolResult::message(
                false,
                "Paired authority is restricted to the approved upload.",
            ));
        }
        let account_update = name == "settings.update";
        if context.origin == ExecutionOrigin::McpAccount
            && !account_update
            && name != "settings.get"
        {
            return Ok(ToolResult::message(
                false,
                "Settings access cannot authorize other tools.",
            ));
        }
        let plan_change = crate::tools::plan::CHANGES.contains(&name);
        let plan_tool = plan_change || crate::tools::plan::READS.contains(&name);
        let mail_change =
            self.personal_reviewer.is_some() && crate::tools::email_tools::is_change(name);
        let send_mail = matches!(name, "email_send" | "email_draft_send");
        if send_mail && !mail_change {
            return Ok(ToolResult::message(
                false,
                "Sending email requires an interactive mailbox.",
            ));
        }
        let mail_tool = mail_change || crate::tools::email_tools::is_read(name);
        if (account_update || name == "settings.get" || plan_tool || mail_tool)
            && (self.personal_reviewer.is_none()
                || self.supervised_team_handoff
                || self.consent_session_id.is_some()
                || !(matches!(
                    context.origin,
                    ExecutionOrigin::Agent | ExecutionOrigin::User
                ) || paired_upload
                    || (!plan_tool && !mail_tool && context.origin == ExecutionOrigin::McpAccount))
                || context.session_id.starts_with("channel:"))
        {
            return Ok(ToolResult::message(
                false,
                if mail_tool {
                    "Mail tools require an interactive personal chat."
                } else if plan_tool {
                    "Plan tools require an interactive personal chat."
                } else {
                    "Settings require an interactive personal chat."
                },
            ));
        }
        let chat_action = matches!(name, "chat.control" | "project.chat.create");
        if chat_action
            && (self.chat_reviewer.is_none()
                || self.supervised_team_handoff
                || self.consent_session_id.is_some()
                || !matches!(
                    context.origin,
                    ExecutionOrigin::Agent | ExecutionOrigin::User
                )
                || context.session_id.starts_with("channel:"))
        {
            return Ok(ToolResult::message(
                false,
                "Chat control requires an interactive local chat.",
            ));
        }
        let write_secret = name == "file.write_secret";
        if write_secret
            && (!self.options.permissions.contains_key(name)
                || !matches!(
                    context.origin,
                    ExecutionOrigin::User | ExecutionOrigin::Agent
                )
                || self.supervised_team_handoff
                || self.consent_session_id.is_some()
                || context.session_id.starts_with("channel:"))
        {
            return Ok(ToolResult::message(
                false,
                "Private writes require an interactive local Linux chat.",
            ));
        }
        let manage_mcp = matches!(name, "mcp.review_tools" | "mcp.add_server");
        if manage_mcp {
            if self.mcp_reviewer.is_none()
                || self.supervised_team_handoff
                || self.consent_session_id.is_some()
                || !matches!(
                    context.origin,
                    ExecutionOrigin::Agent | ExecutionOrigin::User
                )
                || context.session_id.starts_with("channel:")
            {
                return Ok(ToolResult::message(
                    false,
                    "MCP settings require an interactive owner session.",
                ));
            }
        } else if name.starts_with("mcp.") && !self.external_tools.contains(name) {
            return Ok(ToolResult::message(
                false,
                "The MCP tool is unavailable or requires review.",
            ));
        }
        let external_utcp = name
            .strip_prefix("utcp.")
            .is_some_and(|suffix| suffix.contains('.'));
        if external_utcp
            && (!self.external_tools.contains(name)
                || !matches!(
                    context.origin,
                    ExecutionOrigin::User | ExecutionOrigin::Agent
                )
                || self.supervised_team_handoff
                || self.consent_session_id.is_some()
                || context.session_id.starts_with("channel:"))
        {
            return Ok(ToolResult::message(
                false,
                "The UTCP tool is not available in this session.",
            ));
        }
        let permit = self
            .permits
            .clone()
            .try_acquire_owned()
            .map_err(|_| "tool execution capacity unavailable".to_string())?;
        let mut permission =
            tool_permissions::resolve_tool_permission(name, &self.options.permissions);
        // Opening a URL has both effects. A read-only browser grant or a saved
        // inspection approval must never substitute for navigation consent.
        let open_url = browser_opens_url(name, input);
        if open_url {
            if let Some(reason) = self.turn_tool_denial("browser.navigate") {
                return Ok(ToolResult::message(false, reason));
            }
            if permission.permission.risk == Risk::Low {
                permission.permission.risk = Risk::Medium;
            }
        }
        let web_request = self.web_reviewer.is_some() && matches!(name, "web.fetch" | "web.search");
        let external_mcp = name.starts_with("mcp.") && self.external_tools.contains(name);
        // Only a live provider grant can carry Full Access through MCP.
        // Use the chat policy for external requests without changing the
        // caller's identity or skipping preparation of the bound effect.
        let chat_origin = match context.origin {
            ExecutionOrigin::Agent | ExecutionOrigin::User => true,
            ExecutionOrigin::Mcp => {
                context.runtime_mode == RuntimeMode::FullAccess && (web_request || external_mcp)
            }
            _ => false,
        };
        let thread_execution =
            self.thread_execution || context.session_id.starts_with("thread-run-");
        let personal_chat = !thread_execution
            && chat_origin
            && context.runtime_mode != RuntimeMode::Supervised
            && !self.supervised_team_handoff
            && self.consent_session_id.is_none()
            && !context.session_id.starts_with("channel:")
            && !context.session_id.is_empty()
            && !context.user_id.is_empty()
            && context.user_id == self.options.user_id
            && context.session_id == self.options.session_id;
        let separate_effect = !personal_chat
            && (open_url
                || (name == "thread.control"
                    && matches!(input["action"].as_str(), Some("stop" | "interrupt"))));
        let trust_level = tokio::select! {
            biased;
            _ = context.cancellation.wait_cancelled() => return Ok(cancelled()),
            level = self.trust.level(name) => level?,
        };
        let summary = summary(name, input);
        let password_preview = crate::tools::browser_tools::password_preview(name, input);
        let preview = preview(name, password_preview.as_ref().unwrap_or(input));
        let mut requires = tool_permissions::requires_consent(
            Some(&permission.permission),
            trust_level,
            &self.approvals.lock().unwrap(),
        );
        if open_url && personal_chat {
            let navigation = tool_permissions::resolve_tool_permission(
                "browser.navigate",
                &self.options.permissions,
            );
            requires |= tool_permissions::requires_consent(
                Some(&navigation.permission),
                self.trust.level("browser.navigate").await?,
                &self.approvals.lock().unwrap(),
            );
        }
        let mut irreversible = None;
        let is_command_tool = matches!(
            name,
            "terminal.run" | "terminal.stream" | "execute" | "jait.terminal" | "machine.exec"
        );
        if is_command_tool && let Some(command) = input.get("command").and_then(Value::as_str) {
            let command_permission = if matches!(name, "execute" | "jait.terminal" | "machine.exec")
            {
                self.options
                    .permissions
                    .get("terminal.run")
                    .unwrap_or(&permission.permission)
            } else {
                &permission.permission
            };
            if !options.dry_run {
                let check = tool_permissions::is_command_allowed(command, Some(command_permission));
                if !check.allowed {
                    return Ok(ToolResult::message(
                        false,
                        format!("Command blocked: {}", check.reason.unwrap_or_default()),
                    ));
                }
            }
            irreversible = tool_permissions::classify_irreversible_command(command).reason;
        }
        // Elevated runs always re-ask, as the reference does, even when `command` is not a string.
        if is_command_tool && input.get("elevated") == Some(&Value::Bool(true)) {
            irreversible.get_or_insert("Runs with elevated privileges (sudo / UAC)");
        }
        let is_irreversible_command = irreversible.is_some();
        let profile_change = if name == "browser.profiles" {
            if context.session_id.trim().is_empty()
                || context.user_id.is_empty()
                || !matches!(
                    context.origin,
                    ExecutionOrigin::Agent | ExecutionOrigin::User | ExecutionOrigin::Mcp
                )
            {
                return Ok(ToolResult::message(
                    false,
                    "Browser profiles require an active signed-in chat.",
                ));
            }
            match crate::routes::browser_profiles::tool_change(input) {
                Ok(change) => change.is_some(),
                Err(message) => return Ok(ToolResult::message(false, message)),
            }
        } else {
            false
        };
        if profile_change {
            irreversible = Some(
                "Changes saved browser profiles or defaults, including access to saved sign-ins",
            );
        }
        let navigation = open_url || name == "browser.navigate";
        if navigation {
            irreversible = Some(
                "Approve this URL. A public site opens in an isolated browser shared with this chat and can load other public resources. Changing sites replaces the public session. Local previews stay on their approved origin.",
            );
        }
        let evaluation = name == "browser.eval";
        if evaluation {
            // Evaluation can read storage, submit forms and navigate. A restricted
            // tool set must not regain those effects through JavaScript.
            for required in BROWSER_EVAL_TOOLS {
                if let Some(reason) = self.turn_tool_denial(required) {
                    return Ok(ToolResult::message(false, reason));
                }
            }
            irreversible = Some(
                "Run this JavaScript once in the displayed page. It can read storage, send data and change the site.",
            );
        }
        let click = name == "browser.click";
        if click {
            irreversible = Some("Approve this exact browser action");
        }
        let discovery = matches!(name, "browser.observe" | "browser.extract");
        if discovery {
            irreversible = Some(
                "Send visible page text and control labels to the configured browser model. Review the data before approving.",
            );
        }
        let task = name == "browser.task";
        let task_image = name == "browser.screenshot" && input.get("purpose").is_some();
        if task {
            irreversible = Some(
                "Send the task and shared page observations to the configured System One model. Screenshots require separate approval.",
            );
        } else if task_image {
            irreversible = Some(
                "Send this screenshot of the current shared preview to the configured System One model",
            );
        }
        if manage_mcp {
            irreversible = Some(if name == "mcp.review_tools" {
                "Make these names, descriptions and schemas available to agents."
            } else {
                "Save this server configuration and connect at startup."
            });
        }
        if mail_change {
            irreversible = Some("Approve only this mailbox action.");
        }
        if plan_change {
            irreversible = Some("Changing a plan, run or checkout requires a separate decision.");
        }
        if account_update {
            irreversible =
                Some("This changes saved account settings and requires a separate decision.");
        }
        if chat_action {
            irreversible =
                Some("This action accesses another chat and requires a separate decision.");
        }
        if write_secret {
            irreversible = Some(
                "The API key will be stored as plaintext in a private file. A separate private prompt will ask for the key.",
            );
        }
        if device_request || name == "machine.exec" {
            irreversible.get_or_insert("Approve this action on the selected device only.");
        }
        let camera = matches!(name, "camera.install" | "camera.snapshot" | "camera.live");
        if camera {
            irreversible = Some(if name == "camera.install" {
                "Download verified Ultralytics weights to the gateway"
            } else {
                "Open the selected gateway camera once. Scene results including requested text enter chat"
            });
        }
        let outgoing_candidate =
            super::agent_outgoing::outgoing(name, input, self.external_tools.contains(name));
        let actor = if outgoing_candidate {
            self.agent_actor(context).await?
        } else {
            None
        };
        let outgoing = actor.is_some();
        if external_mcp {
            irreversible
                .get_or_insert("The request will be sent to a configured external MCP server.");
        }
        if external_utcp {
            irreversible
                .get_or_insert("The request will be sent to a configured local UTCP server.");
        }
        let outgoing_key = actor.as_ref().and_then(|actor| {
            if irreversible.is_some()
                || open_url
                || self.supervised_team_handoff
                || !permission.known_tool
                || self.consent_session_id.is_some()
            {
                return None;
            }
            actor.approval_key(context, name, input)
        });
        if outgoing {
            irreversible.get_or_insert("An agent is sending data or changing an external service.");
        }
        let workflow_change = context.origin == ExecutionOrigin::Workflow
            && matches!(name, "file.write" | "file.patch" | "terminal.run");
        let graph_write = matches!(name, "codegraph.index" | "codegraph.prepare_graphrag");
        if web_request {
            irreversible = Some("This sends a request to an external service.");
        }
        if graph_write {
            irreversible = Some("Build or export graph data for this project.");
        }
        if workflow_change {
            irreversible.get_or_insert("Approve this workflow action only.");
        }
        // Explicit device targets and project-bound device actions both need
        // a decision for that specific operation.
        let scoped_device_action = camera
            || device_request
            || name == "machine.exec"
            || self.individual_tools.contains(&name);
        let scoped_review = scoped_device_action
            || outgoing
            || web_request
            || graph_write
            || workflow_change
            || account_update
            || plan_change
            || mail_change
            || chat_action
            || write_secret
            || manage_mcp
            || external_mcp
            || external_utcp
            || context.origin == ExecutionOrigin::AcpTerminal
            || profile_change
            || navigation
            || click
            || evaluation
            || task
            || discovery
            || task_image;
        let use_profile = personal_chat
            && !outgoing
            && !scoped_device_action
            && !device_request
            && !profile_change;
        let individual = (scoped_review && !use_profile)
            || (thread_execution && (is_irreversible_command || separate_effect));
        if use_profile {
            irreversible = None;
        }
        let needs_consent = requires || irreversible.is_some() || individual || separate_effect;
        // Account approvals apply to interactive tools where the account owner authorized the call.
        // Jobs, workflows, channels, supervised handoffs, irreversible/elevated commands, and
        // action-approval tools keep their existing authority.
        let approval_user_id = (!thread_execution
            && !is_irreversible_command
            && !scoped_review
            && !open_url
            && !separate_effect
            && irreversible.is_none()
            && supports_permanent_tool_approval(name)
            && !self.supervised_team_handoff
            && !matches!(
                context.origin,
                ExecutionOrigin::Scheduler
                    | ExecutionOrigin::Workflow
                    | ExecutionOrigin::InteractiveBrowser
            )
            && !context.session_id.starts_with("channel:")
            && !context.user_id.is_empty()
            && permission.known_tool)
            .then(|| context.user_id.clone());
        let has_saved_approval = outgoing_key
            .as_ref()
            .is_some_and(|key| self.consent.has_tool_approval(&context.user_id, key))
            || !individual
                && context.runtime_mode != RuntimeMode::FullAccess
                && needs_consent
                && approval_user_id
                    .as_deref()
                    .is_some_and(|user_id| self.consent.has_tool_approval(user_id, name));
        // Consent belongs to the handoff's origin session, not the executing thread.
        // Supervised handoffs never inherit approve-all (TS consent-executor.ts:217).
        let consent_session_id = self.consent_session_id(context);
        let approve_all = !thread_execution
            && !self.supervised_team_handoff
            && self
                .consent
                .is_approve_all_enabled_for_session(&consent_session_id);
        // A scheduled check can have a scoped grant with a supervised provider.
        // Ordinary project tools use that grant without asking in Chat.
        let within_thread_grant = thread_execution
            && irreversible.is_none()
            && matches!(
                permission.permission.consent_level,
                ConsentLevel::None | ConsentLevel::Once
            );
        let skip_prompt = has_saved_approval
            || (!individual
                && (context.runtime_mode == RuntimeMode::FullAccess || within_thread_grant))
            || !needs_consent
            || (!individual && irreversible.is_none() && approve_all);
        if options.dry_run {
            let input = if name == "mcp.add_server"
                || write_secret
                || account_update
                || password_preview.is_some()
            {
                Value::Object(preview.clone())
            } else {
                input.clone()
            };
            return Ok(ToolResult {
                ok: true,
                message: "Dry-run: showing plan without executing".into(),
                data: Some(
                    json!({"dryRun":true,"toolName":name,"input":input,"summary":summary,"preview":preview,"requiresConsent":!send_mail && !skip_prompt,"requiresEmailConfirmation":send_mail,"trustLevel":js_number(trust_level),"risk":permission.permission.risk,"policy":{"profileName":self.options.profile_name,"consentLevel":permission.permission.consent_level,"description":permission.permission.description,"knownTool":permission.known_tool,"source":permission.source}}),
                ),
            });
        }
        // Scheduled executions do not inherit chat trust, full access, or approve-all.
        if context.origin == ExecutionOrigin::Scheduler {
            if name == "settings.update" || irreversible.is_some() {
                return Ok(ToolResult::message(
                    false,
                    "This action requires interactive approval and cannot run as a scheduled job.",
                ));
            }
            if !options.scheduler_approved {
                return Ok(ToolResult::schedule_review_required());
            }
            return self
                .run_tool(name, input, context, Arc::new(permit), delegate, None)
                .await;
        }
        if scoped_device_action {
            irreversible
                .get_or_insert("The action on the paired device requires individual approval");
        } else if individual {
            irreversible.get_or_insert("ACP requires explicit approval for each command");
        }
        if context.cancellation.is_cancelled() {
            return Ok(cancelled());
        }
        let reviewed = if click || evaluation {
            let Some(reviewer) = &self.browser_action_reviewer else {
                return Ok(ToolResult::message(
                    false,
                    "Browser action review is unavailable.",
                ));
            };
            if !matches!(
                context.origin,
                ExecutionOrigin::Agent
                    | ExecutionOrigin::User
                    | ExecutionOrigin::Mcp
                    | ExecutionOrigin::InteractiveBrowser
            ) || context.user_id.is_empty()
                || context.session_id.is_empty()
                || context.session_id.starts_with("channel:")
            {
                return Ok(ToolResult::message(
                    false,
                    "Browser actions require an interactive chat.",
                ));
            }
            if let Some(authority) = &self.authority
                && let Err(reason) = authority(context).await
            {
                return Ok(ToolResult::message(false, reason));
            }
            let review = tokio::select! { biased;
                ()=context.cancellation.wait_cancelled()=>return Ok(cancelled()),
                result=reviewer(name,input,context)=>result,
            };
            let Some(review) = review.filter(|r| !r.revoked.is_cancelled()) else {
                return Ok(ToolResult::message(
                    false,
                    if evaluation {
                        "JavaScript needs a fresh, shared public browser with a verified current page and no private handoff."
                    } else {
                        "Could not verify a unique, visible control on this shared preview."
                    },
                ));
            };
            if review.navigates
                && let Some(reason) = self
                    .tool_policy_denial("browser.navigate", &Value::Null)
                    .await
            {
                return Ok(ToolResult::message(false, reason));
            }
            Some(review)
        } else {
            None
        };
        let reviewed_dependency = reviewed
            .as_ref()
            .filter(|action| action.navigates)
            .map(|_| "browser.navigate");
        let bound = if device_request
            || machine_work
            || manage_mcp
            || chat_action
            || account_update
            || plan_change
            || mail_change
            || web_request
        {
            if let Some(authority) = &self.authority
                && let Err(reason) = authority(context).await
            {
                return Ok(ToolResult::message(false, reason));
            }
            let Some(reviewer) = (if machine_work {
                &self.machine_reviewer
            } else if device_request {
                &self.device_reviewer
            } else if web_request {
                &self.web_reviewer
            } else if account_update || plan_change || mail_change {
                &self.personal_reviewer
            } else if chat_action {
                &self.chat_reviewer
            } else {
                &self.mcp_reviewer
            }) else {
                return Ok(ToolResult::message(false, "Action review unavailable."));
            };
            let review = tokio::select! {biased;
                ()=context.cancellation.wait_cancelled()=>return Ok(cancelled()),
                result=reviewer(name,input,context)=>result,
            };
            match review {
                Ok(review) => Some(review),
                Err(response) => return Ok(response),
            }
        } else {
            None
        };
        let (summary, preview, delegate) = match (&reviewed, &bound) {
            (Some(review), _) => (
                review.summary.clone(),
                review.preview.clone(),
                &review.effect,
            ),
            (_, Some(review)) => (
                review.summary.clone(),
                review.preview.clone(),
                &review.effect,
            ),
            _ => (summary, preview, delegate),
        };
        if send_mail {
            if thread_execution {
                return Ok(ToolResult::message(
                    false,
                    "This action requires authorization in a chat.",
                ));
            }
            let Some(questions) = &self.mail_questions else {
                return Ok(ToolResult::message(
                    false,
                    "Email was not sent. Chat questions are unavailable.",
                ));
            };
            let confirmed = tokio::select! {
                biased;
                _ = context.cancellation.wait_cancelled() => return Ok(cancelled()),
                answer = crate::tools::user_ask::confirm_email(questions, &context.session_id, &context.user_id, &preview) => answer,
            };
            if !confirmed {
                return Ok(ToolResult::message(
                    false,
                    "Email was not sent. The user did not confirm delivery.",
                ));
            }
            if self.agent_actor(context).await? != actor {
                return Ok(ToolResult::message(
                    false,
                    "The agent changed during confirmation.",
                ));
            }
            return self
                .run_tool(
                    name,
                    input,
                    context,
                    Arc::new(permit),
                    delegate,
                    reviewed_dependency,
                )
                .await;
        }
        // Resolve and validate the exact effect even when no dialog is needed.
        if skip_prompt {
            if outgoing_candidate && self.agent_actor(context).await? != actor {
                return Ok(ToolResult::message(
                    false,
                    "The agent changed before execution.",
                ));
            }
            let result = self
                .run_tool(
                    name,
                    input,
                    context,
                    Arc::new(permit),
                    delegate,
                    reviewed_dependency,
                )
                .await?;
            if result.ok && !thread_execution && !has_saved_approval {
                self.trust.record_approval(name).await?;
            }
            return Ok(result);
        }
        // A Thread cannot enqueue a review, even through its originating Chat.
        if thread_execution
            || self
                .agent_actor(context)
                .await?
                .is_some_and(|actor| actor.thread.is_some())
        {
            return Ok(ToolResult::message(
                false,
                "This action requires authorization in a chat.",
            ));
        }
        let request = RequestConsent {
            action_id: context.action_id.clone(),
            tool_name: name.into(),
            summary: irreversible
                .map(|reason| format!("{summary} — {reason}"))
                .unwrap_or(summary),
            preview,
            risk: if irreversible.is_some() {
                Risk::High
            } else {
                permission.permission.risk
            },
            policy: ConsentRequestPolicy {
                consent_level: if irreversible.is_some() {
                    ConsentLevel::Dangerous
                } else {
                    permission.permission.consent_level
                },
                description: irreversible
                    .unwrap_or(&permission.permission.description)
                    .into(),
                known_tool: permission.known_tool,
                source: permission.source,
            },
            session_id: consent_session_id.clone(),
            timeout_ms: options.consent_timeout_ms,
        };
        // When the profile actually requests a decision, bind it to the
        // displayed effect. This does not decide whether to prompt.
        let exact_decision = scoped_review
            && (individual || permission.permission.consent_level != ConsentLevel::Once);
        let mut consent = if let Some(key) = outgoing_key {
            self.consent
                .request_outgoing_consent(request, context.user_id.clone(), key)?
        } else if exact_decision {
            self.consent.request_individual_consent(request)?
        } else if self.review_cached_status
            && Arc::ptr_eq(delegate, &self.delegate)
            && context.origin == ExecutionOrigin::Agent
            && context.runtime_mode == RuntimeMode::Guarded
            && self.consent_session_id.is_none()
            && !self.supervised_team_handoff
            && !self.external_tools.contains(name)
            && !context.user_id.is_empty()
            && request.policy.known_tool
            && request.risk == Risk::Low
            && irreversible.is_none()
            && !separate_effect
            && crate::routes::messenger::NativeMessengerService::is_cached_status_call(name, input)
        {
            self.consent.request_reviewed_cached_status(
                request,
                context.user_id.clone(),
                context.cancellation.clone(),
                approval_user_id,
            )?
        } else {
            self.consent
                .request_consent_for_user(request, approval_user_id)?
        };
        // Hold admission until a dropped wait has removed its pending approval too.
        let mut pending = PendingConsent {
            manager: self.consent.clone(),
            id: Some(consent.id.clone()),
            permit: Some(permit),
        };
        let decision = tokio::select! {
            biased;
            _=context.cancellation.wait_cancelled()=>return Ok(cancelled()),
            ()=async {
                match &reviewed {
                    Some(review)=>review.revoked.wait_cancelled().await,
                    None=>std::future::pending().await,
                }
            }=>return Ok(ToolResult::message(false,"Browser sharing ended during approval.")),
            decision=consent.wait()=>decision?,
        };
        pending.id = None;
        if !decision.approved
            || (exact_decision
                && !matches!(
                    decision.decided_via,
                    DecisionVia::Click | DecisionVia::Voice
                ))
        {
            return Ok(ToolResult {
                ok: false,
                message: if decision.decided_via == DecisionVia::Timeout {
                    format!("Consent timed out for {name}")
                } else {
                    format!(
                        "User rejected {name}: {}",
                        decision.reason.as_deref().unwrap_or("no reason given")
                    )
                },
                data: Some(json!({"consentRejected":true,"decidedVia":decision.decided_via})),
            });
        }
        if outgoing_candidate && self.agent_actor(context).await? != actor {
            return Ok(ToolResult::message(
                false,
                "The agent changed during approval.",
            ));
        }
        let permit = pending.permit.take().expect("consent admission permit");
        let result = self
            .run_tool(
                name,
                input,
                context,
                Arc::new(permit),
                delegate,
                reviewed_dependency,
            )
            .await?;
        // An explicit once or forever decision only grants its chosen scope.
        if result.ok && !exact_decision && decision.approval_scope.is_none() {
            self.trust.record_approval(name).await?;
            // Supervised handoffs do not record approvals for later calls (TS :275-277
            // is unreachable for them because the reference gives the executor an empty
            // approval set); the in-memory set here is per-turn, so suppress insertion.
            if permission.permission.consent_level == ConsentLevel::Once
                && !self.supervised_team_handoff
            {
                self.approvals.lock().unwrap().insert(name.into());
            }
        }
        Ok(result)
    }
    fn dispatch_effect<'a>(
        &'a self,
        name: &'a str,
        input: &'a Value,
        ctx: &'a ToolExecutionContext,
        caller: &'a ToolExecutionContext,
        permit: Arc<OwnedSemaphorePermit>,
        delegate: &'a ToolDelegate,
    ) -> BoxFuture<'a, Result<ToolResult, String>> {
        #[cfg(not(unix))]
        let _ = caller;
        #[cfg(unix)]
        if matches!(
            name,
            "browser.record" | "browser.workflow.run" | "browser.task"
        ) && let Some(run) = &self.browser_operation
        {
            // Every nested action must acquire its own permit and consent. The
            // browser has a separate bound for retained operations.
            drop(permit);
            return run(self, name, input, ctx, caller);
        }
        delegate(
            name,
            input,
            ctx,
            ToolDispatchPermit::new(permit, self.authority.clone()),
        )
    }

    async fn run_tool(
        &self,
        name: &str,
        input: &Value,
        context: &ToolExecutionContext,
        permit: Arc<OwnedSemaphorePermit>,
        delegate: &ToolDelegate,
        reviewed_dependency: Option<&str>,
    ) -> Result<ToolResult, String> {
        if context.cancellation.is_cancelled() {
            return Ok(cancelled());
        }
        if let Some(authority) = &self.authority
            && let Err(reason) = authority(context).await
        {
            return Ok(ToolResult::message(false, reason));
        }
        if context.cancellation.is_cancelled() {
            return Ok(cancelled());
        }
        if let Some(reason) = self
            .current_tool_denial(name, input, reviewed_dependency)
            .await
        {
            return Ok(ToolResult::message(false, reason));
        }
        if context.cancellation.is_cancelled() {
            return Ok(cancelled());
        }
        let Some(authority) = &self.authority else {
            return self
                .dispatch_effect(name, input, context, context, permit, delegate)
                .await;
        };
        if self.account_tool_db.is_some() {
            // The saved policy read can yield while project authority changes.
            if let Err(reason) = authority(context).await {
                return Ok(ToolResult::message(false, reason));
            }
            if context.cancellation.is_cancelled() {
                return Ok(cancelled());
            }
        }
        // The effect gets its own token, so revoked project authority stops this effect alone
        // and is reported as a refusal rather than as a user cancellation.
        let effect = ProcessCancellation::default();
        let mut effect_context = context.clone();
        effect_context.cancellation = effect.clone();
        // A caller abort must also stop effects retained by another executor task.
        struct CancelEffectOnDrop(ProcessCancellation);
        impl Drop for CancelEffectOnDrop {
            fn drop(&mut self) {
                self.0.cancel();
            }
        }
        let _effect_guard = CancelEffectOnDrop(effect.clone());
        let mut running =
            self.dispatch_effect(name, input, &effect_context, context, permit, delegate);
        let revoked = tokio::select! {
            biased;
            result = &mut running => return result,
            reason = watch_project_authority(authority, context) => reason,
        };
        effect.cancel();
        match (running.await, revoked) {
            (Ok(result), _) => Ok(result),
            (Err(_), Some(reason)) => Ok(ToolResult::message(false, reason)),
            (Err(_), None) if context.cancellation.is_cancelled() => Ok(cancelled()),
            (Err(error), None) => Err(error),
        }
    }
}

fn browser_opens_url(name: &str, input: &Value) -> bool {
    matches!(name, "browser.open" | "browser.inspect") && input.get("url").is_some()
}

fn paired_tool_target(input: &Value) -> bool {
    input["nodeId"].as_str().is_some_and(|id| {
        !matches!(
            id.trim().to_ascii_lowercase().as_str(),
            "gateway" | "local" | "this"
        )
    })
}

/// Recheck period for project authority while an admitted effect runs. A revoked effect therefore
/// stops within one period, without a per-tool wake-up or a separate registry of running effects.
const EFFECT_AUTHORITY_RECHECK: std::time::Duration = std::time::Duration::from_millis(500);

/// Returns the revocation reason once project authority fails, or `None` if the caller cancels
/// first. It never completes otherwise, so the caller's `select!` keeps waiting on the effect.
pub(crate) async fn watch_project_authority(
    authority: &EffectAuthority,
    context: &ToolExecutionContext,
) -> Option<String> {
    loop {
        tokio::select! {
            biased;
            _ = context.cancellation.wait_cancelled() => return None,
            _ = tokio::time::sleep(EFFECT_AUTHORITY_RECHECK) => {}
        }
        if let Err(reason) = authority(context).await {
            return Some(reason);
        }
    }
}
struct PendingConsent {
    manager: ConsentManager,
    id: Option<String>,
    permit: Option<OwnedSemaphorePermit>,
}
impl Drop for PendingConsent {
    fn drop(&mut self) {
        if let Some(id) = self.id.take() {
            let Some(entry) = self.manager.claim_cancelled(&id) else {
                return;
            };
            let manager = self.manager.clone();
            let permit = self.permit.take();
            // Persistence may block: keep the permit through deferred finalization.
            tokio::task::spawn_blocking(move || {
                let _permit = permit;
                let _ = manager.finalize_cancelled(entry);
            });
        }
    }
}
fn cancelled() -> ToolResult {
    ToolResult::message(false, "Cancelled")
}
// Preserve JSON.stringify number spelling, including null for non-finite values.
fn js_number(value: f64) -> Value {
    serde_json::from_str(ryu_js::Buffer::new().format(value)).unwrap_or(Value::Null)
}
fn js_text(value: Option<&Value>) -> String {
    match value {
        None => "undefined".into(),
        Some(Value::Null) => "null".into(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Object(_)) => "[object Object]".into(),
        Some(Value::Array(items)) => items
            .iter()
            .map(|v| {
                if v.is_null() {
                    String::new()
                } else {
                    js_text(Some(v))
                }
            })
            .collect::<Vec<_>>()
            .join(","),
        Some(Value::Number(v)) => ryu_js::Buffer::new()
            .format(v.as_f64().unwrap_or_default())
            .to_string(),
        Some(v) => v.to_string(),
    }
}
fn value_or(input: &Value, key: &str, fallback: &str) -> String {
    match input.get(key) {
        None | Some(Value::Null) => fallback.into(),
        Some(v) => js_text(Some(v)),
    }
}
fn summary(name: &str, input: &Value) -> String {
    match name {
        "terminal.run" | "execute" | "jait.terminal" => {
            format!("Run command: {}", value_or(input, "command", "(unknown)"))
        }
        "browser.profiles" => format!(
            "Browser profile action: {}",
            value_or(input, "action", "unknown")
        ),
        "terminal.stream" => "Open a new terminal session".into(),
        "file.write" => format!("Write to file: {}", value_or(input, "path", "(unknown)")),
        "file.patch" => format!("Patch file: {}", value_or(input, "path", "(unknown)")),
        "file.read" => format!("Read file: {}", value_or(input, "path", "(unknown)")),
        "homeassistant.assist" => input["text"].as_str().map_or_else(
            || "Ask Home Assistant".to_owned(),
            |text| format!("Send “{text}” to Home Assistant"),
        ),
        "homeassistant.call_service" => {
            let service = format!(
                "{}.{}",
                js_text(input.get("domain")),
                js_text(input.get("service"))
            );
            let target = match input.get("entity_id") {
                Some(Value::Array(items)) => items
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(", "),
                Some(Value::String(target)) => target.clone(),
                _ => String::new(),
            };
            if target.is_empty() {
                format!("Call Home Assistant {service}")
            } else {
                format!("Call Home Assistant {service} for {target}")
            }
        }
        "os.install" => format!(
            "Install package: {}",
            value_or(input, "package", "(unknown)")
        ),
        "os.query" => format!("Query OS: {}", value_or(input, "type", "(unknown)")),
        "computer.session" if input["action"] == "start" => format!(
            "Start visible computer control on {}",
            value_or(input, "nodeId", "the selected desktop")
        ),
        "computer.session" => format!("{} computer control", value_or(input, "action", "Manage")),
        "computer.act" => format!("Computer input: {}", value_or(input, "action", "action")),
        "computer.observe" => "Capture the controlled computer screen".into(),
        "surfaces.start" => format!("Start surface: {}", value_or(input, "type", "(unknown)")),
        "surfaces.stop" => format!("Stop surface: {}", value_or(input, "id", "(unknown)")),
        _ => format!("Execute tool: {name}"),
    }
}
fn fields(input: &Value, keys: &[&str]) -> Map<String, Value> {
    keys.iter()
        .filter_map(|key| input.get(*key).map(|v| ((*key).into(), v.clone())))
        .collect()
}
fn preview(name: &str, input: &Value) -> Map<String, Value> {
    match name {
        "settings.update" => Map::from_iter([(
            "fields".into(),
            json!(input.as_object().map(|o| o.keys().collect::<Vec<_>>())),
        )]),
        "mcp.add_server" => fields(input, &["name", "transport"]),
        "file.write_secret" => fields(
            input,
            &[
                "path",
                "jsonPointer",
                "marker",
                "mcpServerId",
                "mcpHeader",
                "vaultKey",
            ],
        ),
        "browser.profiles" => fields(input, &["action", "name", "id", "target"]),
        "terminal.run" | "execute" | "jait.terminal" => fields(input, &["command", "timeout"]),
        "file.write" => {
            let mut result = fields(input, &["path"]);
            if let Some(content) = input["content"].as_str() {
                result.insert(
                    "content".into(),
                    Value::String(String::from_utf16_lossy(
                        &content.encode_utf16().take(500).collect::<Vec<_>>(),
                    )),
                );
            }
            result
        }
        "file.patch" => fields(input, &["path", "search", "replace"]),
        "os.install" => fields(input, &["package"]),
        _ => input.as_object().cloned().unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::security::consent_manager::ConsentManagerOptions;
    use std::{
        sync::atomic::{AtomicBool, Ordering},
        time::Duration,
    };

    struct Untrusted;

    impl ToolTrust for Untrusted {
        fn level<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<f64, String>> {
            Box::pin(async { Ok(0.0) })
        }

        fn record_approval<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<(), String>> {
            Box::pin(async { Ok(()) })
        }
    }

    #[tokio::test]
    async fn explicit_ssh_never_runs_on_the_gateway_shell_or_a_paired_device() {
        let names = ["execute", "terminal.run", "jait.terminal"];
        let permissions = names
            .into_iter()
            .map(|name| {
                (
                    name.to_owned(),
                    tool_permissions::resolve_tool_permission(name, &HashMap::new()).permission,
                )
            })
            .collect();
        let executor = ConsentAwareExecutor::new(
            ConsentExecutorOptions {
                user_id: "owner".into(),
                session_id: "s".into(),
                permissions,
                session_approvals: HashSet::new(),
                profile_name: None,
                max_concurrent: NonZeroU16::MIN,
            },
            ConsentManager::default(),
            Arc::new(Untrusted),
            Arc::new(|_, _, _, _| panic!("misdirected terminal dispatch")),
        );
        let context = ToolExecutionContext {
            user_id: "owner".into(),
            session_id: "s".into(),
            action_id: "target".into(),
            project_root: PathBuf::from("/project"),
            origin: ExecutionOrigin::Agent,
            runtime_mode: RuntimeMode::FullAccess,
            cancellation: ProcessCancellation::default(),
            on_output: None,
            on_nested_event: None,
        };
        for name in names {
            for ssh in [
                Value::Null,
                json!("fixture"),
                json!({"host":"fixture.invalid"}),
            ] {
                for node in [None, Some("local"), Some("other")] {
                    let mut input = json!({"command":"never run","ssh":ssh});
                    if let Some(id) = node {
                        input["nodeId"] = json!(id);
                    }
                    let result = executor
                        .execute(name, &input, &context, Default::default())
                        .await
                        .unwrap();
                    assert!(!result.ok);
                    if node.is_some() {
                        assert_eq!(
                            result.message,
                            crate::tools::remote_executor::CONFLICTING_TARGETS
                        );
                    } else {
                        assert!(
                            result
                                .message
                                .contains("SSH terminal execution is unavailable")
                        );
                    }
                }
            }
        }
    }

    #[tokio::test]
    async fn exact_tool_scope_blocks_unlisted_calls_and_batch_steps() {
        let consent = ConsentManager::default();
        let executor = ConsentAwareExecutor::new(
            ConsentExecutorOptions {
                user_id: "owner".into(),
                session_id: "session".into(),
                permissions: HashMap::from([(
                    "file.batch".into(),
                    tool_permissions::resolve_tool_permission("file.batch", &HashMap::new())
                        .permission,
                )]),
                session_approvals: HashSet::new(),
                profile_name: None,
                max_concurrent: NonZeroU16::MIN,
            },
            consent.clone(),
            Arc::new(Untrusted),
            Arc::new(|_, _, _, _| panic!("an unlisted tool cannot reach the delegate")),
        )
        .with_allowed_tools(Some(HashSet::from(["file.batch".into()])));
        let context = ToolExecutionContext {
            user_id: "owner".into(),
            session_id: "session".into(),
            action_id: "tool-call".into(),
            project_root: PathBuf::from("/project"),
            origin: ExecutionOrigin::Agent,
            runtime_mode: RuntimeMode::FullAccess,
            cancellation: ProcessCancellation::default(),
            on_output: None,
            on_nested_event: None,
        };
        let reason = "Tool is outside this session's allowed tool scope";
        let direct = executor
            .execute("file.write", &json!({}), &context, Default::default())
            .await
            .unwrap();
        assert_eq!(direct, ToolResult::message(false, reason));

        let batch = executor
            .execute(
                "file.batch",
                &json!({"steps":[{"tool":"file.write","input":{}}]}),
                &context,
                Default::default(),
            )
            .await
            .unwrap();
        assert!(!batch.ok);
        assert_eq!(
            batch.data.unwrap()["results"][0]["result"]["message"],
            reason
        );
        let browser_open_names = ["browser.open", "browser.inspect"];
        let executor =
            executor.with_allowed_tools(Some(browser_open_names.map(str::to_owned).into()));
        let navigation = json!({"url":"http://127.0.0.1/"});
        for name in browser_open_names {
            let blocked = executor
                .execute(name, &navigation, &context, Default::default())
                .await
                .unwrap();
            assert_eq!(blocked, ToolResult::message(false, reason));
        }
        let executor = executor
            .with_allowed_tools(None)
            .with_disabled_tools(HashSet::from(["browser.navigate".into()]));
        for name in browser_open_names {
            let blocked = executor
                .execute(name, &navigation, &context, Default::default())
                .await
                .unwrap();
            assert_eq!(
                blocked,
                ToolResult::message(false, "Tool is disabled in user settings")
            );
        }
        assert_eq!(consent.pending_count(), 0);
    }

    #[tokio::test]
    async fn personal_chat_control_uses_the_bound_effect_without_forcing_a_prompt() {
        let name = "chat.control";
        for (mode, level) in [
            (RuntimeMode::FullAccess, ConsentLevel::Dangerous),
            (RuntimeMode::Guarded, ConsentLevel::None),
        ] {
            let mut permission =
                tool_permissions::resolve_tool_permission(name, &HashMap::new()).permission;
            permission.consent_level = level;
            let consent = ConsentManager::new(ConsentManagerOptions::default());
            let executor = ConsentAwareExecutor::new(
                ConsentExecutorOptions {
                    user_id: "owner".into(),
                    session_id: "session".into(),
                    permissions: HashMap::from([(name.into(), permission)]),
                    session_approvals: HashSet::new(),
                    profile_name: None,
                    max_concurrent: NonZeroU16::MIN,
                },
                consent.clone(),
                Arc::new(Untrusted),
                Arc::new(|_, _, _, _| panic!("unbound chat action")),
            )
            .with_chat_reviewer(Some(Arc::new(|_, _, _| {
                Box::pin(async {
                    Ok(ReviewedAction {
                        summary: "status".into(),
                        preview: Map::new(),
                        effect: Arc::new(|_, _, _, _| {
                            Box::pin(async { Ok(ToolResult::message(true, "checked")) })
                        }),
                    })
                })
            })));
            let ctx = ToolExecutionContext {
                user_id: "owner".into(),
                session_id: "session".into(),
                action_id: "status".into(),
                project_root: PathBuf::from("/project"),
                origin: ExecutionOrigin::Agent,
                runtime_mode: mode,
                cancellation: ProcessCancellation::default(),
                on_output: None,
                on_nested_event: None,
            };
            let args = json!({"action":"status"});
            let result = tokio::time::timeout(
                Duration::from_secs(2),
                executor.execute(name, &args, &ctx, Default::default()),
            )
            .await
            .unwrap()
            .unwrap();
            assert!(result.ok && result.message == "checked");
            assert_eq!(consent.pending_count(), 0);
        }
    }

    #[tokio::test]
    async fn external_requests_follow_the_live_chat_mode() {
        let (send, mut pending) = tokio::sync::mpsc::unbounded_channel();
        let consent = ConsentManager::new(ConsentManagerOptions {
            on_request: Some(Arc::new(move |request| {
                send.send(request.snapshot()).unwrap();
                Ok(())
            })),
            ..Default::default()
        });
        let executor = ConsentAwareExecutor::new(
            ConsentExecutorOptions {
                user_id: "owner".into(),
                session_id: "session".into(),
                permissions: HashMap::new(),
                session_approvals: HashSet::new(),
                profile_name: None,
                max_concurrent: NonZeroU16::MIN,
            },
            consent.clone(),
            Arc::new(Untrusted),
            Arc::new(|name, _, _, _| {
                assert_eq!(name, "mcp.example.lookup", "unbound web request");
                Box::pin(async { Ok(ToolResult::message(true, "external lookup")) })
            }),
        )
        .with_external_tools(HashSet::from(["mcp.example.lookup".into()]))
        .with_web_reviewer(Some(Arc::new(|_, input, _| {
            Box::pin(async move {
                if input["url"] == "http://127.0.0.1/" {
                    return Err(ToolResult::message(false, "blocked destination"));
                }
                Ok(ReviewedAction {
                    summary: "checked request".into(),
                    preview: input.as_object().unwrap().clone(),
                    effect: Arc::new(|_, _, _, _| {
                        Box::pin(async { Ok(ToolResult::message(true, "bound web request")) })
                    }),
                })
            })
        })));
        let mut ctx = ToolExecutionContext {
            user_id: "owner".into(),
            session_id: "session".into(),
            action_id: "lookup".into(),
            project_root: PathBuf::from("/project"),
            origin: ExecutionOrigin::Mcp,
            runtime_mode: RuntimeMode::FullAccess,
            cancellation: ProcessCancellation::default(),
            on_output: None,
            on_nested_event: None,
        };
        let search = json!({"query":"fixture","provider":"openai"});
        for origin in [ExecutionOrigin::Mcp, ExecutionOrigin::Agent] {
            ctx.origin = origin;
            for (name, args, expected) in [
                ("web.search", search.clone(), "bound web request"),
                (
                    "web.fetch",
                    json!({"url":"https://example.test/"}),
                    "bound web request",
                ),
                ("mcp.example.lookup", json!({}), "external lookup"),
            ] {
                let call = executor.execute(name, &args, &ctx, Default::default());
                let result = tokio::select! {
                    response = call => response.unwrap(),
                    _ = pending.recv() => panic!("unexpected approval for {name} via {origin:?}"),
                };
                assert!(result.ok, "{name} via {origin:?}");
                assert_eq!(result.message, expected);
            }
        }
        assert!(pending.try_recv().is_err() && executor.session_approvals().is_empty());
        assert!(!consent.is_approve_all_enabled_for_session("session"));

        ctx.origin = ExecutionOrigin::Mcp;
        let denied = executor
            .execute(
                "web.fetch",
                &json!({"url":"http://127.0.0.1/"}),
                &ctx,
                Default::default(),
            )
            .await
            .unwrap();
        assert!(!denied.ok && denied.message == "blocked destination");

        // A provider downgrade must take effect on the next call. A supervised
        // handoff cannot use its originating chat's Full Access mode either.
        ctx.runtime_mode = RuntimeMode::Guarded;
        let reject = async {
            let request = tokio::time::timeout(Duration::from_secs(3), pending.recv())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(request.tool_name, "web.search");
            assert_eq!(request.preview["provider"], "openai");
            assert!(consent.reject(&request.id, None, None).unwrap());
        };
        let (result, ()) = tokio::join!(
            executor.execute("web.search", &search, &ctx, Default::default()),
            reject
        );
        assert!(!result.unwrap().ok);
        ctx.runtime_mode = RuntimeMode::FullAccess;
        let executor = executor.with_supervised_team_handoff(true);
        let options = ExecuteOptions {
            dry_run: true,
            ..Default::default()
        };
        let review = executor
            .execute("web.search", &search, &ctx, options)
            .await
            .unwrap();
        assert_eq!(review.data.unwrap()["requiresConsent"], true);

        // A provider running a work thread cannot borrow personal chat
        // authority, even with Full Access and no supervised handoff.
        let thread = executor
            .with_supervised_team_handoff(false)
            .with_thread_execution(true);
        let blocked = tokio::select! {
            response = thread.execute("web.search", &search, &ctx, Default::default()) => response.unwrap(),
            _ = pending.recv() => panic!("a work thread cannot queue a chat approval"),
        };
        assert!(!blocked.ok && blocked.message.contains("authorization in a chat"));
        assert!(pending.try_recv().is_err());
    }

    #[tokio::test]
    async fn personal_navigation_follows_full_access_and_guarded_policy() {
        let (send, mut pending) = tokio::sync::mpsc::unbounded_channel();
        let consent = ConsentManager::new(ConsentManagerOptions {
            on_request: Some(Arc::new(move |request| {
                send.send(request.snapshot()).unwrap();
                Ok(())
            })),
            ..Default::default()
        });
        let executor = ConsentAwareExecutor::new(
            ConsentExecutorOptions {
                user_id: "owner".into(),
                session_id: "session".into(),
                permissions: HashMap::new(),
                session_approvals: HashSet::new(),
                profile_name: None,
                max_concurrent: NonZeroU16::MIN,
            },
            consent.clone(),
            Arc::new(Untrusted),
            Arc::new(|_, _, _, _| Box::pin(async { Ok(ToolResult::message(true, "ran")) })),
        );
        let mut ctx = ToolExecutionContext {
            user_id: "owner".into(),
            session_id: "session".into(),
            action_id: "read".into(),
            project_root: PathBuf::from("/project"),
            origin: ExecutionOrigin::Agent,
            runtime_mode: RuntimeMode::FullAccess,
            cancellation: ProcessCancellation::default(),
            on_output: None,
            on_nested_event: None,
        };
        let read = executor
            .execute("browser.open", &json!({}), &ctx, Default::default())
            .await
            .unwrap();
        assert!(read.ok && pending.try_recv().is_err());
        for url in ["http://localhost:3000/page", "https://example.com/public"] {
            let args = json!({"url":url});
            for name in ["browser.open", "browser.inspect", "browser.navigate"] {
                ctx.action_id = name.into();
                let result = executor
                    .execute(name, &args, &ctx, Default::default())
                    .await
                    .unwrap();
                assert!(result.ok && pending.try_recv().is_err());
            }
        }
        ctx.runtime_mode = RuntimeMode::Guarded;
        let args = json!({"url":"https://example.com/public"});
        let respond = async {
            let request = tokio::time::timeout(Duration::from_secs(3), pending.recv())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(request.preview["url"], args["url"]);
            assert!(consent.reject(&request.id, None, None).unwrap());
        };
        let (result, ()) = tokio::join!(
            executor.execute("browser.open", &args, &ctx, Default::default()),
            respond
        );
        assert!(!result.unwrap().ok);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn click_review_is_individual_and_expires_when_browser_sharing_ends() {
        reviewed_browser_consent("browser.click", json!({"selector":"#button"})).await;
        reviewed_browser_consent("browser.eval", json!({"expression":"document.title"})).await;
    }

    #[tokio::test]
    async fn password_entry_review_and_dry_run_mask_the_password() {
        let name = "browser.type";
        let (send, mut pending) = tokio::sync::mpsc::unbounded_channel();
        let consent = ConsentManager::new(ConsentManagerOptions {
            on_request: Some(Arc::new(move |request| {
                send.send(request.snapshot()).unwrap();
                Ok(())
            })),
            ..Default::default()
        });
        let mut permission =
            tool_permissions::resolve_tool_permission(name, &HashMap::new()).permission;
        permission.consent_level = ConsentLevel::Always;
        let executor = ConsentAwareExecutor::new(
            ConsentExecutorOptions {
                user_id: "owner".into(),
                session_id: "session".into(),
                permissions: HashMap::from([(name.into(), permission)]),
                session_approvals: HashSet::new(),
                profile_name: None,
                max_concurrent: NonZeroU16::MIN,
            },
            consent.clone(),
            Arc::new(Untrusted),
            Arc::new(|_, input, _, _| {
                assert_eq!(input["password"], "fixture-secret");
                Box::pin(async { Ok(ToolResult::message(true, "Filled")) })
            }),
        );
        let ctx = ToolExecutionContext {
            user_id: "owner".into(),
            session_id: "session".into(),
            action_id: "fill".into(),
            project_root: PathBuf::from("/project"),
            origin: ExecutionOrigin::Agent,
            runtime_mode: RuntimeMode::Supervised,
            cancellation: ProcessCancellation::default(),
            on_output: None,
            on_nested_event: None,
        };
        let args = json!({"selector":"#login","password":"fixture-secret"});
        let dry_run = executor
            .execute(
                name,
                &args,
                &ctx,
                ExecuteOptions {
                    dry_run: true,
                    ..Default::default()
                },
            )
            .await
            .unwrap()
            .data
            .unwrap();
        assert_eq!(dry_run["requiresConsent"], true);
        assert_eq!(dry_run["input"]["password"], "[redacted]");
        assert!(!dry_run.to_string().contains("fixture-secret"));
        let approve = async {
            let request = tokio::time::timeout(Duration::from_secs(3), pending.recv())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(request.preview["selector"], "#login");
            assert_eq!(request.preview["password"], "[redacted]");
            assert!(consent.approve(&request.id, None, None).unwrap());
        };
        let (result, ()) = tokio::join!(
            executor.execute(name, &args, &ctx, Default::default()),
            approve
        );
        assert!(result.unwrap().ok);
    }

    #[tokio::test]
    async fn browser_profile_changes_require_individual_review_in_full_access() {
        let name = "browser.profiles";
        let consent = ConsentManager::default();
        consent.enable_approve_all_for_session("session").unwrap();
        let executor = ConsentAwareExecutor::new(
            ConsentExecutorOptions {
                user_id: "owner".into(),
                session_id: "session".into(),
                permissions: HashMap::from([(
                    name.into(),
                    tool_permissions::resolve_tool_permission(name, &HashMap::new()).permission,
                )]),
                session_approvals: HashSet::from([name.into()]),
                profile_name: None,
                max_concurrent: NonZeroU16::MIN,
            },
            consent,
            Arc::new(Untrusted),
            Arc::new(|_, _, _, _| panic!("the consent preview must not execute a change")),
        );
        let context = ToolExecutionContext {
            user_id: "owner".into(),
            session_id: "session".into(),
            action_id: "preview".into(),
            project_root: PathBuf::from("/project"),
            origin: ExecutionOrigin::Agent,
            runtime_mode: RuntimeMode::FullAccess,
            cancellation: ProcessCancellation::default(),
            on_output: None,
            on_nested_event: None,
        };
        let id = "11111111-1111-4111-8111-111111111111";
        for (input, requires_consent) in [
            (json!({"action":"list"}), false),
            (json!({"action":"create","name":"Fixture"}), true),
            (json!({"action":"rename","id":id,"name":"Renamed"}), true),
            (json!({"action":"select","id":null,"target":"agents"}), true),
        ] {
            let result = executor
                .execute(
                    name,
                    &input,
                    &context,
                    ExecuteOptions {
                        dry_run: true,
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
            assert!(result.ok, "{input}: {}", result.message);
            assert_eq!(
                result.data.unwrap()["requiresConsent"],
                requires_consent,
                "{input}"
            );
        }
    }

    #[cfg(unix)]
    async fn reviewed_browser_consent(name: &'static str, args: Value) {
        let (send, mut pending) = tokio::sync::mpsc::unbounded_channel();
        let consent = ConsentManager::new(ConsentManagerOptions {
            on_request: Some(Arc::new(move |request| {
                send.send(request.snapshot()).unwrap();
                Ok(())
            })),
            ..Default::default()
        });
        let db = rusqlite::Connection::open_in_memory().unwrap();
        crate::db::migrate_database(&db).unwrap();
        let owner = UserService::new(&db)
            .create_user_with_hash("browser-owner", "fixture")
            .unwrap()
            .id;
        let database = DatabaseWorker::new(db, NonZeroU16::MIN).unwrap();
        let token = ProcessCancellation::default();
        let revoked = token.clone();
        let reviewed: BrowserActionReviewer = Arc::new(move |tool, _, _| {
            assert_eq!(tool, name);
            let revoked = revoked.clone();
            Box::pin(async move {
                Some(ReviewedBrowserAction {
                    summary: "Checked button".into(),
                    preview: Map::from_iter([("action".into(), json!("Save draft"))]),
                    navigates: true,
                    revoked,
                    effect: Arc::new(|_, _, _, _| {
                        Box::pin(async { Ok(ToolResult::message(true, "exact action")) })
                    }),
                })
            })
        });
        let executor = ConsentAwareExecutor::new(
            ConsentExecutorOptions {
                user_id: owner.clone(),
                session_id: "worker".into(),
                permissions: HashMap::from([(
                    name.into(),
                    tool_permissions::resolve_tool_permission(name, &HashMap::new()).permission,
                )]),
                session_approvals: HashSet::from([name.into()]),
                profile_name: None,
                max_concurrent: NonZeroU16::MIN,
            },
            consent.clone(),
            Arc::new(Untrusted),
            Arc::new(|_, _, _, _| panic!("a generic call cannot perform this action")),
        )
        .with_account_tool_db(Some(database.clone()))
        .with_consent_session(Some("original".into()))
        .with_browser_action_reviewer(Some(reviewed));
        let mut ctx = ToolExecutionContext {
            user_id: owner.clone(),
            session_id: "worker".into(),
            action_id: "id".into(),
            project_root: PathBuf::from("/project"),
            origin: ExecutionOrigin::Agent,
            runtime_mode: RuntimeMode::FullAccess,
            cancellation: ProcessCancellation::default(),
            on_output: None,
            on_nested_event: None,
        };
        consent.enable_approve_all_for_session("original").unwrap();
        assert!(!supports_permanent_tool_approval(name));
        let executor = executor.with_allowed_tools(Some(HashSet::from([name.into()])));
        let denied = executor
            .execute(name, &args, &ctx, Default::default())
            .await
            .unwrap();
        assert!(!denied.ok && consent.pending_count() == 0);
        let executor = executor.with_allowed_tools(None);
        ctx.origin = ExecutionOrigin::Workflow;
        let background = executor
            .execute(name, &args, &ctx, Default::default())
            .await
            .unwrap();
        assert!(!background.ok && consent.pending_count() == 0);
        assert!(background.message.contains("interactive chat"));
        for (origin, approve, disable_navigation) in [
            (ExecutionOrigin::Agent, true, false),
            (ExecutionOrigin::InteractiveBrowser, true, false),
            (ExecutionOrigin::Agent, true, true),
            (ExecutionOrigin::InteractiveBrowser, false, false),
        ] {
            ctx.origin = origin;
            ctx.action_id = uuid::Uuid::new_v4().to_string();
            let respond = async {
                let request = tokio::time::timeout(Duration::from_secs(3), pending.recv())
                    .await
                    .unwrap()
                    .unwrap();
                assert_eq!(request.session_id, "original");
                assert_eq!(request.tool_name, name);
                assert_eq!(request.preview["action"], "Save draft");
                assert!(consent.batch_candidates("original").is_empty());
                if disable_navigation {
                    let owner = owner.clone();
                    database
                        .run(move |db| {
                            UserService::new(db).update_settings(
                                &owner,
                                crate::services::users::UserSettingsPatch {
                                    disabled_tools: Some(vec!["browser.navigate".into()]),
                                    ..Default::default()
                                },
                            )?;
                            Ok(())
                        })
                        .await
                        .unwrap();
                }
                if approve {
                    assert!(consent.approve(&request.id, None, None).unwrap())
                } else {
                    token.cancel()
                }
            };
            let (result, ()) = tokio::join!(
                executor.execute(name, &args, &ctx, Default::default()),
                respond
            );
            let result = result.unwrap();
            assert_eq!(result.ok, approve && !disable_navigation);
            if disable_navigation {
                assert_eq!(result.message, TOOL_DISABLED);
                let owner = owner.clone();
                database
                    .run(move |db| {
                        UserService::new(db).update_settings(
                            &owner,
                            crate::services::users::UserSettingsPatch {
                                disabled_tools: Some(vec![]),
                                ..Default::default()
                            },
                        )?;
                        Ok(())
                    })
                    .await
                    .unwrap();
            } else if approve {
                assert_eq!(result.message, "exact action");
            }
            assert_eq!(consent.pending_count(), 0);
        }
    }

    #[tokio::test]
    async fn agent_outgoing_approval_cannot_be_inherited_or_reused() {
        let (requests, mut pending) = tokio::sync::mpsc::unbounded_channel();
        let consent = ConsentManager::new(ConsentManagerOptions {
            on_request: Some(Arc::new(move |request| {
                requests.send(request.snapshot()).unwrap();
                Ok(())
            })),
            ..Default::default()
        });
        consent.enable_approve_all_for_session("session").unwrap();
        let (effects, mut sent) = tokio::sync::mpsc::unbounded_channel();
        let mut executor = ConsentAwareExecutor::new(
            ConsentExecutorOptions {
                user_id: "owner".into(),
                session_id: "session".into(),
                permissions: HashMap::new(),
                session_approvals: HashSet::from(["email_send".into()]),
                profile_name: None,
                max_concurrent: NonZeroU16::MIN,
            },
            consent.clone(),
            Arc::new(Untrusted),
            Arc::new(move |name, input, _, _| {
                effects.send((name.to_owned(), input.clone())).unwrap();
                Box::pin(async { Ok(ToolResult::message(true, "fixture effect")) })
            }),
        )
        .with_external_tools(HashSet::from(["extension.call".into()]));
        executor.set_agent_scope(Arc::new(|_| {
            Box::pin(async {
                Ok(Some(AgentActor {
                    persona: Some("agent".into()),
                    thread: None,
                }))
            })
        }));
        let mut context = ToolExecutionContext {
            user_id: "owner".into(),
            session_id: "session".into(),
            action_id: String::new(),
            project_root: PathBuf::from("/project"),
            origin: ExecutionOrigin::Agent,
            runtime_mode: RuntimeMode::FullAccess,
            cancellation: ProcessCancellation::default(),
            on_output: None,
            on_nested_event: None,
        };
        for name in ["email_send", "email_draft_send"] {
            let response = executor
                .execute(name, &json!({}), &context, Default::default())
                .await
                .unwrap();
            assert!(!response.ok && response.message.contains("interactive mailbox"));
            assert!(pending.try_recv().is_err() && sent.try_recv().is_err());
        }
        for (name, input, via) in [
            (
                "messenger.send",
                json!({"text":"first"}),
                Some(DecisionVia::Click),
            ),
            (
                "messenger.send",
                json!({"text":"second"}),
                Some(DecisionVia::Auto),
            ),
            ("web.fetch", json!({"method":"delete"}), None),
            (
                "messenger.send",
                json!({"roomId":"room","text":"fixture"}),
                None,
            ),
            ("extension.call", json!({"operation":"read"}), None),
            ("camera.live", json!({"device":"test","seconds":5}), None),
            (
                "camera.snapshot",
                json!({"device":"test"}),
                Some(DecisionVia::Auto),
            ),
            (
                "camera.install",
                json!({"model":"fixture"}),
                Some(DecisionVia::Click),
            ),
        ] {
            context.action_id = uuid::Uuid::new_v4().to_string();
            let review = async {
                let prompt = tokio::time::timeout(Duration::from_secs(3), pending.recv())
                    .await
                    .unwrap()
                    .unwrap();
                assert_eq!(prompt.tool_name, name);
                assert_eq!(prompt.risk, Risk::High);
                assert_ne!(prompt.can_approve_forever, Some(true));
                assert_eq!(
                    serde_json::to_value(&prompt).unwrap()["individualApproval"],
                    true
                );
                assert_eq!(Value::Object(prompt.preview), input);
                assert!(consent.batch_candidates("session").is_empty());
                assert!(sent.try_recv().is_err());
                if let Some(via) = via {
                    assert!(consent.approve(&prompt.id, Some(via), None).unwrap());
                } else {
                    assert!(consent.reject(&prompt.id, None, None).unwrap());
                }
            };
            let (response, ()) = tokio::join!(
                executor.execute(name, &input, &context, Default::default()),
                review
            );
            let approved = via == Some(DecisionVia::Click);
            assert_eq!(response.unwrap().ok, approved);
            if approved {
                assert_eq!(sent.try_recv().unwrap(), (name.to_string(), input));
            }
            assert!(sent.try_recv().is_err());
        }
        assert_eq!(
            executor.session_approvals(),
            HashSet::from(["email_send".to_owned()])
        );
        let read = json!({"method":"HEAD"});
        assert!(
            executor
                .execute("web.fetch", &read, &context, Default::default())
                .await
                .unwrap()
                .ok
        );
        assert_eq!(sent.try_recv().unwrap(), ("web.fetch".to_owned(), read));
        assert!(pending.try_recv().is_err());

        // A thread with no originating chat must neither send nor queue the action.
        executor.set_agent_scope(Arc::new(|_| {
            Box::pin(async {
                Ok(Some(AgentActor {
                    persona: Some("agent".into()),
                    thread: Some("worker".into()),
                }))
            })
        }));
        let input = json!({"text":"from a thread"});
        let blocked = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            executor.execute("messenger.send", &input, &context, Default::default()),
        )
        .await
        .expect("thread must not wait on a consent queue")
        .unwrap();
        assert!(!blocked.ok && blocked.message.contains("authorization in a chat"));
        assert!(pending.try_recv().is_err() && sent.try_recv().is_err());
    }

    #[tokio::test]
    async fn thread_runs_within_scope_and_never_queues_reviews() {
        let (requests, mut pending) = tokio::sync::mpsc::unbounded_channel();
        let consent = ConsentManager::new(ConsentManagerOptions {
            on_request: Some(Arc::new(move |request| {
                requests.send(request.snapshot()).unwrap();
                Ok(())
            })),
            ..Default::default()
        });
        let (effects, mut sent) = tokio::sync::mpsc::unbounded_channel();
        let name = "terminal.run";
        let context = ToolExecutionContext {
            user_id: "owner".into(),
            session_id: "legacy-worker-session".into(),
            action_id: "action".into(),
            project_root: PathBuf::from("/project"),
            origin: ExecutionOrigin::Agent,
            runtime_mode: RuntimeMode::Supervised,
            cancellation: ProcessCancellation::default(),
            on_output: None,
            on_nested_event: None,
        };
        let build = |origin: Option<&str>| {
            let effects = effects.clone();
            let mut executor = ConsentAwareExecutor::new(
                ConsentExecutorOptions {
                    user_id: context.user_id.clone(),
                    session_id: context.session_id.clone(),
                    permissions: ["team.chat", name]
                        .into_iter()
                        .map(|tool| {
                            (
                                tool.into(),
                                ToolPermission {
                                    tool_name: tool.into(),
                                    consent_level: ConsentLevel::Once,
                                    risk: Risk::Medium,
                                    allowed_commands: None,
                                    denied_commands: None,
                                    allowed_paths: None,
                                    denied_paths: None,
                                    description: String::new(),
                                },
                            )
                        })
                        .collect(),
                    session_approvals: HashSet::new(),
                    profile_name: None,
                    max_concurrent: NonZeroU16::MIN,
                },
                consent.clone(),
                Arc::new(Untrusted),
                Arc::new(move |_, input, _, _| {
                    effects.send(input.clone()).unwrap();
                    Box::pin(async { Ok(ToolResult::message(true, "ran")) })
                }),
            )
            .with_thread_execution(true)
            .with_supervised_team_handoff(true)
            .with_allowed_tools(Some(HashSet::from(["team.chat".into(), name.into()])))
            .with_consent_session(origin.map(str::to_owned));
            executor.set_agent_scope(Arc::new(|ctx| {
                let id = ctx.session_id.clone();
                Box::pin(async move {
                    match id.as_str() {
                        "chat" => Ok(None),
                        "legacy-worker-session" | "other-worker-session" => Ok(Some(AgentActor {
                            persona: Some("agent".into()),
                            thread: Some(id),
                        })),
                        _ => Err("Missing session".into()),
                    }
                })
            }));
            executor
        };

        let executor = build(None);
        let ordinary = json!({"command": "git status --short"});
        let result = executor
            .execute(name, &ordinary, &context, Default::default())
            .await
            .unwrap();
        assert!(result.ok, "{}", result.message);
        assert_eq!(sent.try_recv().unwrap(), ordinary);
        assert!(pending.try_recv().is_err());

        let room = json!({"action": "get", "roomId": "assigned-room"});
        let result = executor
            .execute("team.chat", &room, &context, Default::default())
            .await
            .unwrap();
        assert!(result.ok, "{}", result.message);
        assert_eq!(sent.try_recv().unwrap(), room);

        let outside_scope = executor
            .execute("file.write", &json!({}), &context, Default::default())
            .await
            .unwrap();
        assert!(!outside_scope.ok);
        assert!(pending.try_recv().is_err() && sent.try_recv().is_err());

        let elevated = json!({"command": "id", "elevated": true});
        for origin in [
            None,
            Some("chat"),
            Some("other-worker-session"),
            Some("missing"),
        ] {
            let executor = build(origin);
            let result = tokio::time::timeout(
                Duration::from_secs(2),
                executor.execute(name, &elevated, &context, Default::default()),
            )
            .await
            .expect("a thread cannot own the review")
            .unwrap();
            assert!(!result.ok && result.message.contains("authorization in a chat"));
            assert!(pending.try_recv().is_err() && sent.try_recv().is_err());
        }
    }

    #[tokio::test]
    async fn host_effect_rechecks_authority_after_terminal_consent() {
        let (requests, mut pending) = tokio::sync::mpsc::unbounded_channel();
        let consent = ConsentManager::new(ConsentManagerOptions {
            on_request: Some(Arc::new(move |request| {
                requests.send(request.snapshot().id).unwrap();
                Ok(())
            })),
            ..Default::default()
        });
        let name = "terminal.run";
        let permission = ToolPermission {
            tool_name: name.into(),
            consent_level: ConsentLevel::Always,
            risk: Risk::Medium,
            allowed_commands: None,
            denied_commands: None,
            allowed_paths: None,
            denied_paths: None,
            description: "Test terminal policy".into(),
        };
        let mut executor = ConsentAwareExecutor::new(
            ConsentExecutorOptions {
                user_id: "owner".into(),
                session_id: "session".into(),
                permissions: HashMap::from([(name.into(), permission)]),
                session_approvals: HashSet::new(),
                profile_name: None,
                max_concurrent: NonZeroU16::MIN,
            },
            consent.clone(),
            Arc::new(Untrusted),
            Arc::new(|_, _, _, _| panic!("the registered delegate must not run")),
        );
        let allowed = Arc::new(AtomicBool::new(true));
        let authority = allowed.clone();
        executor.set_effect_authority(Arc::new(move |_| {
            let allowed = authority.load(Ordering::SeqCst);
            Box::pin(async move { allowed.then_some(()).ok_or_else(|| "Project moved".into()) })
        }));
        let effect: ToolDelegate = Arc::new(|name, input, context, _| {
            assert_eq!(name, "terminal.run");
            assert_eq!(input["command"], "echo ready");
            assert!(!context.cancellation.is_cancelled());
            Box::pin(async { Ok(ToolResult::message(true, "Host effect ran")) })
        });
        let mut context = ToolExecutionContext {
            user_id: "owner".into(),
            session_id: "session".into(),
            action_id: "check".into(),
            project_root: PathBuf::from("/project"),
            origin: ExecutionOrigin::Agent,
            runtime_mode: RuntimeMode::Guarded,
            cancellation: ProcessCancellation::default(),
            on_output: None,
            on_nested_event: None,
        };
        check_terminal_authority(
            &mut context,
            &executor,
            &consent,
            &mut pending,
            &allowed,
            &effect,
        )
        .await;
        // Even full access plus an existing session grant cannot suppress either prompt.
        consent.enable_approve_all_for_session("session").unwrap();
        context.origin = ExecutionOrigin::AcpTerminal;
        context.runtime_mode = RuntimeMode::FullAccess;
        check_terminal_authority(
            &mut context,
            &executor,
            &consent,
            &mut pending,
            &allowed,
            &effect,
        )
        .await;
    }

    async fn check_terminal_authority(
        context: &mut ToolExecutionContext,
        executor: &ConsentAwareExecutor,
        consent: &ConsentManager,
        pending: &mut tokio::sync::mpsc::UnboundedReceiver<String>,
        allowed: &AtomicBool,
        effect: &ToolDelegate,
    ) {
        let name = "terminal.run";
        let input = json!({"command":"echo ready"});
        for (admitted, expected) in [(false, "Project moved"), (true, "Host effect ran")] {
            context.action_id = uuid::Uuid::new_v4().to_string();
            let approve = async {
                let request = tokio::time::timeout(Duration::from_secs(5), pending.recv())
                    .await
                    .expect("a host terminal effect must request consent")
                    .unwrap();
                if context.origin == ExecutionOrigin::AcpTerminal {
                    assert!(consent.batch_candidates(&context.session_id).is_empty());
                }
                allowed.store(admitted, Ordering::SeqCst);
                assert!(consent.approve(&request, None, None).unwrap());
            };
            let execute =
                executor.execute_with_delegate(name, &input, context, Default::default(), effect);
            let (result, ()) = tokio::join!(execute, approve);
            assert_eq!(result.unwrap(), ToolResult::message(admitted, expected));
        }
    }
}
