//! Consent-aware dispatch. Only authenticated server code constructs execution context;
//! model arguments never choose ownership, scheduler origin, or full-access mode.
//! The mandatory delegate supplies the local registry or remote routing implementation.
//! It captures its authenticated audit writer, matching the reference executor's audit
//! forwarding; this layer never duplicates tool audit entries or records dry-run effects.
//! The delegate retains node/path/sandbox/assessment boundaries and output limits.
use crate::{
    execution::process_runner::ProcessCancellation,
    security::{
        consent_manager::{ConsentManager, ConsentRequestPolicy, DecisionVia, RequestConsent},
        contracts::Risk,
        tool_permissions::{self, ConsentLevel, ToolPermission},
        trust_worker::TrustWorker,
    },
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

pub fn supports_permanent_tool_approval(tool_name: &str) -> bool {
    !matches!(
        tool_name,
        "settings.update" | "email_send" | "browser.eval" | "browser.profiles"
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
    /// A foreground-only command on a turn-scoped ACP lease.
    AcpTerminal,
    User,
    Scheduler,
    Workflow,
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
}
pub type ToolDelegate = Arc<
    dyn for<'a> Fn(
            &'a str,
            &'a Value,
            &'a ToolExecutionContext,
            Arc<OwnedSemaphorePermit>,
        ) -> BoxFuture<'a, Result<ToolResult, String>>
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
    permits: Arc<Semaphore>,
    disabled_tools: HashSet<String>,
    allowed_tools: Option<HashSet<String>>,
    /// Origin session of a team handoff: consent prompts and approve-all lookups
    /// are keyed to it instead of the executing thread session, as in the reference.
    consent_session_id: Option<String>,
    supervised_team_handoff: bool,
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
            permits,
            disabled_tools: HashSet::new(),
            allowed_tools: None,
            consent_session_id: None,
            supervised_team_handoff: false,
        }
    }
    pub fn with_disabled_tools(mut self, disabled_tools: HashSet<String>) -> Self {
        self.disabled_tools = disabled_tools;
        self
    }
    pub(crate) fn with_allowed_tools(mut self, allowed_tools: Option<HashSet<String>>) -> Self {
        self.allowed_tools = allowed_tools;
        self
    }
    /// Routes consent to the handoff's origin session. Set once at construction
    /// by the turn preparation path from the stored grant; never from tool input.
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
    fn consent_session_id(&self, context: &ToolExecutionContext) -> String {
        self.consent_session_id
            .clone()
            .unwrap_or_else(|| context.session_id.clone())
    }

    pub(crate) fn tool_policy_denial(&self, name: &str) -> Option<&'static str> {
        if crate::tools::tool_names::is_tool_disabled(name, &self.disabled_tools) {
            return Some("Tool is disabled in user settings");
        }
        self.allowed_tools
            .as_ref()
            .filter(|allowed| !allowed.contains(name))
            .map(|_| "Tool is outside this session's allowed tool scope")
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
        if let Some(reason) = self.tool_policy_denial(name) {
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
            let result = if let Some(reason) = self.tool_policy_denial(&step.tool) {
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
        let permit = self
            .permits
            .clone()
            .try_acquire_owned()
            .map_err(|_| "tool execution capacity unavailable".to_string())?;
        let permission = tool_permissions::resolve_tool_permission(name, &self.options.permissions);
        let trust_level = tokio::select! {
            biased;
            _ = context.cancellation.wait_cancelled() => return Ok(cancelled()),
            level = self.trust.level(name) => level?,
        };
        let summary = summary(name, input);
        let preview = preview(name, input);
        let requires = tool_permissions::requires_consent(
            Some(&permission.permission),
            trust_level,
            &self.approvals.lock().unwrap(),
        );
        let mut irreversible = None;
        let is_command_tool = matches!(
            name,
            "terminal.run" | "terminal.stream" | "execute" | "jait.terminal"
        );
        if is_command_tool && let Some(command) = input.get("command").and_then(Value::as_str) {
            let command_permission = if matches!(name, "execute" | "jait.terminal") {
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
        let individual = context.origin == ExecutionOrigin::AcpTerminal || profile_change;
        let needs_consent = requires || irreversible.is_some() || individual;
        // Account approvals apply to interactive tools where the account owner authorized the call.
        // Jobs, workflows, channels, supervised handoffs, irreversible/elevated commands, and
        // action-approval tools keep their existing authority.
        let approval_user_id = (!individual
            && irreversible.is_none()
            && supports_permanent_tool_approval(name)
            && !self.supervised_team_handoff
            && !matches!(
                context.origin,
                ExecutionOrigin::Scheduler | ExecutionOrigin::Workflow
            )
            && !context.session_id.starts_with("channel:")
            && !context.user_id.is_empty()
            && permission.known_tool)
            .then(|| context.user_id.clone());
        let has_saved_approval = !individual
            && context.runtime_mode != RuntimeMode::FullAccess
            && needs_consent
            && approval_user_id
                .as_deref()
                .is_some_and(|user_id| self.consent.has_tool_approval(user_id, name));
        if options.dry_run {
            return Ok(ToolResult {
                ok: true,
                message: "Dry-run: showing plan without executing".into(),
                data: Some(
                    json!({"dryRun":true,"toolName":name,"input":input,"summary":summary,"preview":preview,"requiresConsent":needs_consent && !has_saved_approval,"trustLevel":js_number(trust_level),"risk":permission.permission.risk,"policy":{"profileName":self.options.profile_name,"consentLevel":permission.permission.consent_level,"description":permission.permission.description,"knownTool":permission.known_tool,"source":permission.source}}),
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
                .run_tool(name, input, context, Arc::new(permit), delegate)
                .await;
        }
        if individual {
            irreversible.get_or_insert("ACP requires explicit approval for each command");
        }
        // Consent belongs to the handoff's origin session, not the executing thread.
        // Supervised handoffs never inherit approve-all (TS consent-executor.ts:217).
        let consent_session_id = self.consent_session_id(context);
        let approve_all = !self.supervised_team_handoff
            && self
                .consent
                .is_approve_all_enabled_for_session(&consent_session_id);
        if has_saved_approval {
            return self
                .run_tool(name, input, context, Arc::new(permit), delegate)
                .await;
        }
        if (!individual && context.runtime_mode == RuntimeMode::FullAccess)
            || !needs_consent
            || (irreversible.is_none() && approve_all)
        {
            let result = self
                .run_tool(name, input, context, Arc::new(permit), delegate)
                .await?;
            if result.ok {
                self.trust.record_approval(name).await?;
            }
            return Ok(result);
        }
        if context.cancellation.is_cancelled() {
            return Ok(cancelled());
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
        let mut consent = if individual {
            self.consent.request_individual_consent(request)?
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
            decision=consent.wait()=>decision?,
        };
        pending.id = None;
        if !decision.approved
            || (individual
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
        let permit = pending.permit.take().expect("consent admission permit");
        let result = self
            .run_tool(name, input, context, Arc::new(permit), delegate)
            .await?;
        // An explicit once or forever decision only grants its chosen scope.
        if result.ok && !individual && decision.approval_scope.is_none() {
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
    async fn run_tool(
        &self,
        name: &str,
        input: &Value,
        context: &ToolExecutionContext,
        permit: Arc<OwnedSemaphorePermit>,
        delegate: &ToolDelegate,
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
        let Some(authority) = self.authority.clone() else {
            return delegate(name, input, context, permit).await;
        };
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
        let mut running = delegate(name, input, &effect_context, permit);
        let revoked = tokio::select! {
            biased;
            result = &mut running => return result,
            reason = watch_project_authority(&authority, context) => reason,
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
        assert_eq!(consent.pending_count(), 0);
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
