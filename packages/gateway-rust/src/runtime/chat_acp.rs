//! ACP (Agent Client Protocol) chat provider.
//!
//! The agent process runs its own tool loop, so this provider returns the final assistant text
//! and streams the agent's events (tokens, thinking, tool activity) through the turn sink. The
//! agent's permission requests are routed to the shared `ConsentManager` and appear at
//! /api/consent/pending. Provider-owned actions that do not request permission are not controlled
//! by this callback, and the gateway's disabled-tool policy does not govern the provider's tools.
//! The command is chosen by the gateway operator; users can only select it, never supply one.
mod delivery;

use super::chat_instructions::Presentation;
use super::chat_turn::{RequestPromptPositions, RequestSources, TurnProvider};
use crate::{
    db::worker::DatabaseWorker,
    execution::process_runner::ProcessCancellation,
    providers::{
        acp_provider::{
            AcpEvent, AcpOwnerEvent, AcpProviderConfig, AcpSessionOwner, AcpSteeringMessage,
            AcpSteeringMode, AcpTransport, AcpTransportEventReceiver, AcpTurnOptions,
            ReusableAcpTransport, ThreadScope, TransportError, find_reasoning_effort_config,
            model_config,
        },
        codex_event_mapper::ProviderEvent as MappedEvent,
        contracts::{ProviderEvent, RuntimeMode},
        openai_stream::{ACTIVE_BATCH_SINK, EventSink, ParsedStream, StreamFailure},
        provider_retry::is_free_usage_limit_message,
        session_idle::{CliSessionIdleTracker, DriverToken},
        session_process::{ESCALATION_DELAY_MS, GroupSignals, OsGroupSignals, SessionProcessTable},
    },
    security::{
        consent_manager::{ConsentHandle, ConsentManager, ConsentRequestPolicy, RequestConsent},
        contracts::Risk,
        project_source_restrictions::ProjectSourceRestrictions,
        tool_permissions::{ConsentLevel, PolicySource},
    },
    time::Clock,
};
use agent_client_protocol::v1::schema as acp;
use futures_util::{StreamExt, future::BoxFuture, stream::FuturesUnordered};
use serde_json::{Map, Value, json};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::sync::watch;

pub(crate) type Authority = std::sync::Arc<dyn Fn() -> BoxFuture<'static, bool> + Send + Sync>;
pub(crate) struct WorkflowApproval {
    pub(crate) workspace: super::plan_integration::workspace::Workspace,
    pub(crate) attempt: String,
    pub(crate) task: String,
    pub(crate) authority: Authority,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct McpGrantFingerprint {
    owner: String,
    project_id: Option<String>,
    project_root: String,
    operator_acp: bool,
    ask_mode: bool,
    has_handoff: bool,
    persona_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct AcpSessionFingerprint {
    owner_id: Option<String>,
    provider_id: String,
    provider_type: String,
    command: String,
    args: Vec<String>,
    env: Vec<(String, String)>,
    cwd: String,
    account_identity: Option<usize>,
    model: Option<String>,
    reasoning_effort: Option<String>,
    response_style: Option<String>,
    runtime_mode: Option<RuntimeMode>,
    persona: Option<String>,
    session_instructions: Option<(String, super::chat_instructions::WorkflowTools)>,
    mcp: Option<McpGrantFingerprint>,
}

struct ParkedAcpSession {
    #[cfg(target_os = "linux")]
    vibe_progress: Option<Box<crate::providers::vibe_usage::Progress>>,
    transport: AcpTransport,
    events: AcpTransportEventReceiver,
    acp_session_id: String,
    steering_mode: AcpSteeringMode,
    mcp_lease: Option<super::acp_mcp::Lease>,
}

struct PooledAcpEntry {
    identity: Arc<()>,
    fingerprint: AcpSessionFingerprint,
    is_busy: Arc<AtomicBool>,
    live_mode: Option<Arc<Mutex<RuntimeMode>>>,
    uses_muse_host_access: bool,
    muse_revoke: Option<ProcessCancellation>,
    parked: Option<ParkedAcpSession>,
}

enum CheckoutOutcome {
    Reused {
        identity: Arc<()>,
        parked: ParkedAcpSession,
        live_mode: Option<Arc<Mutex<RuntimeMode>>>,
        muse_revoke: Option<ProcessCancellation>,
    },
    Fresh {
        evicted: Option<ParkedAcpSession>,
    },
}

struct AcpPoolInner {
    idle: CliSessionIdleTracker,
    processes: SessionProcessTable,
    signals: Arc<dyn GroupSignals>,
    escalation_delay: Duration,
    sessions: Mutex<HashMap<String, PooledAcpEntry>>,
    draining: AtomicBool,
    shutdown_tx: watch::Sender<bool>,
}

/// Process-wide pool of live ACP chat sessions, enforcing the 10-minute idle
/// lease (`CliSessionIdleTracker`) and graceful-then-escalated process group
/// shutdown (`SessionProcessTable`).
#[derive(Clone)]
pub struct AcpSessionPool(Arc<AcpPoolInner>);

impl Default for AcpSessionPool {
    fn default() -> Self {
        Self::new()
    }
}

impl AcpSessionPool {
    pub fn new() -> Self {
        Self::with_clock_and_escalation(
            crate::time::default_clock(),
            Duration::from_millis(ESCALATION_DELAY_MS),
        )
    }

    pub fn with_clock_and_escalation(clock: Clock, escalation_delay: Duration) -> Self {
        let (shutdown_tx, _) = watch::channel(false);
        Self(Arc::new(AcpPoolInner {
            idle: CliSessionIdleTracker::new(clock),
            processes: SessionProcessTable::new(),
            signals: Arc::new(OsGroupSignals),
            escalation_delay,
            sessions: Mutex::new(HashMap::new()),
            draining: AtomicBool::new(false),
            shutdown_tx,
        }))
    }

    /// Refresh the 10-minute idle lease for a human chat message on `session_id`.
    ///
    /// This hook is route-owned: call it only for real human messages, never for
    /// synthetic notifications, queued drains, or tool turns. `AcpModel::stream`
    /// deliberately does not call it because provider request bodies erase the
    /// synthetic marker, so a provider-side call would keep idle sessions alive
    /// indefinitely and diverge from TypeScript.
    pub fn record_user_message(&self, session_id: &str) {
        self.0.idle.record_user_message(session_id);
    }

    /// Whether a live ACP session is currently tracked for `session_id`.
    pub fn has_session(&self, session_id: &str) -> bool {
        self.0
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains_key(session_id)
    }

    pub fn idle_tracker(&self) -> &CliSessionIdleTracker {
        &self.0.idle
    }

    pub fn process_table(&self) -> &SessionProcessTable {
        &self.0.processes
    }

    fn checkout(
        &self,
        session_id: &str,
        fingerprint: &AcpSessionFingerprint,
        allow_live_update: bool,
        uses_muse_host_access: bool,
    ) -> CheckoutOutcome {
        let mut sessions = self.0.sessions.lock().unwrap_or_else(|e| e.into_inner());
        if self.0.draining.load(Ordering::SeqCst) {
            return CheckoutOutcome::Fresh { evicted: None };
        }
        let matches = sessions.get(session_id).is_some_and(|entry| {
            self.0.idle.is_tracking(session_id)
                && entry.fingerprint == *fingerprint
                && entry
                    .parked
                    .as_ref()
                    .is_some_and(|parked| !parked.transport.is_closed())
        });
        if matches
            && let Some(entry) = sessions.get_mut(session_id)
            && let Some(parked) = entry.parked.take()
        {
            let live_mode = allow_live_update.then(|| {
                Arc::new(Mutex::new(
                    fingerprint.runtime_mode.unwrap_or(RuntimeMode::Supervised),
                ))
            });
            let muse_revoke = uses_muse_host_access.then(ProcessCancellation::default);
            entry.live_mode = live_mode.clone();
            entry.uses_muse_host_access = uses_muse_host_access;
            entry.muse_revoke = muse_revoke.clone();
            entry.is_busy.store(true, Ordering::SeqCst);
            return CheckoutOutcome::Reused {
                identity: Arc::clone(&entry.identity),
                parked,
                live_mode,
                muse_revoke,
            };
        }
        let evicted = sessions.remove(session_id).and_then(|entry| entry.parked);
        self.0.idle.forget(session_id);
        CheckoutOutcome::Fresh { evicted }
    }

    fn register_active(
        &self,
        session_id: &str,
        fingerprint: AcpSessionFingerprint,
        allow_live_update: bool,
        uses_muse_host_access: bool,
    ) -> (
        Arc<()>,
        Option<Arc<Mutex<RuntimeMode>>>,
        Option<ProcessCancellation>,
    ) {
        let identity = Arc::new(());
        let is_busy = Arc::new(AtomicBool::new(true));
        let probe = Arc::clone(&is_busy);
        let live_mode = allow_live_update.then(|| {
            Arc::new(Mutex::new(
                fingerprint.runtime_mode.unwrap_or(RuntimeMode::Supervised),
            ))
        });
        let muse_revoke = uses_muse_host_access.then(ProcessCancellation::default);
        let (evicted, token) = {
            let mut sessions = self.0.sessions.lock().unwrap_or_else(|e| e.into_inner());
            if self.0.draining.load(Ordering::SeqCst) {
                return (identity, live_mode, muse_revoke);
            }
            let evicted = sessions
                .insert(
                    session_id.to_owned(),
                    PooledAcpEntry {
                        identity: Arc::clone(&identity),
                        fingerprint,
                        is_busy,
                        live_mode: live_mode.clone(),
                        uses_muse_host_access,
                        muse_revoke: muse_revoke.clone(),
                        parked: None,
                    },
                )
                .and_then(|old| old.parked);
            let token = self.0.idle.watch(
                session_id,
                session_id,
                Arc::new(move || probe.load(Ordering::SeqCst)),
            );
            (evicted, token)
        };
        if let Some(evicted) = evicted {
            tokio::spawn(stop_parked(evicted));
        }
        if let Some(token) = token {
            self.spawn_idle_driver(token);
        }
        (identity, live_mode, muse_revoke)
    }

    /// Synchronize the live runtime mode of an active or parked ACP session.
    ///
    /// Ordinary owner chats apply the updated mode immediately to subsequent
    /// permission requests. Muse processes spawned with host access (`full-access`)
    /// are revoked and stopped on downgrade to `supervised`, since Muse's sandbox
    /// is fixed at process startup.
    pub fn set_runtime_mode(&self, session_id: &str, mode: RuntimeMode) {
        let (revoke, parked) = {
            let mut sessions = self.0.sessions.lock().unwrap_or_else(|e| e.into_inner());
            let Some(entry) = sessions.get_mut(session_id) else {
                return;
            };
            if let Some(live_mode) = &entry.live_mode {
                *live_mode.lock().unwrap_or_else(|e| e.into_inner()) = mode;
            }
            let revoke_muse_access = mode == RuntimeMode::Supervised && entry.uses_muse_host_access;
            if revoke_muse_access {
                self.0.idle.forget(session_id);
                let removed = sessions.remove(session_id);
                (
                    removed.as_ref().and_then(|entry| entry.muse_revoke.clone()),
                    removed.and_then(|entry| entry.parked),
                )
            } else {
                (None, None)
            }
        };
        if let Some(cancel) = revoke {
            cancel.cancel();
        }
        if let Some(parked) = parked
            && let Ok(handle) = tokio::runtime::Handle::try_current()
        {
            handle.spawn(stop_parked(parked));
        }
    }

    fn park(&self, session_id: &str, identity: &Arc<()>, parked: ParkedAcpSession) {
        if self.0.draining.load(Ordering::SeqCst) || parked.transport.is_closed() {
            self.discard(session_id, identity);
            tokio::spawn(stop_parked(parked));
            return;
        }
        if let Some(lease) = &parked.mcp_lease {
            lease.pause_turn();
        }
        let rejected = {
            let mut sessions = self.0.sessions.lock().unwrap_or_else(|e| e.into_inner());
            match sessions.get_mut(session_id) {
                Some(entry) if Arc::ptr_eq(&entry.identity, identity) => {
                    entry.muse_revoke = None;
                    entry.parked = Some(parked);
                    entry.is_busy.store(false, Ordering::SeqCst);
                    None
                }
                _ => Some(parked),
            }
        };
        if let Some(rejected) = rejected {
            tokio::spawn(stop_parked(rejected));
            return;
        }
        if !self.0.draining.load(Ordering::SeqCst)
            && let Some(token) = self.0.idle.rearm_driver()
        {
            self.spawn_idle_driver(token);
        }
    }

    fn discard(&self, session_id: &str, identity: &Arc<()>) {
        let removed = {
            let mut sessions = self.0.sessions.lock().unwrap_or_else(|e| e.into_inner());
            let should_remove = sessions
                .get(session_id)
                .is_some_and(|entry| Arc::ptr_eq(&entry.identity, identity));
            if should_remove {
                self.0.idle.forget(session_id);
                sessions.remove(session_id)
            } else {
                None
            }
        };
        if let Some(parked) = removed.and_then(|entry| entry.parked) {
            tokio::spawn(stop_parked(parked));
        }
    }

    /// Gracefully stop one pooled ACP session (`session/close`, then `SIGTERM`
    /// with bounded `SIGKILL` escalation).
    pub async fn stop_session(&self, session_id: &str) {
        let parked = {
            let mut sessions = self.0.sessions.lock().unwrap_or_else(|e| e.into_inner());
            self.0.idle.forget(session_id);
            sessions.remove(session_id).and_then(|entry| entry.parked)
        };
        if let Some(parked) = parked {
            stop_parked(parked).await;
        }
    }

    async fn stop_parked_for_owner(&self, session_id: &str, owner: &str) {
        let parked = {
            let mut sessions = self.0.sessions.lock().unwrap_or_else(|e| e.into_inner());
            if sessions.get(session_id).is_some_and(|entry| {
                entry.parked.is_some() && entry.fingerprint.owner_id.as_deref() == Some(owner)
            }) {
                self.0.idle.forget(session_id);
                sessions.remove(session_id).and_then(|entry| entry.parked)
            } else {
                None
            }
        };
        if let Some(parked) = parked {
            stop_parked(parked).await;
        }
    }

    /// Reap any idle sessions past the 10-minute lease right now and await their
    /// graceful teardown.
    pub async fn reap_expired_now(&self) -> Vec<String> {
        let expired = self.0.idle.reap();
        let mut stopped = Vec::new();
        let mut to_stop = Vec::new();
        for item in expired {
            if let Some(parked) = self.take_expired(&item.session_id) {
                stopped.push(item.session_id);
                to_stop.push(parked);
            }
        }
        futures_util::future::join_all(to_stop.into_iter().map(stop_parked)).await;
        stopped
    }

    /// Stop the idle reaper and gracefully shut down every live parked ACP session.
    pub async fn shutdown(&self) {
        self.0.draining.store(true, Ordering::SeqCst);
        let _ = self.0.shutdown_tx.send(true);
        let drained: Vec<(String, Option<ParkedAcpSession>)> = {
            let mut sessions = self.0.sessions.lock().unwrap_or_else(|e| e.into_inner());
            sessions
                .drain()
                .map(|(id, entry)| (id, entry.parked))
                .collect()
        };
        for (id, _) in &drained {
            self.0.idle.forget(id);
        }
        futures_util::future::join_all(
            drained
                .into_iter()
                .filter_map(|(_, parked)| parked.map(stop_parked)),
        )
        .await;
    }

    fn take_expired(&self, session_id: &str) -> Option<ParkedAcpSession> {
        let mut sessions = self.0.sessions.lock().unwrap_or_else(|e| e.into_inner());
        // A fresh registration can replace the expired lease before this callback runs.
        if self.0.idle.is_tracking(session_id)
            || !sessions
                .get(session_id)
                .is_some_and(|entry| !entry.is_busy.load(Ordering::SeqCst))
        {
            return None;
        }
        sessions.remove(session_id).and_then(|entry| entry.parked)
    }

    fn spawn_idle_driver(&self, token: DriverToken) {
        if self.0.draining.load(Ordering::SeqCst) {
            drop(token);
            return;
        }
        let pool = self.clone();
        let cancel = self.0.shutdown_tx.subscribe();
        tokio::spawn(async move {
            pool.0
                .idle
                .drive(token, cancel, |expired| {
                    if let Some(parked) = pool.take_expired(&expired.session_id) {
                        tokio::spawn(stop_parked(parked));
                    }
                })
                .await;
        });
    }
}

async fn stop_parked(mut parked: ParkedAcpSession) {
    parked
        .transport
        .shutdown_session(Some(&parked.acp_session_id))
        .await;
    drop(parked.mcp_lease);
}

pub(crate) enum AcpProjectSources {
    Owner {
        database: DatabaseWorker,
        owner: String,
    },
    #[cfg(test)]
    Fixture(Option<String>),
}

impl AcpProjectSources {
    pub(crate) fn for_owner(database: DatabaseWorker, owner: impl Into<String>) -> Self {
        Self::Owner {
            database,
            owner: owner.into(),
        }
    }

    fn owner(&self) -> Option<&str> {
        match self {
            Self::Owner { owner, .. } => Some(owner),
            #[cfg(test)]
            Self::Fixture(owner) => owner.as_deref(),
        }
    }

    pub(crate) async fn check(&self) -> std::io::Result<()> {
        match self {
            Self::Owner { database, owner } => {
                // A provider can read independently of Jait's mediated tools.
                ProjectSourceRestrictions::require_unrestricted_reads(database, owner).await
            }
            #[cfg(test)]
            Self::Fixture(_) => Ok(()),
        }
    }
}

pub struct AcpModel {
    /// Only ordinary chats may inherit a revocable session grant.
    pub(crate) thread_execution: bool,
    pub(crate) allow_session_approve_all: bool,
    /// Fresh utility turns have no chat grants, steering or consent prompts.
    pub(crate) text_only: Option<Authority>,
    pub(crate) workflow: Option<WorkflowApproval>,
    pub(crate) account: Option<crate::providers::account_process::AccountScope>,
    pub(crate) pool: Option<AcpSessionPool>,
    pub(crate) project_sources: AcpProjectSources,
    pub config: AcpProviderConfig,
    pub(crate) env: Vec<(String, String)>,
    pub cwd: PathBuf,
    pub consent: ConsentManager,
    pub session_id: String,
    /// The model the user chose, set on the agent's session before the prompt.
    pub model: Option<String>,
    /// The reasoning effort the user chose, set on the agent's advertised effort option.
    pub reasoning_effort: Option<String>,
    /// The response style the user chose. Its block leads the prompt text, as Node's CLI path does.
    pub response_style: Option<String>,
    /// The resolved turn posture. Full-access auto-approves permission requests. Providers that
    /// advertise session modes also receive a best-effort `session/set_mode`.
    pub(crate) runtime_mode: Option<RuntimeMode>,
    pub(crate) persona: Option<String>,
    pub(crate) instructions: Option<super::chat_instructions::Instructions>,
    pub(crate) question_branch: bool,
    pub(crate) steering: std::sync::Mutex<Option<tokio::sync::mpsc::Receiver<AcpSteeringMessage>>>,
    pub(crate) mcp: Option<(
        super::acp_mcp::Grants,
        String,
        crate::services::input_requests::QuestionResume,
    )>,
}

/// Public text for a choice the agent refuses or does not offer. The turn shows it as its error, so
/// it names only the setting and carries no agent output.
const MODEL_REFUSED: &str = "The ACP agent did not accept the selected model.";
const EFFORT_REFUSED: &str = "The ACP agent did not accept the selected reasoning effort.";
const EFFORT_NOT_OFFERED: &str = "The ACP agent does not offer the selected reasoning effort.";
const SANDBOX_REFUSED: &str = "Muse could not disable its session sandbox.";

/// One `session/set_config_option` request for a choice the user made.
#[derive(Debug, PartialEq, Eq)]
struct OptionRequest {
    config_id: String,
    value: String,
    /// The public text if the agent refuses this request.
    refused: &'static str,
}

/// The requests for the user's model and effort, in the order Node sends them. The model uses the
/// advertised config id when present, falling back to `model`. An agent that
/// advertises no effort option cannot honor the choice.
fn option_requests(
    model: Option<&str>,
    reasoning_effort: Option<&str>,
    created: &Value,
) -> Result<Vec<OptionRequest>, &'static str> {
    let mut requests = Vec::new();
    if let Some(model) = model {
        requests.push(OptionRequest {
            config_id: model_config(&created["configOptions"])
                .and_then(|option| option["id"].as_str())
                .unwrap_or("model")
                .into(),
            value: model.into(),
            refused: MODEL_REFUSED,
        });
    }
    if let Some(effort) = reasoning_effort {
        let config_id =
            find_reasoning_effort_config(&created["configOptions"]).ok_or(EFFORT_NOT_OFFERED)?;
        requests.push(OptionRequest {
            config_id,
            value: effort.into(),
            refused: EFFORT_REFUSED,
        });
    }
    Ok(requests)
}

/// Why session setup stopped. Only a refused or unoffered choice has text for the user.
enum SetupFailure {
    Transport(TransportError),
    NoSession,
    Refused(&'static str),
}

// Remove an unanswered prompt synchronously when the ACP turn stops waiting.
// Persistence and observers run off the async worker, matching other consent users.
struct PendingAcpConsent {
    manager: ConsentManager,
    id: String,
}
impl Drop for PendingAcpConsent {
    fn drop(&mut self) {
        if let Some(claim) = self.manager.claim_cancelled(&self.id) {
            let manager = self.manager.clone();
            tokio::task::spawn_blocking(move || {
                let _ = manager.finalize_cancelled(claim);
            });
        }
    }
}

fn wait_for_acp_consent(
    manager: ConsentManager,
    mut handle: ConsentHandle,
    request_id: String,
    individual: bool,
) -> impl std::future::Future<Output = (String, bool)> {
    let pending = PendingAcpConsent {
        manager,
        id: handle.id.clone(),
    };
    async move {
        let _pending = pending;
        use crate::security::consent_manager::DecisionVia;
        let approved = handle.wait().await.is_ok_and(|d| {
            d.approved
                && (!individual || matches!(d.decided_via, DecisionVia::Click | DecisionVia::Voice))
        });
        (request_id, approved)
    }
}

fn failure(error: impl ToString) -> StreamFailure {
    StreamFailure::Other(error.to_string())
}

/// Only the current turn carries complete images. Historical text and file
/// labels are replayed from the durable transcript.
fn request_text(content: &Value) -> String {
    if let Some(text) = content.as_str() {
        return text.to_owned();
    }
    content
        .as_array()
        .into_iter()
        .flatten()
        .filter(|part| part["type"] == "text")
        .filter_map(|part| part["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn prompt_blocks(body: &Value, text: String) -> Value {
    let mut blocks = Vec::new();
    if !text.is_empty() {
        blocks.push(json!({"type":"text","text":text}));
    }
    if let Some(parts) = body["messages"]
        .as_array()
        .and_then(|items| items.last())
        .and_then(|m| m["content"].as_array())
    {
        for part in parts.iter().filter(|part| part["type"] == "image_url") {
            let Some((mime, data)) = part["image_url"]["url"]
                .as_str()
                .and_then(|url| url.strip_prefix("data:"))
                .and_then(|encoded| encoded.split_once(";base64,"))
            else {
                continue;
            };
            if mime.starts_with("image/") && !data.is_empty() {
                blocks.push(json!({"type":"image","mimeType":mime,"data":data}));
            }
        }
    }
    Value::Array(blocks)
}

fn transcript(body: &Value, scope: (&str, &str)) -> String {
    let messages = body["messages"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let Some((request, history)) = messages.split_last() else {
        return String::new();
    };
    let current = request_text(&request["content"]);
    match super::chat_recovery::context::build(history, scope.0, scope.1, false) {
        Some(saved) => format!("{saved}\n\nCurrent request:\n{current}"),
        None => current,
    }
}

const ASK_INSTRUCTIONS: &str = "You are in ASK mode. The user is asking a question and expects an answer — not code changes. Respond with helpful, accurate information. You may read files and search the codebase for context, but do NOT make any file modifications or run any destructive commands.";

fn question_prompt(body: &Value, scope: (&str, &str)) -> String {
    const CONTEXT_LIMIT: usize = 20;
    const MESSAGE_LIMIT: usize = 1200;
    let mut text =
        format!("Jait session instructions:\n<system>\n{ASK_INSTRUCTIONS}\n</system>\n\n");
    let messages = body["messages"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let Some((request, history)) = messages.split_last() else {
        return text;
    };
    if let Some(saved) = super::chat_recovery::context::build(history, scope.0, scope.1, true) {
        text.push_str(&saved);
        text.push_str("\n\n");
    }
    let recent: Vec<_> = history
        .iter()
        .rev()
        .filter_map(|message| {
            let role = match message["role"].as_str()? {
                "user" => "User",
                "assistant" => "Assistant",
                _ => return None,
            };
            if message["synthetic"] == true {
                return None;
            }
            let content = crate::tools::agent_loop::conversation_text(&message["content"]);
            // Match ECMAScript whitespace, including BOM and excluding NEL.
            let compact = content
                .split(|c: char| (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}')
                .filter(|word| !word.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            if compact.is_empty() {
                return None;
            }
            let mut line = format!("{role}: ");
            if compact.encode_utf16().count() > MESSAGE_LIMIT {
                // Count UTF-16 units like the reference while keeping full Unicode characters.
                let mut remaining = MESSAGE_LIMIT - 3;
                line.extend(compact.chars().take_while(|c| {
                    let units = c.len_utf16();
                    if units > remaining {
                        return false;
                    }
                    remaining -= units;
                    true
                }));
                line.push_str("...");
            } else {
                line.push_str(&compact);
            }
            Some(super::chat_recovery::context::escape(&line))
        })
        .take(CONTEXT_LIMIT)
        .collect();
    if !recent.is_empty() {
        text.push_str(&format!(
            "Recent active chat context (last {CONTEXT_LIMIT} messages before this turn):\n"
        ));
        for line in recent.iter().rev() {
            text.push_str(line);
            text.push('\n');
        }
        text.push('\n');
    }
    text.push_str("User request:\n");
    text.push_str(&request_text(&request["content"]));
    text
}

/// Prompt text for a fresh ACP session (includes durable transcript recovery,
/// system context, response style, and persona).
fn prompt_text(
    body: &Value,
    response_style: Option<&str>,
    question_branch: bool,
    scope: (&str, &str),
) -> String {
    let text = if question_branch {
        question_prompt(body, scope)
    } else {
        transcript(body, scope)
    };
    let system_context = body["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|message| message["role"] == "system")
        .filter_map(|message| message["content"].as_str())
        .collect::<Vec<_>>()
        .join("\n\n");
    let text = if system_context.is_empty() {
        text
    } else {
        format!("{system_context}\n\n{text}")
    };
    match crate::prompts::response_style_block(response_style) {
        Some(block) => format!("{block}\n\n{text}"),
        None => text,
    }
}

/// Prompt text for a reused live ACP session: the agent already holds prior
/// conversation state in its live session, so send only the current turn's
/// system context (e.g. turn-specific skill guidance) and current user request.
fn reused_prompt_text(body: &Value) -> String {
    let messages = body["messages"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let current = messages
        .last()
        .map(|request| request_text(&request["content"]))
        .unwrap_or_default();
    let system_context = messages
        .iter()
        .filter(|message| message["role"] == "system")
        .filter_map(|message| message["content"].as_str())
        .collect::<Vec<_>>()
        .join("\n\n");
    if system_context.is_empty() {
        current
    } else {
        format!("{system_context}\n\n{current}")
    }
}

impl AcpModel {
    fn fingerprint(&self, cwd: &str) -> AcpSessionFingerprint {
        AcpSessionFingerprint {
            owner_id: self
                .project_sources
                .owner()
                .map(str::to_owned)
                .or_else(|| self.mcp.as_ref().map(|(_, owner, _)| owner.clone())),
            provider_id: self.config.id.clone(),
            provider_type: self.config.provider_type.clone(),
            command: self.config.command.clone(),
            args: self.config.args.clone(),
            env: self.env.clone(),
            cwd: cwd.to_owned(),
            account_identity: self.account.as_ref().map(|scope| scope.identity_key()),
            model: self.model.clone(),
            reasoning_effort: self.reasoning_effort.clone(),
            response_style: self.response_style.clone(),
            runtime_mode: self.runtime_mode,
            persona: self.persona.clone(),
            session_instructions: self
                .instructions
                .as_ref()
                .map(|value| (value.session.clone(), value.workflow_tools)),
            mcp: self
                .mcp
                .as_ref()
                .map(|(_, owner, scope)| McpGrantFingerprint {
                    owner: owner.clone(),
                    project_id: scope.project_id.clone(),
                    project_root: scope.project_root.clone(),
                    operator_acp: scope.selection.operator_acp,
                    ask_mode: scope.selection.ask_mode,
                    has_handoff: scope.selection.handoff.is_some(),
                    persona_id: scope.selection.persona.id().map(str::to_owned),
                }),
        }
    }

    async fn spawn_fresh_session(
        &self,
        cwd: &str,
        cancellation: &ProcessCancellation,
        pool: Option<&AcpSessionPool>,
    ) -> Result<
        (
            AcpTransport,
            AcpTransportEventReceiver,
            String,
            AcpSteeringMode,
            Option<super::acp_mcp::Lease>,
        ),
        Result<ParsedStream, StreamFailure>,
    > {
        let mcp_tool_names: Vec<_> = super::channels_mount::project_mcp_tool_definitions()
            .map_err(|e| Err(failure(e)))?
            .filter_map(|tool| tool["name"].as_str().map(str::to_owned))
            .collect();
        self.project_sources
            .check()
            .await
            .map_err(|error| Err(failure(error)))?;
        if cancellation.is_cancelled() {
            return Err(Ok(ParsedStream {
                interrupted: true,
                ..ParsedStream::default()
            }));
        }
        let (mut transport, events, _) = AcpTransport::spawn_configured(
            &self.config,
            cwd,
            &self.env,
            self.account.as_ref(),
            self.workflow.as_ref().map(|task| &task.workspace),
            self.runtime_mode == Some(RuntimeMode::FullAccess),
            self.mcp.is_some(),
        )
        .map_err(|e| Err(failure(e)))?;
        if let Some(pool) = pool {
            transport.attach_process_table(
                pool.0.processes.clone(),
                Arc::clone(&pool.0.signals),
                pool.0.escalation_delay,
            );
        }
        transport.set_mcp_tool_name_resolver(std::sync::Arc::new(move |server, name| {
            crate::routes::mcp_server::find_registered_mcp_tool_name(&mcp_tool_names, server, name)
        }));
        let mcp_lease = self.mcp.as_ref().and_then(|(grants, owner, scope)| {
            grants.issue(
                owner.clone(),
                self.session_id.clone(),
                scope.clone(),
                self.question_branch,
            )
        });
        let mcp_servers = mcp_lease
            .as_ref()
            .map_or_else(Vec::new, |lease| lease.servers());
        let handshake = async {
            let initialized = transport
                .initialize(&self.config.provider_type)
                .await
                .map_err(SetupFailure::Transport)?;
            let servers = mcp_servers
                .into_iter()
                .map(serde_json::from_value)
                .collect::<Result<Vec<acp::McpServer>, _>>()
                .map_err(|_| {
                    SetupFailure::Transport(TransportError::Io("Invalid ACP tool server".into()))
                })?;
            let created = transport
                .request_typed(acp::NewSessionRequest::new(cwd).mcp_servers(servers))
                .await
                .map_err(SetupFailure::Transport)?;
            let Some(acp_session) = created["sessionId"].as_str().map(str::to_owned) else {
                return Err(SetupFailure::NoSession);
            };
            let supports_session_modes = created["modes"].is_object();
            let mut settings = created;
            for (model, effort) in [
                (self.model.as_deref(), None),
                (None, self.reasoning_effort.as_deref()),
            ] {
                for request in
                    option_requests(model, effort, &settings).map_err(SetupFailure::Refused)?
                {
                    let result = transport
                        .request_typed(acp::SetSessionConfigOptionRequest::new(
                            acp_session.clone(),
                            request.config_id,
                            request.value.as_str(),
                        ))
                        .await
                        .map_err(|error| match error {
                            TransportError::Rpc(_) => SetupFailure::Refused(request.refused),
                            other => SetupFailure::Transport(other),
                        })?;
                    if result["configOptions"].is_array() {
                        settings = result;
                    }
                }
            }
            // TS `allowMuseHostAccess`: a full-access muse-code-acp adapter
            // session must run with its own sandbox disabled, or the turn
            // cannot reach host project files. Fail setup rather than
            // silently running sandboxed.
            if self.runtime_mode == Some(RuntimeMode::FullAccess)
                && self.config.uses_muse_acp_adapter()
                && let Some(sandbox) = settings["configOptions"].as_array().and_then(|options| {
                    options
                        .iter()
                        .find(|option| option["id"] == "sandbox" && option["type"] == "select")
                })
                && sandbox["currentValue"] != "disabled"
                && sandbox["options"]
                    .as_array()
                    .is_some_and(|options| options.iter().any(|o| o["value"] == "disabled"))
            {
                transport
                    .request_typed(acp::SetSessionConfigOptionRequest::new(
                        acp_session.clone(),
                        "sandbox",
                        "disabled",
                    ))
                    .await
                    .map_err(|error| match error {
                        TransportError::Rpc(_) => SetupFailure::Refused(SANDBOX_REFUSED),
                        other => SetupFailure::Transport(other),
                    })?;
            }
            if supports_session_modes && let Some(mode) = self.runtime_mode {
                let mode_id = match mode {
                    RuntimeMode::FullAccess => "full-access",
                    RuntimeMode::Supervised => "supervised",
                };
                let _ = transport
                    .request_typed(acp::SetSessionModeRequest::new(
                        acp_session.clone(),
                        mode_id,
                    ))
                    .await;
            }
            Ok::<_, SetupFailure>((
                acp_session,
                AcpSteeringMode::from_initialize(&initialized, None, &self.config.provider_type),
            ))
        };
        let startup_timeout = self.config.startup_timeout(Duration::from_secs(60));
        let created = tokio::select! {
            _ = cancellation.wait_cancelled() => {
                transport.shutdown().await;
                return Err(Ok(ParsedStream { interrupted: true, ..ParsedStream::default() }));
            }
            created = tokio::time::timeout(startup_timeout, handshake) => created,
        };
        let (acp_session, steering_mode) = match created {
            Ok(Ok(session)) => session,
            Ok(Err(SetupFailure::Transport(error))) => {
                transport.shutdown().await;
                return Err(Err(failure(format!("{error:?}"))));
            }
            Ok(Err(SetupFailure::NoSession)) => {
                transport.shutdown().await;
                return Err(Err(failure("ACP agent returned no session")));
            }
            Ok(Err(SetupFailure::Refused(message))) => {
                transport.shutdown().await;
                return Err(Err(StreamFailure::SettingRejected(message)));
            }
            Err(_) => {
                transport.shutdown().await;
                return Err(Err(failure("ACP agent did not start in time")));
            }
        };
        Ok((transport, events, acp_session, steering_mode, mcp_lease))
    }
}

async fn wait_optional_cancel(cancel: Option<&ProcessCancellation>) {
    match cancel {
        Some(cancel) => cancel.wait_cancelled().await,
        None => std::future::pending::<()>().await,
    }
}

const ACP_STREAM_BATCH_EVENTS: usize = 64;
const ACP_STREAM_BATCH_TEXT_BYTES: usize = 64 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
enum AcpDeltaKind {
    Token,
    Thinking,
}

impl TurnProvider for AcpModel {
    fn has_external_project_grant(&self) -> bool {
        self.mcp.as_ref().is_some_and(|(grants, _, scope)| {
            grants.permits_project_skills(self.question_branch, scope)
        })
    }

    fn stream<'a>(
        &'a self,
        body: Value,
        cancellation: &'a ProcessCancellation,
        sink: EventSink,
    ) -> BoxFuture<'a, Result<ParsedStream, StreamFailure>> {
        self.stream_with_generation_authority(body, cancellation, sink, None)
    }

    fn stream_with_prompt_positions<'a>(
        &'a self,
        body: Value,
        _prompts: RequestPromptPositions,
        _input_budget: f64,
        sources: RequestSources<'a>,
        cancellation: &'a ProcessCancellation,
        sink: EventSink,
    ) -> BoxFuture<'a, Result<ParsedStream, StreamFailure>> {
        self.stream_request(body, cancellation, sink, None, sources.presentation)
    }
}

impl AcpModel {
    pub(crate) fn stream_with_generation_authority<'a>(
        &'a self,
        body: Value,
        cancellation: &'a ProcessCancellation,
        sink: EventSink,
        generation: Option<&'a Authority>,
    ) -> BoxFuture<'a, Result<ParsedStream, StreamFailure>> {
        self.stream_request(
            body,
            cancellation,
            sink,
            generation,
            Presentation::default(),
        )
    }

    fn stream_request<'a>(
        &'a self,
        body: Value,
        cancellation: &'a ProcessCancellation,
        sink: EventSink,
        generation: Option<&'a Authority>,
        presentation: Presentation,
    ) -> BoxFuture<'a, Result<ParsedStream, StreamFailure>> {
        Box::pin(async move {
            let approval_authority = self
                .workflow
                .as_ref()
                .map(|task| &task.authority)
                .or(generation);
            // Workflow, generation, and text-only streams enforce their own
            // per-update limits. The scoped batch sink belongs to ordinary chat.
            let batch_sink = if approval_authority.is_none() && self.text_only.is_none() {
                ACTIVE_BATCH_SINK
                    .try_with(|scoped| {
                        (scoped.sink_ptr == Arc::as_ptr(&sink) as *const () as usize)
                            .then(|| scoped.batch.clone())
                    })
                    .ok()
                    .flatten()
            } else {
                None
            };
            let authority_error = if generation.is_some() {
                "Repository generation authority changed."
            } else {
                "Workflow authority changed before startup."
            };
            if let Some(allowed) = &self.text_only
                && (self.mcp.is_some()
                    || self.workflow.is_some()
                    || cancellation.is_cancelled()
                    || !allowed().await)
            {
                return Err(failure("Provider selection changed before startup."));
            }
            if let Some(allowed) = approval_authority
                && (self.mcp.is_some() || cancellation.is_cancelled() || !allowed().await)
            {
                return Err(failure(authority_error));
            }
            let cwd = if self.account.is_some() {
                crate::providers::account_process::WORKSPACE.to_owned()
            } else {
                self.cwd.to_string_lossy().into_owned()
            };
            let reusable_pool = self.pool.as_ref().filter(|_| {
                self.text_only.is_none() && approval_authority.is_none() && !self.question_branch
            });
            let fingerprint = reusable_pool.map(|_| self.fingerprint(&cwd));
            // The idle lease is refreshed by the chat route for human messages only
            // (TypeScript `packages/gateway/src/routes/chat.ts:4393`). Do not refresh
            // it here: ACP request bodies do not retain the synthetic/queued marker,
            // so provider-side refreshes would keep sessions alive for tool turns and
            // system notifications.

            let allow_live_update = !self.thread_execution
                && self.allow_session_approve_all
                && approval_authority.is_none()
                && self.persona.is_none()
                && self.mcp.as_ref().is_none_or(|(_, _, scope)| {
                    !scope.selection.ask_mode && scope.selection.persona.id().is_none()
                });
            let uses_muse_host_access = allow_live_update
                && self.runtime_mode == Some(RuntimeMode::FullAccess)
                && (self.config.uses_native_muse_host() || self.config.uses_muse_acp_adapter());

            let mut steering_rx = self.steering.lock().unwrap().take();
            let mut tried_reuse = false;

            loop {
                #[cfg(target_os = "linux")]
                let mut prior_vibe = None;
                let (
                    transport,
                    events,
                    acp_session,
                    steering_mode,
                    mcp_lease,
                    reused,
                    pool_identity,
                    live_mode,
                    muse_revoke,
                ) = if !tried_reuse
                    && let (Some(pool), Some(fp)) = (reusable_pool, fingerprint.as_ref())
                {
                    if let Err(error) = self.project_sources.check().await {
                        if let Some(owner) = self.project_sources.owner() {
                            pool.stop_parked_for_owner(&self.session_id, owner).await;
                        }
                        return Err(failure(error));
                    }
                    if cancellation.is_cancelled() {
                        return Ok(ParsedStream {
                            interrupted: true,
                            ..ParsedStream::default()
                        });
                    }
                    match pool.checkout(
                        &self.session_id,
                        fp,
                        allow_live_update,
                        uses_muse_host_access,
                    ) {
                        CheckoutOutcome::Reused {
                            identity,
                            parked,
                            live_mode,
                            muse_revoke,
                        } => {
                            let account_ok = self
                                .account
                                .as_ref()
                                .is_none_or(|scope| scope.verify().is_ok());
                            if account_ok {
                                #[cfg(target_os = "linux")]
                                {
                                    prior_vibe = parked.vibe_progress.map(|p| *p);
                                }
                                (
                                    parked.transport,
                                    parked.events,
                                    parked.acp_session_id,
                                    parked.steering_mode,
                                    parked.mcp_lease,
                                    true,
                                    Some(identity),
                                    live_mode,
                                    muse_revoke,
                                )
                            } else {
                                pool.discard(&self.session_id, &identity);
                                stop_parked(parked).await;
                                let (t, ev, s, sm, lease) = match self
                                    .spawn_fresh_session(&cwd, cancellation, Some(pool))
                                    .await
                                {
                                    Ok(parts) => parts,
                                    Err(early) => return early,
                                };
                                let (id, live_mode, muse_revoke) = pool.register_active(
                                    &self.session_id,
                                    fp.clone(),
                                    allow_live_update,
                                    uses_muse_host_access,
                                );
                                (t, ev, s, sm, lease, false, Some(id), live_mode, muse_revoke)
                            }
                        }
                        CheckoutOutcome::Fresh { evicted } => {
                            if let Some(evicted) = evicted {
                                stop_parked(evicted).await;
                            }
                            let (t, ev, s, sm, lease) = match self
                                .spawn_fresh_session(&cwd, cancellation, Some(pool))
                                .await
                            {
                                Ok(parts) => parts,
                                Err(early) => return early,
                            };
                            let (id, live_mode, muse_revoke) = pool.register_active(
                                &self.session_id,
                                fp.clone(),
                                allow_live_update,
                                uses_muse_host_access,
                            );
                            (t, ev, s, sm, lease, false, Some(id), live_mode, muse_revoke)
                        }
                    }
                } else {
                    let (t, ev, s, sm, lease) = match self
                        .spawn_fresh_session(&cwd, cancellation, reusable_pool)
                        .await
                    {
                        Ok(parts) => parts,
                        Err(early) => return early,
                    };
                    let (id, live_mode, muse_revoke) = match (reusable_pool, fingerprint.as_ref()) {
                        (Some(pool), Some(fp)) => {
                            let (id, live_mode, muse_revoke) = pool.register_active(
                                &self.session_id,
                                fp.clone(),
                                allow_live_update,
                                uses_muse_host_access,
                            );
                            (Some(id), live_mode, muse_revoke)
                        }
                        _ => (None, None, None),
                    };
                    (t, ev, s, sm, lease, false, id, live_mode, muse_revoke)
                };

                #[cfg(target_os = "linux")]
                let vibe_usage = if self.config.provider_type == "mistral-vibe"
                    && let Some(account) = &self.account
                {
                    crate::providers::vibe_usage::TurnJournal::start(
                        account.clone(),
                        acp_session.clone(),
                        &self.env,
                        prior_vibe,
                    )
                    .await
                } else {
                    None
                };

                if let Some(allowed) = approval_authority
                    && (cancellation.is_cancelled() || !allowed().await)
                {
                    let mut transport = transport;
                    transport.shutdown().await;
                    return Err(failure(if generation.is_some() {
                        authority_error
                    } else {
                        "Workflow authority changed before the prompt."
                    }));
                }
                if let Some(allowed) = &self.text_only
                    && (cancellation.is_cancelled() || !allowed().await)
                {
                    let mut transport = transport;
                    transport.shutdown().await;
                    return Err(failure("Provider selection changed before the prompt."));
                }

                let source_policy = self.project_sources.check().await;
                if source_policy.is_err() || cancellation.is_cancelled() {
                    if let (Some(pool), Some(id)) = (reusable_pool, pool_identity.as_ref()) {
                        pool.discard(&self.session_id, id);
                    }
                    drop(mcp_lease);
                    let mut transport = transport;
                    transport.shutdown_session(Some(&acp_session)).await;
                    source_policy.map_err(failure)?;
                    return Ok(ParsedStream {
                        interrupted: true,
                        ..ParsedStream::default()
                    });
                }
                if reused && let (Some(lease), Some((_, _, scope))) = (&mcp_lease, &self.mcp) {
                    lease.resume_turn(scope.clone(), self.question_branch);
                }
                let turn_id = uuid::Uuid::new_v4().to_string();
                let mut turn_body = body.clone();
                if let Some(messages) = turn_body["messages"].as_array_mut() {
                    let mut guidance = Vec::new();
                    if !reused {
                        guidance.extend(mcp_lease.as_ref().and_then(|lease| {
                            lease.instructions(
                                &self.config.provider_type,
                                self.instructions.as_ref()?.workflow_tools,
                            )
                        }));
                        if let Some(chat) = &self.instructions {
                            guidance.push(chat.session.clone());
                        }
                    }
                    // A follow-up can request a visual without restarting the
                    // agent or resending the project and durable transcript.
                    if let (Some(lease), Some(chat)) = (&mcp_lease, &self.instructions) {
                        guidance.extend(lease.turn_details(chat.workflow_tools, presentation));
                    }
                    // Goals can change on every turn, including live follow-ups.
                    if let Some(goal) = self
                        .instructions
                        .as_ref()
                        .and_then(|chat| chat.goal.as_ref())
                    {
                        guidance.push(goal.clone());
                    }
                    if !guidance.is_empty() {
                        messages
                            .insert(0, json!({"role":"system","content":guidance.join("\n\n")}));
                    }
                }
                let mut text = if reused || generation.is_some() {
                    reused_prompt_text(&turn_body)
                } else {
                    prompt_text(
                        &turn_body,
                        self.response_style.as_deref(),
                        self.question_branch,
                        (&cwd, &self.session_id),
                    )
                };
                if !reused && let Some(instructions) = &self.persona {
                    text = format!("{instructions}\n\n{text}");
                }
                let steering = steering_rx.take().map(|input| (steering_mode, input));
                let keep_alive = reusable_pool.is_some();
                let thread = self.thread_execution
                    || self.session_id.starts_with("thread-run-")
                    || self
                        .mcp
                        .as_ref()
                        .is_some_and(|(_, _, scope)| scope.selection.thread_execution);
                let thread_scope = thread.then(|| {
                    if self.text_only.is_some()
                        || approval_authority.is_some()
                        || self.question_branch
                    {
                        ThreadScope::Restricted(None)
                    } else if self.runtime_mode == Some(RuntimeMode::FullAccess) {
                        ThreadScope::FullAccess
                    } else {
                        ThreadScope::Restricted(
                            mcp_lease
                                .as_ref()
                                .map(|lease| lease.thread_dispatch(&self.session_id)),
                        )
                    }
                });
                let (owner, mut owned) = AcpSessionOwner::start_with_options(
                    transport,
                    events,
                    self.session_id.clone(),
                    acp_session.clone(),
                    turn_id,
                    prompt_blocks(&turn_body, text),
                    AcpTurnOptions {
                        thread_scope,
                        cancellation: cancellation.clone(),
                        steering,
                        keep_alive,
                    },
                )
                .map_err(|e| {
                    if let (Some(pool), Some(id)) = (reusable_pool, pool_identity.as_ref()) {
                        pool.discard(&self.session_id, id);
                    }
                    failure(e)
                })?;

                let mut content = String::new();
                let mut generation_message = String::new();
                let mut thinking = String::new();
                let mut emitted_output = false;
                let mut delivery = batch_sink
                    .as_ref()
                    .map(|batch| delivery::Delivery::new(sink.clone(), batch.clone()));
                let mut approvals = std::collections::VecDeque::<(usize, RequestConsent)>::new();
                let mut waiting = FuturesUnordered::new();
                let mut interrupted = false;
                let delivery_error = 'stream: loop {
                    if interrupted {
                        delivery = None;
                    }
                    tokio::select! {
                        biased;
                        _ = cancellation.wait_cancelled(), if !interrupted => {
                            interrupted = true;
                            waiting.clear();
                            owner.cancel();
                        }
                        _ = wait_optional_cancel(muse_revoke.as_ref()), if !interrupted => {
                            interrupted = true;
                            waiting.clear();
                            owner.cancel();
                        }
                        Some((request_id, approved)) = waiting.next() => {
                            let request_id: String = request_id;
                            if let Some(allowed) = approval_authority
                                && (!allowed().await || cancellation.is_cancelled())
                            {
                                interrupted=true;
                                waiting.clear();
                                owner.cancel();
                                continue;
                            }
                            if let Ok(true) = owner
                                .resolve_approval(self.session_id.clone(), request_id.clone(), approved)
                                .await
                            {
                                let response = json!({
                                    "type": "tool.approval-response",
                                    "sessionId": self.session_id,
                                    "requestId": request_id,
                                    "approved": approved,
                                });
                                if let Some(writer) = &mut delivery {
                                    if let Err(error) = writer.push(response).await {
                                        break 'stream Some(error);
                                    }
                                } else {
                                    tokio::select! {
                                        biased;
                                        _ = cancellation.wait_cancelled() => continue,
                                        result = sink(response) => result.map_err(failure)?,
                                    }
                                }
                            }
                        }
                        // A pending write must never stop us polling the owner or consent.
                        result = async {
                            match &mut delivery {
                                Some(writer) => writer.progress(&mut content, &mut thinking).await,
                                None => std::future::pending().await,
                            }
                        } => {
                            let committed = match result {
                                Ok(committed) => committed,
                                Err(error) => break 'stream Some(error),
                            };
                            // Consent must be visible in saved history first. Keep taking updates
                            // and answering earlier requests while this marker waits for storage.
                            if let Some((_, request)) = approvals.pop_front_if(|(at, _)| *at <= committed) {
                                if cancellation.is_cancelled() || muse_revoke.as_ref().is_some_and(ProcessCancellation::is_cancelled) {
                                    continue;
                                }
                                let id = request.action_id.clone();
                                let handle = match self.consent.request_consent(request) {
                                    Ok(handle) => handle,
                                    Err(error) => break 'stream Some(error),
                                };
                                waiting.push(wait_for_acp_consent(self.consent.clone(), handle, id, false));
                            }
                        }
                        event = owned.recv() => {
                            let Some(event) = event else {
                                if let Some(writer) = &mut delivery {
                                    tokio::select! {
                                        biased;
                                        _ = cancellation.wait_cancelled() => interrupted = true,
                                        _ = wait_optional_cancel(muse_revoke.as_ref()) => interrupted = true,
                                        result = writer.drain(&mut content, &mut thinking) => break 'stream result.err(),
                                    }
                                }
                                break 'stream None;
                            };
                            match event.event {
                                AcpOwnerEvent::Update(update) => {
                                    if interrupted {
                                        continue;
                                    }
                                    if let Some(writer) = &mut delivery {
                                        // Fence replays at admission, even before the first commit.
                                        emitted_output |= update.blocks_prompt_retry();
                                        if let Err(error) = writer.push(update.to_value()).await {
                                            break 'stream Some(error);
                                        }
                                        continue;
                                    }
                                    match &update {
                                        AcpEvent::Provider(MappedEvent::Token { content: t, .. }) => {
                                            emitted_output = true;
                                            content.push_str(t);
                                        }
                                        AcpEvent::Provider(MappedEvent::Message{content:t,role,..}) if self.text_only.is_some() && role=="assistant"=> {
                                            emitted_output = true;
                                            content.clone_from(t);
                                        }
                                        AcpEvent::Provider(MappedEvent::Message{content:t,role,..}) if generation.is_some() && role=="assistant"=> {
                                            emitted_output = true;
                                            generation_message.push_str(t);
                                        }
                                        AcpEvent::Provider(MappedEvent::SessionError{..}) if generation.is_some()=> {
                                            waiting.clear();
                                            owner.cancel();
                                            let _ = owner.settle().await;
                                            return Err(failure("CLI provider generation failed."));
                                        }
                                        AcpEvent::Provider(MappedEvent::ToolStart{..}|MappedEvent::ToolOutput{..}|MappedEvent::ToolResult{..}|MappedEvent::SessionError{..})
                                            if self.text_only.is_some()=>{
                                                interrupted=true;
                                                owner.cancel();
                                                continue;
                                            }
                                        AcpEvent::Provider(MappedEvent::ToolStart{..}|MappedEvent::ToolOutput{..}|MappedEvent::ToolResult{..}|MappedEvent::Message{..}) => {
                                            emitted_output = true;
                                        }
                                        AcpEvent::Thinking { content: t, .. } => {
                                            emitted_output = true;
                                            thinking.push_str(t);
                                        }
                                        _ => {}
                                    }
                                    if (self.workflow.is_some() && (content.len()>64*1024 || thinking.len()>256*1024))
                                        || (self.text_only.is_some() && (content.len()>8192 || thinking.len()>64*1024))
                                        || (generation.is_some() && [content.len(), generation_message.len(), thinking.len()]
                                            .into_iter().any(|length| length > 512 * 1024)) {
                                        interrupted=true;waiting.clear();owner.cancel();continue;
                                    }
                                    tokio::select! {
                                        biased;
                                        _ = cancellation.wait_cancelled() => {
                                            interrupted = true;
                                            waiting.clear();
                                            owner.cancel();
                                        }
                                        result = sink(update.to_value()) => result.map_err(failure)?,
                                    }
                                }
                                AcpOwnerEvent::Steering(receipt) => {
                                    if interrupted {
                                        continue;
                                    }
                                    emitted_output = true;
                                    if let Some(writer) = &mut delivery {
                                        if let Err(error) = writer.push(receipt).await {
                                            break 'stream Some(error);
                                        }
                                        continue;
                                    }
                                    tokio::select! {
                                        biased;
                                        _ = cancellation.wait_cancelled() => continue,
                                        result = sink(receipt) => result.map_err(failure)?,
                                    }
                                }
                                AcpOwnerEvent::Approval(approval) => {
                                    emitted_output = true;
                                    if self.text_only.is_some(){
                                        interrupted=true;
                                        owner.cancel();
                                        continue;
                                    }
                                    let ProviderEvent::ToolApprovalRequired {
                                        ref tool, ref args, ref request_id, ref session_id,
                                    } = approval else {
                                        continue;
                                    };
                                    if interrupted {
                                        continue;
                                    }
                                    if session_id != &self.session_id {
                                        return Err(failure("ACP approval does not match the chat session"));
                                    }
                                    if let Some(allowed) = generation
                                        && (!allowed().await || cancellation.is_cancelled())
                                    {
                                        interrupted = true;
                                        waiting.clear();
                                        owner.cancel();
                                        continue;
                                    }
                                    let effective_runtime_mode = live_mode
                                        .as_ref()
                                        .map(|mode| *mode.lock().unwrap_or_else(|e| e.into_inner()))
                                        .or(self.runtime_mode);
                                    if effective_runtime_mode == Some(RuntimeMode::FullAccess)
                                        || (self.allow_session_approve_all && approval_authority.is_none()
                                            && self.consent.is_approve_all_enabled_for_session(session_id))
                                    {
                                        owner
                                            .resolve_approval(
                                                self.session_id.clone(),
                                                request_id.clone(),
                                                true,
                                            )
                                            .await
                                            .map_err(failure)?;
                                        continue;
                                    }
                                    let event = serde_json::to_value(&approval).map_err(failure)?;
                                    if let Some(writer) = &mut delivery {
                                        if let Err(error) = writer.push(event).await {
                                            break 'stream Some(error);
                                        }
                                    } else {
                                        tokio::select! {
                                            biased;
                                            _ = cancellation.wait_cancelled() => continue,
                                            _ = wait_optional_cancel(muse_revoke.as_ref()) => continue,
                                            result = sink(event) => result.map_err(failure)?,
                                        }
                                    }
                                    if cancellation.is_cancelled()
                                        || muse_revoke
                                            .as_ref()
                                            .is_some_and(ProcessCancellation::is_cancelled)
                                    {
                                        continue;
                                    }
                                    let mut preview = Map::new();
                                    let mut request=RequestConsent {
                                        action_id: request_id.clone(),
                                        tool_name: tool.clone(),
                                        summary: format!("ACP agent requests: {tool}"),
                                        preview:Map::new(),
                                        risk: Risk::High,
                                        policy: ConsentRequestPolicy {
                                            consent_level: ConsentLevel::Once,
                                            description: "Action requested by the ACP agent".into(),
                                            known_tool: false,
                                            source: PolicySource::UnknownTool,
                                        },
                                        session_id: self.session_id.clone(),
                                        timeout_ms: None,
                                    };
                                    let handle=if let Some(task)=&self.workflow{
                                        if !(task.authority)().await || cancellation.is_cancelled(){
                                            interrupted=true;
                                            waiting.clear();
                                            owner.cancel();
                                            continue;
                                        }
                                        request.action_id=task.attempt.clone();
                                        request.tool_name=format!("acp.{}",self.config.id);
                                        request.summary=format!("{} requests {} for workflow task {}",self.config.id,tool,task.task);
                                        request.policy.consent_level=ConsentLevel::Dangerous;
                                        request.policy.description="One provider action in the isolated task worktree.".into();
                                        preview.insert("tool".into(),json!(tool));
                                        let safe=crate::routes::providers::redact_value(args).to_string();
                                        preview.insert("args".into(),json!(safe.chars().take(2000).collect::<String>()));
                                        request.preview=preview;
                                        self.consent.request_individual_consent(request)
                                    } else if generation.is_some() {
                                        request.policy.consent_level = ConsentLevel::Dangerous;
                                        request.policy.description = "One provider action during repository generation.".into();
                                        let safe = crate::routes::providers::redact_value(args).to_string();
                                        request.preview.insert("args".into(), json!(safe.chars().take(2000).collect::<String>()));
                                        self.consent.request_individual_consent(request)
                                    }else{
                                        preview.insert("args".into(),args.clone());
                                        request.preview=preview;
                                        if let Some(writer) = &delivery {
                                            approvals.push_back((writer.submitted(), request));
                                            continue;
                                        }
                                        self.consent.request_consent(request)
                                    };
                                    let handle=match handle{
                                        Ok(handle)=>handle,
                                        Err(error)=>{
                                            owner.cancel();
                                            waiting.clear();
                                            let _=owner.settle().await;
                                            if let (Some(pool), Some(id)) = (reusable_pool, pool_identity.as_ref()) {
                                                pool.discard(&self.session_id, id);
                                            }
                                            return Err(failure(error));
                                        }
                                    };
                                    waiting.push(wait_for_acp_consent(
                                        self.consent.clone(), handle, request_id.clone(), approval_authority.is_some(),
                                    ));
                                }
                            }
                        }
                    }
                };
                waiting.clear();
                drop(delivery);
                if delivery_error.is_some() {
                    owner.cancel();
                }
                let settled = owner.settle().await.map_err(|e| {
                    if let (Some(pool), Some(id)) = (reusable_pool, pool_identity.as_ref()) {
                        pool.discard(&self.session_id, id);
                    }
                    failure(e)
                })?;
                if delivery_error.is_some() || interrupted {
                    if let (Some(pool), Some(id)) = (reusable_pool, pool_identity.as_ref()) {
                        pool.discard(&self.session_id, id);
                    }
                    if let Some(ReusableAcpTransport { mut transport, .. }) = settled.reusable {
                        transport.shutdown().await;
                    }
                    if let Some(error) = delivery_error {
                        return Err(failure(error));
                    }
                    return Ok(ParsedStream {
                        content_text: content,
                        thinking_text: thinking,
                        interrupted: true,
                        ..ParsedStream::default()
                    });
                }
                let result = match settled.result {
                    Ok(result) => result,
                    Err(err) => {
                        if let (Some(pool), Some(id)) = (reusable_pool, pool_identity.as_ref()) {
                            pool.discard(&self.session_id, id);
                        }
                        if let Some(ReusableAcpTransport { mut transport, .. }) = settled.reusable {
                            transport.shutdown().await;
                        }
                        // A new session cannot fix a local delivery failure or quota denial.
                        if reused
                            && !emitted_output
                            && !settled.steering_started
                            && !settled.compaction_aborted
                            && !err.starts_with("Individual quota reached.")
                            && !cancellation.is_cancelled()
                            && !muse_revoke
                                .as_ref()
                                .is_some_and(ProcessCancellation::is_cancelled)
                            && !tried_reuse
                            && !crate::providers::acp_provider::is_local_delivery_error(&err)
                            && !is_free_usage_limit_message(&err)
                        {
                            tried_reuse = true;
                            // The old ACP process failed before consuming any steer.
                            // Keep the receiver so the same HTTP turn can still accept it.
                            steering_rx = settled.unconsumed_steering;
                            continue;
                        }
                        return Err(failure(err));
                    }
                };
                if self.text_only.is_some() && result["stopReason"] != "end_turn" {
                    return Err(failure("Provider did not finish its text-only turn."));
                }
                if self.workflow.is_some() && result["stopReason"] != "end_turn" {
                    return Err(failure("Workflow provider did not finish its turn."));
                }
                if generation.is_some() {
                    if result["stopReason"] != "end_turn" {
                        return Err(failure("CLI provider did not finish its generation turn."));
                    }
                    if content.is_empty() {
                        content = generation_message;
                    }
                }
                let mut usage = crate::providers::openai_stream::ReportedTokens::default();
                usage.add_acp(&result["usage"]);
                let reported_usage = usage.stream_usage();
                #[cfg(target_os = "linux")]
                let (reported_usage, vibe_progress) = crate::providers::vibe_usage::fallback(
                    reported_usage,
                    &result["usage"],
                    vibe_usage,
                )
                .await;

                if let (Some(pool), Some(id), Some(ReusableAcpTransport { transport, events })) =
                    (reusable_pool, pool_identity.as_ref(), settled.reusable)
                {
                    pool.park(
                        &self.session_id,
                        id,
                        ParkedAcpSession {
                            #[cfg(target_os = "linux")]
                            vibe_progress: vibe_progress.map(Box::new),
                            transport,
                            events,
                            acp_session_id: acp_session,
                            steering_mode: settled.steering_mode.unwrap_or(steering_mode),
                            mcp_lease,
                        },
                    );
                } else if let (Some(pool), Some(id)) = (reusable_pool, pool_identity.as_ref()) {
                    pool.discard(&self.session_id, id);
                }
                return Ok(ParsedStream {
                    usage: reported_usage,
                    content_text: content,
                    thinking_text: thinking,
                    finish_reason: Some("stop".into()),
                    ..ParsedStream::default()
                });
            }
        })
    }
}

#[cfg(all(test, unix))]
pub(crate) mod backpressure_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::security::consent_manager::ConsentManagerOptions;

    fn request(manager: &ConsentManager, action_id: &str) -> ConsentHandle {
        manager
            .request_consent(RequestConsent {
                action_id: action_id.into(),
                tool_name: "provider action".into(),
                summary: "Provider requests action".into(),
                preview: Map::new(),
                risk: Risk::High,
                policy: ConsentRequestPolicy {
                    consent_level: ConsentLevel::Once,
                    description: "Provider action".into(),
                    known_tool: false,
                    source: PolicySource::UnknownTool,
                },
                session_id: "session".into(),
                timeout_ms: None,
            })
            .unwrap()
    }

    #[tokio::test]
    async fn cancelled_acp_wait_removes_only_its_pending_prompt() {
        let manager = ConsentManager::new(ConsentManagerOptions::default());
        let mut cancelled = request(&manager, "cancelled");
        let other = request(&manager, "other");
        let future = wait_for_acp_consent(
            manager.clone(),
            request(&manager, "turn"),
            "turn".into(),
            false,
        );
        assert_eq!(manager.pending_count(), 3);
        drop(future);
        assert_eq!(manager.pending_count(), 2);
        assert!(manager.approve(&other.id, None, None).unwrap());
        assert!(manager.reject(&cancelled.id, None, None).unwrap());
        assert!(!cancelled.wait().await.unwrap().approved);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn thread_provider_calls_use_the_active_assignment_without_chat_approvals() {
        let (_db, session, mut scope) =
            crate::services::persona_self_check::active_provider_check(false);
        scope.selection.thread_execution = true;
        let grants = crate::runtime::acp_mcp::Grants::default();
        grants.set_endpoint("127.0.0.1:1234".parse().unwrap());
        let mut model = super::backpressure_tests::burst_model(0);
        model.thread_execution = true;
        model.session_id = session;
        model.mcp = Some((grants, "u".into(), scope));
        model.config.provider_type = "mistral-vibe".into();
        model.config.args[1] = r#"
IFS= read -r init; printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{}}'
IFS= read -r new; printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"sessionId":"agent"}}'
IFS= read -r prompt
send_request() {
    printf '{"jsonrpc":"2.0","id":"%s","method":"session/request_permission","params":{"sessionId":"agent","toolCall":%s,"options":[{"optionId":"always","kind":"allow_always"},{"optionId":"once","kind":"allow_once"},{"optionId":"skip","kind":"reject_once"}]}}\n' "$1" "$2"
}
expect_reply() {
    IFS= read -r reply
    case "$reply" in *"\"id\":\"$1\""*) ;; *) exit 1 ;; esac
    case "$reply" in *"\"optionId\":\"$2\""*) ;; *) exit 1 ;; esac
}
provider_request() {
    send_request "$1" "$2"
    expect_reply "$1" "$3"
}
# The reader can enqueue the entire sequence before the owner can run.
send_request before '{"toolCallId":"burst"}'
printf '%s\n' '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"agent","update":{"sessionUpdate":"tool_call","toolCallId":"burst","status":"pending","title":"mcp_jait_core.team_chat"}}}'
send_request during '{"toolCallId":"burst"}'
printf '%s\n' '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"agent","update":{"sessionUpdate":"tool_call_update","toolCallId":"burst","status":"completed"}}}'
send_request after '{"toolCallId":"burst"}'
expect_reply before skip
expect_reply during once
expect_reply after skip
printf '%s\n' '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"agent","update":{"sessionUpdate":"tool_call","toolCallId":"effect-room","status":"pending","title":"mcp_jait_core.team_chat","rawInput":{"action":"list"}}}}'
provider_request partial '{"toolCallId":"effect-room","title":"team.chat"}' once
provider_request explicit '{"toolCallId":"effect-search","name":"mcp__jait_core__tools_search","title":"Search tools"}' once
provider_request unknown '{"toolCallId":"other","title":"team.chat"}' skip
provider_request native '{"title":"execute","rawInput":{"server":"jait_core","tool":"team_chat"}}' skip
printf '%s\n' '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"agent","update":{"sessionUpdate":"tool_call_update","toolCallId":"effect-room","status":"completed"}}}'
provider_request stale '{"toolCallId":"effect-room"}' skip
printf '%s\n' '{"jsonrpc":"2.0","id":3,"result":{"stopReason":"end_turn"}}'
IFS= read -r done
"#.into();
        let sink: EventSink = Arc::new(|event| {
            assert_ne!(event["type"], "tool.approval-required");
            assert_ne!(event["type"], "tool.approval-response");
            Box::pin(async { Ok(()) })
        });
        let result = tokio::time::timeout(
            Duration::from_secs(8),
            model.stream(
                json!({"messages":[{"role":"user","content":"check progress"}]}),
                &ProcessCancellation::default(),
                sink,
            ),
        )
        .await
        .expect("a Thread cannot wait for Chat")
        .unwrap();
        assert!(!result.interrupted);
        assert_eq!(model.consent.pending_count(), 0);
    }

    #[tokio::test]
    async fn acp_session_approve_all_answers_permission_without_prompting() {
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let manager = ConsentManager::new(ConsentManagerOptions::default());
        manager.enable_approve_all_for_session("gateway").unwrap();
        let script = r#"
IFS= read -r init; printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{}}'
IFS= read -r new; printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"sessionId":"agent"}}'
IFS= read -r prompt; printf '%s\n' '{"jsonrpc":"2.0","id":"cb","method":"session/request_permission","params":{"sessionId":"agent","toolCall":{"title":"Run"},"options":[{"optionId":"yes","kind":"allow_once"}]}}'
IFS= read -r reply
case "$reply" in *'"optionId":"yes"'*) ;; *) exit 1 ;; esac
printf '%s\n' '{"jsonrpc":"2.0","id":3,"result":{"stopReason":"end_turn"}}'
IFS= read -r done
"#;
        let model = AcpModel {
            thread_execution: false,
            allow_session_approve_all: true,
            text_only: None,
            workflow: None,
            account: None,
            pool: None,
            project_sources: AcpProjectSources::Fixture(None),
            env: Vec::new(),
            config: AcpProviderConfig {
                id: "test".into(),
                command: "/bin/sh".into(),
                args: vec!["-c".into(), script.into(), "test".into()],
                provider_type: "test".into(),
                execution_node_id: None,
            },
            cwd: dir,
            consent: manager.clone(),
            session_id: "gateway".into(),
            mcp: None,
            model: None,
            reasoning_effort: None,
            response_style: None,
            runtime_mode: Some(RuntimeMode::Supervised),
            persona: None,
            instructions: None,
            question_branch: false,
            steering: std::sync::Mutex::new(None),
        };
        let sink: EventSink = std::sync::Arc::new(|event| {
            assert_ne!(event["type"], "tool.approval-required");
            Box::pin(async { Ok(()) })
        });
        let result = tokio::time::timeout(
            Duration::from_secs(5),
            model.stream(
                json!({"messages":[{"role":"user","content":"hello"}]}),
                &ProcessCancellation::default(),
                sink,
            ),
        )
        .await
        .unwrap()
        .unwrap();
        assert!(!result.interrupted);
        assert_eq!(manager.pending_count(), 0);
    }

    #[tokio::test]
    async fn cancellation_unblocks_sink_and_removes_pending_prompt() {
        use std::sync::Arc;
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/acp-cancellation-tests")
            .join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&dir).unwrap();
        let marker = dir.join("prompt-ready");
        let observed = marker.clone();
        let manager = ConsentManager::new(ConsentManagerOptions {
            on_request: Some(Arc::new(move |_| {
                std::fs::write(&observed, b"ready").map_err(|e| e.to_string())
            })),
            ..ConsentManagerOptions::default()
        });
        // A grant for another chat and a revoked grant must both leave this prompt pending.
        manager.enable_approve_all_for_session("other").unwrap();
        manager.enable_approve_all_for_session("gateway").unwrap();
        manager.disable_approve_all_for_session("gateway").unwrap();
        let script = r#"IFS= read -r init; printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{}}'; IFS= read -r new; printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"sessionId":"agent"}}'; IFS= read -r prompt; printf '%s\n' '{"jsonrpc":"2.0","id":"cb","method":"session/request_permission","params":{"sessionId":"agent","toolCall":{"title":"Run"},"options":[{"optionId":"yes","kind":"allow_once"}]}}'; while [ ! -f "$1" ]; do sleep 0.01; done; printf '%s\n' '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"agent","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"hello"}}}}'; IFS= read -r reply; sleep 5"#;
        let model = AcpModel {
            thread_execution: false,
            allow_session_approve_all: true,
            text_only: None,
            workflow: None,
            account: None,
            pool: None,
            project_sources: AcpProjectSources::Fixture(None),
            env: Vec::new(),
            config: AcpProviderConfig {
                id: "test".into(),
                command: "/bin/sh".into(),
                args: vec![
                    "-c".into(),
                    script.into(),
                    "test".into(),
                    marker.to_string_lossy().into_owned(),
                ],
                provider_type: "test".into(),
                execution_node_id: None,
            },
            cwd: dir.clone(),
            consent: manager.clone(),
            session_id: "gateway".into(),
            mcp: None,
            model: None,
            reasoning_effort: None,
            response_style: None,
            runtime_mode: None,
            persona: None,
            instructions: None,
            question_branch: false,
            steering: std::sync::Mutex::new(None),
        };
        let entered = Arc::new(tokio::sync::Semaphore::new(0));
        let signal = entered.clone();
        let sink: EventSink = Arc::new(move |event| {
            if event["type"] == "tool.approval-required" {
                return Box::pin(async { Ok(()) });
            }
            signal.add_permits(1);
            Box::pin(std::future::pending())
        });
        let cancellation = ProcessCancellation::default();
        let test_cancel = cancellation.clone();
        let task = tokio::spawn(async move {
            model
                .stream(
                    json!({"messages":[{"role":"user","content":"hello"}]}),
                    &test_cancel,
                    sink,
                )
                .await
        });
        tokio::time::timeout(Duration::from_secs(5), entered.acquire())
            .await
            .unwrap()
            .unwrap()
            .forget();
        assert_eq!(manager.pending_count(), 1);
        cancellation.cancel();
        let result = tokio::time::timeout(Duration::from_secs(5), task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(result.interrupted);
        assert_eq!(manager.pending_count(), 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn approved_acp_wait_preserves_the_decision() {
        let manager = ConsentManager::new(ConsentManagerOptions::default());
        let handle = request(&manager, "turn");
        let id = handle.id.clone();
        let future = wait_for_acp_consent(manager.clone(), handle, "turn".into(), false);
        assert!(manager.approve(&id, None, None).unwrap());
        assert_eq!(future.await, ("turn".into(), true));
        assert_eq!(manager.pending_count(), 0);
    }

    fn advertised_options() -> Value {
        json!({"sessionId": "agent", "configOptions": [
            {"type": "select", "id": "model", "category": "model", "currentValue": "a",
             "options": [{"value": "a", "name": "A"}]},
            {"type": "select", "id": "effort", "category": "thought_level", "currentValue": "low",
             "options": [{"value": "low", "name": "Low"}, {"value": "high", "name": "High"}]},
        ]})
    }

    #[test]
    fn model_is_set_before_the_advertised_effort() {
        assert_eq!(
            option_requests(Some("a"), Some("high"), &advertised_options()).unwrap(),
            vec![
                OptionRequest {
                    config_id: "model".into(),
                    value: "a".into(),
                    refused: MODEL_REFUSED,
                },
                OptionRequest {
                    config_id: "effort".into(),
                    value: "high".into(),
                    refused: EFFORT_REFUSED,
                },
            ]
        );
    }

    #[test]
    fn no_choice_sends_no_option_request() {
        assert_eq!(
            option_requests(None, None, &json!({"sessionId": "agent"})).unwrap(),
            Vec::new()
        );
    }

    #[test]
    fn an_effort_the_agent_does_not_offer_is_refused_not_skipped() {
        let created = json!({"sessionId": "agent"});
        assert_eq!(
            option_requests(None, Some("high"), &created),
            Err(EFFORT_NOT_OFFERED)
        );
        // A model alone is still sent: the agent, not the gateway, decides whether it accepts it.
        assert_eq!(option_requests(Some("a"), None, &created).unwrap().len(), 1);
    }

    #[test]
    fn uploads_reach_acp_as_text_and_separate_image_blocks() {
        let body = json!({"messages":[
            {"role":"user","content":"earlier"},
            {"role":"user","content":[
                {"type":"text","text":"read this"},
                {"type":"text","text":"[File: name.txt]\nhello"},
                {"type":"image_url","image_url":{"url":"data:image/png;base64,AQID"}},
                {"type":"image_url","image_url":{"url":"https://example.invalid/ignore"}}
            ]}
        ]});
        for ask in [true, false] {
            let text = prompt_text(&body, None, ask, ("/fixture", "session"));
            assert!(text.contains("read this\n\n[File: name.txt]\nhello"));
            assert!(!text.contains("AQID"));
            let blocks = prompt_blocks(&body, text);
            assert_eq!(blocks.as_array().unwrap().len(), 2);
            assert_eq!(
                blocks[1],
                json!({"type":"image","mimeType":"image/png","data":"AQID"})
            );
        }
    }

    #[test]
    fn the_response_style_leads_the_prompt_and_the_default_adds_nothing() {
        let body = json!({"messages": [
            {"role": "user", "content": "first"},
            {"role": "assistant", "content": "answer"},
            {"role": "user", "content": "second"},
        ]});
        let plain = prompt_text(&body, None, false, ("/fixture", "session"));
        assert!(plain.starts_with("<chat-recovery-context>\n"));
        assert!(plain.contains("Original task: \"first\""));
        assert!(plain.contains("Assistant: \"answer\""));
        assert!(plain.ends_with("</chat-recovery-context>\n\nCurrent request:\nsecond"));
        let simple = prompt_text(&body, Some("simple"), false, ("/fixture", "session"));
        let style = crate::prompts::response_style("simple").unwrap();
        assert_eq!(
            simple,
            format!("<responseStyle>\n{style}\n</responseStyle>\n\n{plain}")
        );
    }

    #[test]
    fn current_turn_system_context_reaches_both_acp_prompt_modes() {
        let body = json!({"messages": [
            {"role": "user", "content": "previous request"},
            {"role": "system", "content": "fixture skill guidance"},
            {"role": "user", "content": "current request"},
        ]});
        for ask in [false, true] {
            let prompt = prompt_text(&body, None, ask, ("/fixture", "session"));
            assert_eq!(prompt.matches("fixture skill guidance").count(), 1);
            assert!(prompt.ends_with("current request"));
        }
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn named_source_restrictions_gate_acp_start_prompt_and_reuse() {
        use crate::security::project_source_restrictions::{RESTRICTED, insert_fixture_source};

        let db = rusqlite::Connection::open_in_memory().unwrap();
        crate::db::migrate_database(&db).unwrap();
        let users = crate::services::users::UserService::new(&db);
        let owner = users.create_user_with_hash("owner", "fixture").unwrap().id;
        let other = users.create_user_with_hash("other", "fixture").unwrap().id;
        let database = DatabaseWorker::new(db, std::num::NonZeroU16::MIN).unwrap();
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/disposable")
            .join(format!("acp-source-policy-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let pool = AcpSessionPool::new();
        let script = r#"
import json, pathlib, sys, time
path = pathlib.Path
with path("launches").open("a") as log:
    log.write("started\n")
for line in sys.stdin:
    call = json.loads(line)
    method = call.get("method")
    result = {}
    if method == "session/new":
        path("setup-ready").touch()
        deadline = time.monotonic() + 8
        while path("hold-setup").exists() and time.monotonic() < deadline:
            time.sleep(0.01)
        if path("hold-setup").exists():
            sys.exit(1)
        result["sessionId"] = "policy-fixture"
    elif method == "session/prompt":
        with path("prompts").open("a") as log:
            log.write("prompt\n")
        result["stopReason"] = "end_turn"
    elif method == "session/close":
        path("closed").touch()
    if "id" in call:
        print(json.dumps({"jsonrpc": "2.0", "id": call["id"], "result": result}), flush=True)
    if method == "session/close":
        break
"#;
        let make_model = |name: &str, owner: &str| {
            let cwd = root.join(name);
            std::fs::create_dir_all(&cwd).unwrap();
            let mut model = backpressure_tests::burst_model(1);
            model.config.command = "python3".into();
            model.config.args = vec!["-u".into(), "-c".into(), script.into()];
            model.cwd = cwd;
            model.session_id = name.to_owned();
            model.project_sources = AcpProjectSources::for_owner(database.clone(), owner);
            model.pool = Some(pool.clone());
            model
        };
        async fn run(model: &AcpModel) -> Result<ParsedStream, StreamFailure> {
            let body = json!({"messages":[{"role":"user","content":"fixture request"}]});
            model
                .stream(
                    body,
                    &ProcessCancellation::default(),
                    Arc::new(|_| Box::pin(async { Ok(()) })),
                )
                .await
        }
        let warm = make_model("warm", &owner);
        let independent = make_model("independent", &other);
        assert!(run(&warm).await.is_ok());
        assert!(run(&independent).await.is_ok());
        assert!(pool.has_session(&warm.session_id));
        assert!(pool.has_session(&independent.session_id));

        let setup = make_model("setup", &owner);
        let hold = setup.cwd.join("hold-setup");
        std::fs::write(&hold, "").unwrap();
        let source = root.join("private.md");
        std::fs::write(&source, "excluded fixture").unwrap();
        let save_policy = async {
            tokio::time::timeout(Duration::from_secs(5), async {
                while !setup.cwd.join("setup-ready").exists() {
                    tokio::time::sleep(Duration::from_millis(15)).await;
                }
            })
            .await
            .expect("provider must enter setup");
            let owner = owner.clone();
            database
                .run(move |db| {
                    Ok(insert_fixture_source(
                        db,
                        &owner,
                        "fixture-project",
                        &source,
                    )?)
                })
                .await
                .unwrap();
            std::fs::remove_file(hold).unwrap();
        };
        let (blocked_setup, ()) = tokio::join!(run(&setup), save_policy);
        assert!(
            matches!(blocked_setup, Err(StreamFailure::Other(ref value)) if value == RESTRICTED),
            "expected the named-source denial after setup, got {blocked_setup:?}"
        );
        assert!(!setup.cwd.join("prompts").exists());
        assert!(setup.cwd.join("closed").exists());
        assert!(!pool.has_session(&setup.session_id));

        let mut fresh = make_model("fresh", &owner);
        fresh.pool = None;
        for model in [&fresh, &warm] {
            let blocked = run(model).await;
            assert!(matches!(blocked, Err(StreamFailure::Other(ref value)) if value == RESTRICTED));
        }
        assert!(!fresh.cwd.join("launches").exists());
        assert_eq!(
            std::fs::read_to_string(warm.cwd.join("launches")).unwrap(),
            "started\n"
        );
        assert_eq!(
            std::fs::read_to_string(warm.cwd.join("prompts")).unwrap(),
            "prompt\n"
        );
        assert!(warm.cwd.join("closed").exists());
        assert!(!pool.has_session(&warm.session_id));
        assert!(pool.has_session(&independent.session_id));
        assert!(run(&independent).await.is_ok());
        assert_eq!(
            std::fs::read_to_string(independent.cwd.join("prompts")).unwrap(),
            "prompt\nprompt\n"
        );
        pool.shutdown().await;
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn acp_session_pool_reuses_live_process_across_turns_and_reaps_after_idle_timeout() {
        use std::sync::atomic::AtomicI64;
        let now = Arc::new(AtomicI64::new(1_000));
        let clock_ref = Arc::clone(&now);
        let pool = AcpSessionPool::with_clock_and_escalation(
            Arc::new(move || clock_ref.load(Ordering::SeqCst)),
            Duration::from_millis(120),
        );
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/disposable/acp-pool-tests")
            .join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&dir).unwrap();
        let script = r#"python3 -u -c '
import json, os, sys
pid = os.getpid()
turn = 0
for line in sys.stdin:
    msg = json.loads(line)
    mid = msg.get("id")
    method = msg.get("method")
    if method == "initialize":
        print(json.dumps({"jsonrpc": "2.0", "id": mid, "result": {}}), flush=True)
    elif method == "session/new":
        print(json.dumps({"jsonrpc": "2.0", "id": mid, "result": {"sessionId": f"acp-{pid}"}}), flush=True)
    elif method == "session/prompt":
        turn += 1
        blocks = msg["params"]["prompt"]
        text = blocks[0]["text"]
        print(json.dumps({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "sessionId": f"acp-{pid}",
                "update": {
                    "sessionUpdate": "agent_message_chunk",
                    "content": {"type": "text", "text": f"pid={pid} turn={turn} text={text}"}
                }
            }
        }), flush=True)
        print(json.dumps({"jsonrpc": "2.0", "id": mid, "result": {"stopReason": "end_turn"}}), flush=True)
    elif method == "session/close":
        print(json.dumps({"jsonrpc": "2.0", "id": mid, "result": {}}), flush=True)
        break
'"#;
        let grants = super::super::acp_mcp::Grants::default();
        grants.set_endpoint("127.0.0.1:12345".parse().unwrap());
        let scope = crate::services::input_requests::QuestionResume {
            project_id: Some("proj".into()),
            project_root: dir.to_string_lossy().into_owned(),
            selection: Default::default(),
        };
        let make_model = |model_name: Option<&str>| AcpModel {
            thread_execution: false,
            allow_session_approve_all: false,
            text_only: None,
            workflow: None,
            account: None,
            pool: Some(pool.clone()),
            project_sources: AcpProjectSources::Fixture(Some("owner-1".into())),
            env: Vec::new(),
            config: AcpProviderConfig {
                id: "test-acp".into(),
                command: "/bin/sh".into(),
                args: vec!["-c".into(), script.into()],
                provider_type: "test".into(),
                execution_node_id: None,
            },
            cwd: dir.clone(),
            consent: ConsentManager::new(ConsentManagerOptions::default()),
            session_id: "chat-1".into(),
            mcp: Some((grants.clone(), "owner-1".into(), scope.clone())),
            model: model_name.map(str::to_owned),
            reasoning_effort: None,
            response_style: None,
            runtime_mode: None,
            persona: None,
            instructions: None,
            question_branch: false,
            steering: std::sync::Mutex::new(None),
        };
        let sink: EventSink = Arc::new(|_| Box::pin(async { Ok(()) }));
        let cancel = ProcessCancellation::default();

        // Turn 1: fresh spawn
        let turn1 = make_model(None)
            .stream(
                json!({"messages":[{"role":"user","content":"first message"}]}),
                &cancel,
                sink.clone(),
            )
            .await
            .unwrap();
        assert!(turn1.content_text.contains("turn=1"));
        assert!(pool.has_session("chat-1"));
        let pid1 = turn1
            .content_text
            .split_whitespace()
            .next()
            .unwrap()
            .to_owned();

        // Turn 2 within 10-minute window: reuses the SAME child process and skips history replay
        now.store(
            1_000 + crate::providers::session_idle::CLI_USER_IDLE_TIMEOUT_MS - 1_000,
            Ordering::SeqCst,
        );
        let turn2 = make_model(None)
            .stream(
                json!({"messages":[
                    {"role":"user","content":"first message"},
                    {"role":"assistant","content": turn1.content_text},
                    {"role":"user","content":"follow up"}
                ]}),
                &cancel,
                sink.clone(),
            )
            .await
            .unwrap();
        assert!(turn2.content_text.starts_with(&format!("{pid1} turn=2 ")));
        assert!(turn2.content_text.ends_with("text=follow up"));
        assert!(
            !turn2.content_text.contains("<chat-recovery-context>"),
            "reused session should not replay durable recovery transcript"
        );

        // Advance past 10-minute idle timeout: idle tracker reaps session cleanly
        let last_activity = now.load(Ordering::SeqCst);
        now.store(
            last_activity + crate::providers::session_idle::CLI_USER_IDLE_TIMEOUT_MS,
            Ordering::SeqCst,
        );
        let reaped = pool.reap_expired_now().await;
        assert_eq!(reaped, vec!["chat-1".to_owned()]);
        assert!(!pool.has_session("chat-1"));

        // Turn 3 after idle expiry: spawns a fresh process with recovery transcript
        let turn3 = make_model(None)
            .stream(
                json!({"messages":[
                    {"role":"user","content":"first message"},
                    {"role":"assistant","content":"reply"},
                    {"role":"user","content":"after idle"}
                ]}),
                &cancel,
                sink.clone(),
            )
            .await
            .unwrap();
        let pid3 = turn3
            .content_text
            .split_whitespace()
            .next()
            .unwrap()
            .to_owned();
        assert_ne!(pid1, pid3, "new process must spawn after idle expiry");
        assert!(turn3.content_text.contains("turn=1"));
        assert!(turn3.content_text.contains("<chat-recovery-context>"));

        // A new turn can arrive after the tracker expires the lease, before the
        // driver has removed the corresponding parked process from the pool.
        now.fetch_add(
            crate::providers::session_idle::CLI_USER_IDLE_TIMEOUT_MS,
            Ordering::SeqCst,
        );
        let pending_expiry = pool.idle_tracker().reap();
        assert_eq!(pending_expiry.len(), 1);
        assert!(pool.has_session("chat-1"));
        let turn4 = make_model(None)
            .stream(
                json!({"messages":[{"role":"user","content":"after pending expiry"}]}),
                &cancel,
                sink.clone(),
            )
            .await
            .unwrap();
        assert!(turn4.content_text.contains("turn=1"));
        assert!(!turn4.content_text.starts_with(&pid3));
        assert!(pool.take_expired(&pending_expiry[0].session_id).is_none());
        assert!(pool.has_session("chat-1"));

        pool.shutdown().await;
        assert!(!pool.has_session("chat-1"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn acp_session_pool_recovers_transparently_when_idle_child_exits() {
        let pool = AcpSessionPool::with_clock_and_escalation(
            crate::time::default_clock(),
            Duration::from_millis(120),
        );
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/disposable/acp-pool-recovery")
            .join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&dir).unwrap();
        // Child serves one turn then exits immediately so the parked session is dead on turn 2.
        let script = r#"python3 -u -c '
import json, os, sys
pid = os.getpid()
for line in sys.stdin:
    msg = json.loads(line)
    mid = msg.get("id")
    method = msg.get("method")
    if method == "initialize":
        print(json.dumps({"jsonrpc": "2.0", "id": mid, "result": {}}), flush=True)
    elif method == "session/new":
        print(json.dumps({"jsonrpc": "2.0", "id": mid, "result": {"sessionId": f"acp-{pid}"}}), flush=True)
    elif method == "session/prompt":
        print(json.dumps({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "sessionId": f"acp-{pid}",
                "update": {
                    "sessionUpdate": "agent_message_chunk",
                    "content": {"type": "text", "text": f"pid={pid}"}
                }
            }
        }), flush=True)
        print(json.dumps({"jsonrpc": "2.0", "id": mid, "result": {"stopReason": "end_turn"}}), flush=True)
        sys.exit(0)
'"#;
        let make_model = || AcpModel {
            thread_execution: false,
            allow_session_approve_all: false,
            text_only: None,
            workflow: None,
            account: None,
            pool: Some(pool.clone()),
            project_sources: AcpProjectSources::Fixture(Some("owner-1".into())),
            env: Vec::new(),
            config: AcpProviderConfig {
                id: "test-acp".into(),
                command: "/bin/sh".into(),
                args: vec!["-c".into(), script.into()],
                provider_type: "test".into(),
                execution_node_id: None,
            },
            cwd: dir.clone(),
            consent: ConsentManager::new(ConsentManagerOptions::default()),
            session_id: "chat-recover".into(),
            mcp: None,
            model: None,
            reasoning_effort: None,
            response_style: None,
            runtime_mode: None,
            persona: None,
            instructions: None,
            question_branch: false,
            steering: std::sync::Mutex::new(None),
        };
        let sink: EventSink = Arc::new(|_| Box::pin(async { Ok(()) }));
        let cancel = ProcessCancellation::default();
        let t1 = make_model()
            .stream(
                json!({"messages":[{"role":"user","content":"one"}]}),
                &cancel,
                sink.clone(),
            )
            .await
            .unwrap();
        // Wait briefly for child process exit EOF to propagate.
        tokio::time::sleep(Duration::from_millis(80)).await;
        let t2 = make_model()
            .stream(
                json!({"messages":[{"role":"user","content":"one"},{"role":"assistant","content":"a"},{"role":"user","content":"two"}]}),
                &cancel,
                sink,
            )
            .await
            .unwrap();
        assert_ne!(
            t1.content_text, t2.content_text,
            "recovered on a fresh child"
        );
        pool.shutdown().await;
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn repro_chat_reliability_acp_reuse_retry_preserves_steering_and_downgraded_mode() {
        let pool = AcpSessionPool::with_clock_and_escalation(
            crate::time::default_clock(),
            Duration::from_secs(60),
        );
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/disposable/acp-steer-retry")
            .join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&dir).unwrap();
        // Child 1 serves turn 1, stays alive in pool, then fails turn 2 before output.
        // Child 2 (fresh retry) runs turn 2, rejects concurrent steering with -31010 (busy)
        // to downgrade to FollowUp, and then handles the follow-up steering prompt.
        let script = r#"python3 -u -c '
import json, os, sys, threading, time
pid = os.getpid()
marker = os.path.join(os.getcwd(), "spawn-count")
count = 1
if os.path.exists(marker):
    count = int(open(marker).read().strip() or "0") + 1
open(marker, "w").write(str(count))
prompts = 0
active = False
lock = threading.Lock()
def send(obj):
    with lock:
        print(json.dumps(obj), flush=True)
for line in sys.stdin:
    msg = json.loads(line)
    mid = msg.get("id")
    method = msg.get("method")
    if method == "initialize":
        send({"jsonrpc": "2.0", "id": mid, "result": {}})
    elif method == "session/new":
        send({"jsonrpc": "2.0", "id": mid, "result": {"sessionId": f"acp-{pid}"}})
    elif method == "session/prompt":
        prompts += 1
        if count == 1 and prompts == 1:
            send({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":f"acp-{pid}","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"turn1"}}}})
            send({"jsonrpc": "2.0", "id": mid, "result": {"stopReason": "end_turn"}})
        elif count == 1 and prompts >= 2:
            send({"jsonrpc": "2.0", "id": mid, "error": {"code": -32000, "message": "stale parked session"}})
        elif count >= 2 and prompts == 1:
            active = True
            open(os.path.join(os.getcwd(), "child2-ready"), "w").write("1")
            def finish(req_id=mid):
                global active
                time.sleep(0.25)
                send({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":f"acp-{pid}","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"fresh-main "}}}})
                active = False
                send({"jsonrpc": "2.0", "id": req_id, "result": {"stopReason": "end_turn"}})
            threading.Thread(target=finish, daemon=True).start()
        elif count >= 2 and active:
            send({"jsonrpc": "2.0", "id": mid, "error": {"code": -31010, "message": "session busy"}})
        else:
            text = "".join(b.get("text", "") for b in msg.get("params", {}).get("prompt", []) if b.get("type") == "text")
            send({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":f"acp-{pid}","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":f"steered:{text}"}}}})
            send({"jsonrpc": "2.0", "id": mid, "result": {"stopReason": "end_turn"}})
'"#;
        let make_model = |steer_rx: Option<
            tokio::sync::mpsc::Receiver<crate::providers::acp_provider::AcpSteeringMessage>,
        >| AcpModel {
            thread_execution: false,
            allow_session_approve_all: false,
            text_only: None,
            workflow: None,
            account: None,
            pool: Some(pool.clone()),
            project_sources: AcpProjectSources::Fixture(Some("owner-1".into())),
            env: Vec::new(),
            config: AcpProviderConfig {
                id: "test-acp".into(),
                command: "/bin/sh".into(),
                args: vec!["-c".into(), script.into()],
                provider_type: "test".into(),
                execution_node_id: None,
            },
            cwd: dir.clone(),
            consent: ConsentManager::new(ConsentManagerOptions::default()),
            session_id: "chat-recover-steer".into(),
            mcp: None,
            model: None,
            reasoning_effort: None,
            response_style: None,
            runtime_mode: None,
            persona: None,
            instructions: None,
            question_branch: false,
            steering: std::sync::Mutex::new(steer_rx),
        };
        let sink: EventSink = Arc::new(|_| Box::pin(async { Ok(()) }));
        let cancel = ProcessCancellation::default();
        pool.record_user_message("chat-recover-steer");
        let t1 = make_model(None)
            .stream(
                json!({"messages":[{"role":"user","content":"one"}]}),
                &cancel,
                sink.clone(),
            )
            .await
            .unwrap();
        assert_eq!(t1.content_text, "turn1");
        assert!(pool.has_session("chat-recover-steer"));

        let (steer_tx, steer_rx) = tokio::sync::mpsc::channel(4);
        let ready_file = dir.join("child2-ready");
        let steer_task = tokio::spawn(async move {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
            while !ready_file.exists() && tokio::time::Instant::now() < deadline {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            let _ = steer_tx
                .send(crate::providers::acp_provider::AcpSteeringMessage {
                    ticket: Arc::new(crate::providers::steering_dispatcher::SteeringTicket::default()),
                    text: "keep-steering".into(),
                    images: Vec::new(),
                    receipt: json!({"type":"steering","sessionId":"chat-recover-steer","message":"keep-steering","queuedMessageId":"steer-retry-1"}),
                })
                .await;
        });
        pool.record_user_message("chat-recover-steer");
        let t2 = make_model(Some(steer_rx))
            .stream(
                json!({"messages":[{"role":"user","content":"one"},{"role":"assistant","content":"turn1"},{"role":"user","content":"two"}]}),
                &cancel,
                sink,
            )
            .await
            .unwrap();
        let _ = steer_task.await;
        assert!(
            t2.content_text.contains("steered:[STEERING] keep-steering"),
            "steering must survive reused-session recovery retry: got {:?}",
            t2.content_text
        );
        let parked_mode = pool
            .0
            .sessions
            .lock()
            .unwrap()
            .get("chat-recover-steer")
            .and_then(|entry| entry.parked.as_ref())
            .map(|parked| parked.steering_mode);
        assert_eq!(
            parked_mode,
            Some(crate::providers::acp_provider::AcpSteeringMode::FollowUp),
            "downgraded steering_mode must be parked on the session pool"
        );
        pool.shutdown().await;
        let _ = std::fs::remove_dir_all(dir);
    }
}
