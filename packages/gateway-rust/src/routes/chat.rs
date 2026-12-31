//! Explicitly mounted candidate chat HTTP/SSE adapter. It shares authenticated
//! session admission and native persistence; it does not activate a provider.
#[path = "chat_actions.rs"]
pub(crate) mod actions;
#[path = "chat_loop_dispatch.rs"]
pub(crate) mod loops;
#[path = "chat_persona.rs"]
pub(crate) mod persona;
#[path = "chat_question_dispatch.rs"]
pub(crate) mod question_dispatch;
#[path = "chat_runtime.rs"]
mod runtime_state;
#[path = "chat_supervision.rs"]
mod supervision;
#[path = "team_execution.rs"]
pub(crate) mod team_execution;
#[path = "chat_temporary.rs"]
pub(crate) mod temporary;
#[path = "chat_uploads.rs"]
mod uploads;
use crate::runtime::team_chat_mount::DirectRelay;
#[path = "chat_terminal_dispatch.rs"]
pub(crate) mod terminal_dispatch;
#[path = "thread_workspace.rs"]
mod thread_workspace;
#[path = "todo_execution.rs"]
mod todo_execution;

use super::auth::{self, AuthState, response};
use super::chat_queue;
use super::threads::{ThreadEventSink, thread_status_event};
use crate::{
    execution::process_runner::ProcessCancellation,
    providers::{
        acp_provider::AcpSteeringMessage,
        openai_stream::{
            ACTIVE_BATCH_SINK, BatchEventSink, EventSink, ScopedBatchSink,
            credential_failure_message,
        },
    },
    runtime::{
        chat_events::{EventBus, client_stream_frame},
        chat_projection::MessageWindow,
        chat_sessions::{SessionTurn, SessionTurnError, SessionTurnManager},
        chat_store::{self, SqliteTurnStore},
        chat_turn::{NativeSteeringMessage, TurnConfig, TurnError, TurnProvider, TurnTools},
        execution_sessions::{
            CHAT_RECOVERY_CONCURRENCY, MAX_RESTART_ATTEMPTS, RECOVERY_PROMPT,
            THREAD_RECOVERY_CONCURRENCY,
        },
    },
    security::{
        consent_executor::{ExecutionOrigin, RuntimeMode, ToolExecutionContext},
        http_auth::AuthUser,
    },
    services::{
        json_state::SessionStateService,
        projects::normalize_root,
        repositories::RepositoryService,
        sessions::{SessionFilter, SessionRecord, SessionService},
        team_handoff_authority,
        thread_defaults::{
            SessionTurnSelection, StoredTurnSelection, effective_model, effective_provider_id,
            effective_reasoning_effort, parse_session_turn_selection, resolve_chat_selection,
            session_turn_selection_differs, turn_provider_changed, turn_provider_key,
        },
        thread_recovery,
        users::UserService,
    },
};
use axum::{
    Router,
    body::{Body, to_bytes},
    extract::{Path, Request, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use futures_util::{
    Stream, StreamExt,
    future::{BoxFuture, join_all},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    convert::Infallible,
    future::Future,
    num::NonZeroU16,
    path::PathBuf,
    pin::Pin,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    },
    task::{Context, Poll},
    time::Duration,
};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc, oneshot, watch};

pub struct PreparedChat {
    pub steering: Option<mpsc::Sender<AcpSteeringMessage>>,
    pub config: TurnConfig,
    pub notification_model: Option<crate::services::jait_llm::ResolvedJaitLlmConfig>,
    pub provider: Arc<dyn TurnProvider>,
    pub tools: Arc<dyn TurnTools>,
}

/// Only terminal credentials or a checked web project can create this binding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TerminalNode {
    pub id: String,
    pub web_client: Option<String>,
}

/// The per-turn choices a web client sends with a message. Each field names something the owner
/// has already configured (a registered provider, or a model and effort the owner's backend
/// accepts). None of them can supply a URL, credential, tool, root, ownership or execution mode.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, serde::Serialize)]
pub struct TurnSelection {
    /// Set by the authenticated, process-local Chat route.
    #[serde(skip)]
    pub(crate) temporary_context: Option<crate::runtime::temporary_chat::Context>,
    /// An explicitly selected provider. `None` allows the configured gateway default.
    pub provider: Option<String>,
    pub model: Option<String>,
    pub reasoning_effort: Option<String>,
    /// A non-default response style (`simple`, `caveman` or `caveman-ultra`). `None` is `normal`.
    pub response_style: Option<String>,
    /// A turn may opt into the read-only chat tool policy.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) ask_mode: bool,
    /// Swarm mode: the coordinator delegates to specialist sub-agents.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) swarm_mode: bool,
    /// Plan mode: read-only analysis with the plan system prompt.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) plan_mode: bool,
    /// A synthetic turn can pin the operator's ACP provider independently of user defaults.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) operator_acp: bool,
    /// Set only after validating a terminal session against its paired node.
    #[serde(skip)]
    pub(crate) terminal_node: Option<TerminalNode>,
    /// Resolved by Auto from the owner's model catalogue. Never taken from
    /// request JSON. Persist the backend so recovery cannot reroute the turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) routed_backend: Option<crate::services::jait_models::JaitBackend>,
    /// Display label resolved by Auto alongside `routed_backend`
    /// (`autoProviderLabel` in the reference). Persisted so a resumed turn
    /// shows the same label the routing decision produced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) routed_label: Option<String>,
    #[serde(default, skip_serializing_if = "persona::Choice::omitted")]
    pub(crate) persona: persona::Choice,
    /// Stored team-handoff authority for a native thread turn, resolved from the
    /// owning room's grants at admission. Server-owned only; never deserialized
    /// from a request body, so an inherited handoff cannot widen its own tools.
    #[serde(skip)]
    pub(crate) handoff: Option<crate::services::team_handoff_authority::ThreadHandoff>,
    /// Marks a work thread admitted by the gateway.
    #[serde(skip)]
    pub(crate) thread_execution: bool,
    /// Only the scheduler can bind a local provider to a live, assigned project check.
    #[serde(skip)]
    pub(crate) assigned_check: Option<Arc<crate::services::persona_self_check::AssignedCheck>>,
    /// Effective provider posture for this turn (`supervised` or `full-access`), resolved by
    /// the route from the request, the session's saved preference and any handoff authority.
    /// Server-owned only; never taken from request JSON.
    #[serde(skip)]
    pub(crate) runtime_mode: Option<crate::providers::contracts::RuntimeMode>,
}
/// Why a turn cannot start. `Refused` is a choice the server will not honor, and its status and
/// code go back to the client unchanged. `Unavailable` is the generic configuration failure.
#[derive(Debug)]
pub enum PrepareError {
    Unavailable,
    Refused { status: u16, code: &'static str },
}
impl PrepareError {
    pub fn refused(status: u16, code: &'static str) -> Self {
        Self::Refused { status, code }
    }
}
impl From<String> for PrepareError {
    fn from(_: String) -> Self {
        Self::Unavailable
    }
}
impl From<&str> for PrepareError {
    fn from(_: &str) -> Self {
        Self::Unavailable
    }
}
/// Server-owned configuration only. Preparation must be read-only and must not execute tools or
/// discover ambient credentials. The selection is checked against the owner's configuration, and
/// an unknown or unconfigured choice is refused rather than replaced with a default.
pub trait ChatFactory: Send + Sync {
    fn prepare(
        &self,
        user: AuthUser,
        session: SessionRecord,
        selection: TurnSelection,
    ) -> BoxFuture<'_, Result<PreparedChat, PrepareError>>;

    /// Refresh the human-message idle lease for an ACP CLI session. The default keeps test
    /// factories unchanged; production refreshes only on direct sends.
    fn record_user_message(&self, _session_id: &str) {}

    fn retire_provider_session<'a>(&'a self, _session_id: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async {})
    }

    /// Gracefully stop every pooled ACP session at gateway shutdown,
    /// mirroring `AcpProvider.dispose` in TypeScript. The default keeps test
    /// factories unchanged.
    fn shutdown_sessions(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }
}
#[derive(Clone, Debug)]
pub struct ChatLimits {
    pub body_bytes: usize,
    pub stream_bytes: usize,
    pub event_bytes: usize,
    pub channel_capacity: usize,
    pub max_active: NonZeroU16,
    pub send_timeout: Duration,
}
impl Default for ChatLimits {
    fn default() -> Self {
        Self {
            body_bytes: 64 * 1024,
            stream_bytes: 64 * 1024 * 1024,
            event_bytes: 512 * 1024,
            channel_capacity: 8,
            max_active: NonZeroU16::new(8).unwrap(),
            send_timeout: Duration::from_secs(5),
        }
    }
}
impl ChatLimits {
    fn valid(&self) -> bool {
        (1024..=1024 * 1024).contains(&self.body_bytes)
            && (4096..=256 * 1024 * 1024).contains(&self.stream_bytes)
            && (256..=2 * 1024 * 1024).contains(&self.event_bytes)
            && self.event_bytes <= self.stream_bytes
            && (1..=32).contains(&self.channel_capacity)
            && self.max_active.get() <= 128
            && !self.send_timeout.is_zero()
            && self.send_timeout <= Duration::from_secs(5)
    }
}
#[derive(Clone)]
enum SteeringSender {
    Acp(mpsc::Sender<AcpSteeringMessage>),
    Native(mpsc::Sender<NativeSteeringMessage>),
}

impl SteeringSender {
    fn is_closed(&self) -> bool {
        match self {
            Self::Acp(sender) => sender.is_closed(),
            Self::Native(sender) => sender.is_closed(),
        }
    }
}

struct ActiveTurn {
    owner: String,
    control_id: String,
    started_at: String,
    thread: bool,
    stream_turn_id: Option<String>,
    receipt_stream: Option<ReceiptStream>,
    steering: Option<SteeringSender>,
    accepted_steers: std::collections::HashSet<String>,
    pending_steers: crate::providers::steering_dispatcher::PendingSteers,
    cancellation: ProcessCancellation,
    interrupted_by_shutdown: Arc<AtomicBool>,
    local_team: Option<Arc<LocalTeamTurn>>,
    done: watch::Sender<bool>,
}

struct LocalTeamTurn {
    admission: Arc<team_execution::Admission>,
    redirecting: AtomicBool,
}

struct TeamSteerHandoff {
    previous: Arc<LocalTeamTurn>,
    auth: AuthState,
    wake: Arc<tokio::sync::Notify>,
    runtime: tokio::runtime::Handle,
    reserved: AtomicBool,
    applied: AtomicBool,
}

impl Drop for TeamSteerHandoff {
    fn drop(&mut self) {
        if !self.reserved.load(Ordering::Acquire) || self.applied.load(Ordering::Acquire) {
            return;
        }
        let admission = self.previous.admission.clone();
        let auth = self.auth.clone();
        let wake = self.wake.clone();
        self.runtime.spawn(async move {
            if let Err(error) = auth
                .with_database(move |db| Ok(admission.cancel_unfinished_steer(db)?))
                .await
            {
                eprintln!("Could not release the redirected team delivery: {error}");
            }
            wake.notify_one();
        });
    }
}

#[derive(Default)]
struct ActiveState {
    closed: AtomicBool,
    // Entries exist only while at least one snapshot for that session is in flight.
    database_owner: Option<Arc<dyn Send + Sync>>,
    snapshots: Mutex<HashMap<String, Weak<AtomicU64>>>,
    turns: Mutex<HashMap<String, ActiveTurn>>,
    admission_changed: tokio::sync::Notify,
    idle_session_changes: Mutex<HashSet<String>>,
    // Guarded by turns when admitting or releasing a lease.
    queue_waiters: Mutex<HashMap<String, (String, tokio::runtime::Handle)>>,
}
// Lease transitions and snapshot registration are serialized by `turns`.
// The snapshots mutex is always acquired after `turns` when both are needed.
impl ActiveState {
    fn changed(&self, session: &str) {
        if let Some(revision) = self
            .snapshots
            .lock()
            .unwrap()
            .get(session)
            .and_then(Weak::upgrade)
        {
            revision.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn snapshot(self: &Arc<Self>, session: &str) -> SnapshotRevision {
        let _turns = self.turns.lock().unwrap();
        let mut snapshots = self.snapshots.lock().unwrap();
        let revision = snapshots
            .get(session)
            .and_then(Weak::upgrade)
            .unwrap_or_else(|| {
                let revision = Arc::new(AtomicU64::new(0));
                snapshots.insert(session.to_owned(), Arc::downgrade(&revision));
                revision
            });
        SnapshotRevision {
            state: self.clone(),
            session: session.to_owned(),
            revision: Some(revision),
        }
    }
}

struct SnapshotRevision {
    state: Arc<ActiveState>,
    session: String,
    revision: Option<Arc<AtomicU64>>,
}
impl Drop for SnapshotRevision {
    fn drop(&mut self) {
        let mut snapshots = self.state.snapshots.lock().unwrap();
        drop(self.revision.take());
        if snapshots
            .get(&self.session)
            .is_some_and(|revision| revision.strong_count() == 0)
        {
            snapshots.remove(&self.session);
        }
    }
}

/// Sends a session-scoped event `(owner, session, kind, payload)` to the owner's sockets.
pub type SessionEventSink = Arc<dyn Fn(&str, &str, &str, Value) + Send + Sync>;

#[derive(Clone)]
pub struct ChatRoutes {
    pub(crate) temporary: crate::runtime::temporary_chat::Chats,
    pub(crate) auth: AuthState,
    factory: Arc<dyn ChatFactory>,
    manager: SessionTurnManager,
    #[cfg(target_os = "linux")]
    pub(crate) loop_guards: Option<crate::runtime::chat_loop_guard::LoopGuardStore>,
    project_root: PathBuf,
    pub(crate) team_wake: Arc<tokio::sync::Notify>,
    pub(crate) limits: ChatLimits,
    pub(crate) upload_slots: Option<Arc<tokio::sync::Semaphore>>,
    pub(crate) turn_skills: Option<crate::runtime::skills_mount::TurnSkills>,
    pub(crate) auto_provider: Option<Arc<crate::providers::registry_runtime::RegistryRuntime>>,
    pub(crate) provider_directory: Option<Arc<dyn super::providers::ProviderDirectory>>,
    active: Arc<ActiveState>,
    /// Sessions with a queued-thread-message drain currently running
    /// (`drainingQueuedThreadSessions` in `routes/threads.ts`).
    draining_thread_sessions: Arc<std::sync::Mutex<std::collections::HashSet<String>>>,
    pub(crate) events: Arc<EventBus>,
    /// Per-user WS fan-out for `chat.updated`; absent when no hub is mounted.
    pub(crate) user_events: Option<super::repositories::RepositoryEventSink>,
    /// Broadcasts `thread.status` to every authorized socket; absent when no hub is mounted.
    pub(crate) thread_events: Option<ThreadEventSink>,
    /// Carries `ui.state-sync` for the queue to the owner's sockets; absent when no hub is mounted.
    pub(crate) session_events: Option<SessionEventSink>,
    pub(crate) project_activity: Option<crate::services::projects::ProjectActivitySink>,
    /// Publishes the completion notification of a chat turn that finished normally.
    pub(crate) completion: Option<crate::runtime::chat_completion::CompletionSink>,
    pub(crate) thread_completion: Option<crate::runtime::chat_completion::UserNotificationSink>,
    /// Replaces the completion notification for a goal-loop turn (`chat.ts:3094`).
    pub(crate) loop_attention: Option<crate::runtime::chat_completion::LoopAttentionSink>,
    pub(crate) loop_wake: Option<loops::WakeSender>,
    /// Lets a loop turn end as `waiting` when a blocking question is open (`chat-loops.ts:480`).
    pub(crate) session_waits: Option<crate::runtime::session_waits_host::SessionWaits>,
    pub(crate) consent: Option<crate::security::consent_manager::ConsentManager>,
    pub(crate) consent_claim: Option<super::consent::ConsentClaim>,
    pub(crate) ws_hub: Option<Arc<std::sync::Mutex<Option<Arc<crate::ws::WsHub>>>>>,
    pub(crate) filesystem_nodes: Option<Arc<dyn super::filesystem::FilesystemNodes>>,
    pub(crate) paired_mcp: Option<crate::providers::paired_mcp::Grants>,
}
impl ChatRoutes {
    pub(crate) fn wake_loop(&self, session: &str) {
        if let Some(wake) = &self.loop_wake {
            let _ = wake.send(session.to_owned());
        }
    }

    fn loop_runtime(&self) -> crate::services::chat_loops::LoopRuntime {
        use crate::services::chat_loops::{Broadcast, LoopRuntime, Wake};
        LoopRuntime {
            broadcast: self.user_events.clone().map(|sink| {
                Arc::new(move |owner: &str, event: Value| {
                    sink(owner, "chat.updated", event["payload"].clone());
                    Ok(())
                }) as Broadcast
            }),
            wake: self.loop_wake.clone().map(|wake| {
                Arc::new(move |session: &str| {
                    let _ = wake.send(session.to_owned());
                    Ok(())
                }) as Wake
            }),
            pending_blocking_question: self.session_waits.clone().map(|waits| {
                std::sync::Arc::new(move |session: &str| {
                    waits.snapshot_blocking().iter().any(|wait| {
                        wait.blocking
                            && matches!(
                                wait.kind,
                                crate::services::session_waits::SessionWaitKind::Question
                            )
                            && String::from_utf16_lossy(&wait.session_id.0) == session
                    })
                }) as crate::services::chat_loops::PendingBlockingQuestion
            }),
            ..LoopRuntime::default()
        }
    }

    /// Resolve access before joining the event bus; the projection and delivery
    /// independently recheck authority after this initial admission check.
    pub(super) async fn shared_owner(
        &self,
        reader: &str,
        session: &str,
    ) -> Result<Option<String>, String> {
        let reader = reader.to_owned();
        let session = session.to_owned();
        self.auth.with_database(move |db| {
            use rusqlite::OptionalExtension;
            db.query_row(
                "SELECT s.user_id FROM sessions s WHERE s.id=?1 AND s.status='active' AND (s.user_id=?2 OR (s.shared_with_project=1 AND EXISTS (SELECT 1 FROM projects p WHERE p.id=s.project_id AND p.status='active' AND (p.user_id=?2 OR EXISTS (SELECT 1 FROM project_members m WHERE m.project_id=p.id AND m.user_id=?2)))))",
                rusqlite::params![session, reader], |row| row.get(0),
            ).optional().map_err(Into::into)
        }).await.map_err(|_| "Session access could not be checked".to_owned())
    }

    pub(super) async fn shared_snapshot(
        &self,
        owner: &str,
        reader: &str,
        session: &str,
    ) -> Result<Option<Value>, String> {
        consistent_snapshot(&self.active, owner, session, || async {
            crate::runtime::chat_projection::project_messages_for_reader(
                self.auth.clone(),
                reader.to_owned(),
                session.to_owned(),
                None,
                None,
                true,
                self.consent.clone(),
            )
            .await
            .map(|result| result.unwrap_or(Value::Null))
        })
        .await
    }

    pub(super) fn streaming_probe(
        &self,
        owner: String,
        session: String,
    ) -> Box<dyn Fn() -> bool + Send> {
        let active = self.active.clone();
        Box::new(move || {
            active
                .turns
                .lock()
                .unwrap()
                .get(&session)
                .is_some_and(|turn| turn.owner == owner && turn.stream_turn_id.is_some())
        })
    }

    /// Owner stream snapshot. Unlike the shared view, the owner sees the full
    /// persisted UI message shape, including tool calls and system notices.
    /// Streaming metadata is read under the same revision guard as the history
    /// projection so a turn that starts mid-snapshot cannot be missed.
    pub(super) async fn owner_snapshot(
        &self,
        owner: &str,
        session: &str,
        limit: usize,
    ) -> Result<Option<Value>, String> {
        let guard = self.active.snapshot(session);
        for _ in 0..3 {
            let revision = guard.revision.as_ref().unwrap().load(Ordering::Relaxed);
            let mut snapshot = crate::runtime::chat_projection::project_messages_for_reader(
                self.auth.clone(),
                owner.to_owned(),
                session.to_owned(),
                Some(limit),
                None,
                false,
                self.consent.clone(),
            )
            .await?
            .unwrap_or(Value::Null);
            let turns = self.active.turns.lock().unwrap();
            if guard.revision.as_ref().unwrap().load(Ordering::Relaxed) != revision {
                continue;
            }
            let current = turns.get(session).filter(|turn| turn.owner == owner);
            let streaming = current.is_some_and(|turn| turn.stream_turn_id.is_some());
            if !snapshot.is_null() {
                snapshot["streaming"] = json!(streaming);
                if let Some(turn_id) = current.and_then(|turn| turn.stream_turn_id.as_deref()) {
                    snapshot["turnId"] = json!(turn_id);
                }
            }
            return Ok(Some(snapshot));
        }
        Ok(None)
    }

    pub fn new(
        auth: AuthState,
        factory: Arc<dyn ChatFactory>,
        manager: SessionTurnManager,
        project_root: PathBuf,
    ) -> Result<Self, String> {
        if !project_root.is_absolute() {
            return Err("Chat fallback project root must be absolute".into());
        }
        Ok(Self {
            auth,
            factory,
            manager,
            temporary: Default::default(),
            #[cfg(target_os = "linux")]
            loop_guards: None,
            project_root,
            team_wake: Arc::default(),
            limits: ChatLimits::default(),
            upload_slots: None,
            turn_skills: None,
            auto_provider: None,
            provider_directory: None,
            active: Arc::new(ActiveState::default()),
            draining_thread_sessions: Arc::default(),
            events: EventBus::new(),
            user_events: None,
            thread_events: None,
            session_events: None,
            project_activity: None,
            completion: None,
            thread_completion: None,
            loop_attention: None,
            loop_wake: None,
            session_waits: None,
            consent: None,
            consent_claim: None,
            ws_hub: None,
            filesystem_nodes: None,
            paired_mcp: None,
        })
    }
    pub(crate) fn with_filesystem_nodes(
        mut self,
        nodes: Arc<dyn super::filesystem::FilesystemNodes>,
    ) -> Self {
        self.filesystem_nodes = Some(nodes);
        self
    }
    pub(crate) fn with_ws_hub(
        mut self,
        ws_hub: Arc<std::sync::Mutex<Option<Arc<crate::ws::WsHub>>>>,
    ) -> Self {
        self.ws_hub = Some(ws_hub);
        self
    }
    pub(crate) fn reserve_idle_session(&self, session: &str) -> Option<Box<dyn Send>> {
        let turns = self.active.turns.lock().ok()?;
        if turns.contains_key(session) {
            return None;
        }
        let mut changes = self.active.idle_session_changes.lock().ok()?;
        if !changes.insert(session.to_owned()) {
            return None;
        }
        Some(Box::new(IdleSessionLease {
            routes: self.clone(),
            session: session.to_owned(),
        }))
    }

    pub(crate) fn turn_active(&self, session: &str) -> bool {
        self.active
            .turns
            .lock()
            .map_or(true, |turns| turns.contains_key(session))
    }

    pub(crate) fn with_user_events(
        mut self,
        sink: super::repositories::RepositoryEventSink,
    ) -> Self {
        self.user_events = Some(sink);
        self
    }
    pub(crate) fn with_database_owner(mut self, owner: Arc<dyn Send + Sync>) -> Self {
        // This is called before the routes are cloned or accept requests. TurnLease
        // retains ActiveState even if shutdown times out or the router is dropped.
        Arc::get_mut(&mut self.active)
            .expect("new chat state")
            .database_owner = Some(owner);
        self
    }
    pub fn with_limits(mut self, limits: ChatLimits) -> Result<Self, String> {
        if !limits.valid() {
            return Err("Invalid chat HTTP limits".into());
        }
        self.limits = limits;
        Ok(self)
    }
    pub fn router(&self) -> Router {
        self.router_with_trajectory(true)
    }

    pub(crate) fn router_without_trajectory(&self) -> Router {
        self.router_with_trajectory(false)
    }

    fn router_with_trajectory(&self, trajectory: bool) -> Router {
        let router = Router::new()
            .route("/api/chat", post(chat))
            .route("/api/chat/cancel", post(cancel))
            .route("/api/sessions/{id}/cancel", post(cancel_path))
            .route("/api/sessions/{id}/messages", get(messages))
            .route(
                "/api/sessions/{id}/messages/{row_id}/tool-call",
                get(message_tool_call),
            )
            .route(
                "/api/sessions/{id}/changes/{change_id}",
                get(session_change),
            )
            .route("/api/sessions/{id}/runtime", get(runtime))
            .route("/api/sessions/streaming", get(streaming_sessions))
            .route(
                "/api/sessions/{id}/loop",
                get(session_loop).post(session_loop_control),
            )
            .route(
                "/api/sessions/{id}/loop/checks",
                axum::routing::put(session_loop_checks),
            )
            .route("/api/sessions/{id}/fork", post(session_fork))
            .route("/api/sessions/{id}/review", get(supervision::review))
            .route(
                "/api/threads/{id}/question",
                post(supervision::worker_question),
            )
            .route("/api/threads/{id}/review", get(supervision::worker_review))
            .route(
                "/api/sessions/{id}/messages/{index}/context-flow",
                get(message_context_flow),
            )
            .route(
                "/api/sessions/{id}/sub-agents/{sub_agent}",
                get(session_sub_agent),
            )
            .route("/api/sessions/{id}/plan", get(session_plan))
            .route("/api/sessions/{id}/plan/reject", post(session_plan))
            .route("/api/sessions/{id}/plan/execute", post(session_plan))
            .route("/api/sessions/{id}/retry-tool", post(session_retry_tool))
            .route("/api/chat/prewarm", post(prewarm))
            .route("/api/threads/{id}/approve", post(thread_approve))
            .route("/api/threads/{id}/start", post(thread_start))
            .route("/api/jait-todos/{id}/start", post(todo_execution::start))
            .route("/api/threads/{id}/send", post(thread_send))
            .route("/api/threads/{id}/resume", post(thread_resume))
            .route("/api/threads/{id}/steer", post(thread_steer))
            .route(
                "/api/sessions/{id}/stream",
                get(super::chat_events::owner_stream),
            )
            .route(
                "/api/sessions/{id}/shared-stream",
                get(super::chat_events::shared_stream),
            )
            .route("/api/sessions/{id}/events", get(super::chat_events::stream))
            .route("/api/sessions/{id}/approve", post(session_approve))
            .route("/api/sessions/{id}/steer", post(session_steer))
            .route(
                "/api/sessions/{id}/restart-from",
                post(session_restart_from),
            );
        let router = if trajectory {
            router.route(
                "/api/sessions/{id}/trajectory",
                get(super::chat_events::trajectory),
            )
        } else {
            router
        };
        router.with_state(self.clone())
    }
    /// Stop admission and signal active turns even when no async cleanup is polled.
    pub(crate) fn close(&self) {
        self.active.closed.store(true, Ordering::Release);
        self.active.admission_changed.notify_waiters();
        {
            let active = self.active.turns.lock().unwrap();
            self.active.queue_waiters.lock().unwrap().clear();
            for turn in active.values() {
                if !turn.thread && !turn.cancellation.is_cancelled() {
                    turn.interrupted_by_shutdown.store(true, Ordering::Release);
                }
                turn.cancellation.cancel();
            }
        }
        self.temporary.close();
        self.events.close_all();
    }
    #[cfg(test)]
    pub(crate) fn is_closed(&self) -> bool {
        self.active.closed.load(Ordering::Acquire)
    }
    #[cfg(test)]
    pub(crate) fn test_admit(&self) -> (impl Drop + use<>, ProcessCancellation) {
        let lease = self.admit("test-owner", "test-session", false).unwrap();
        let cancellation = lease.cancellation.clone();
        (lease, cancellation)
    }
    /// Cancel and drain before shutting down the shared auth/database worker.
    pub async fn shutdown(&self) -> Result<(), String> {
        self.close();
        let waiting = {
            let active = self.active.turns.lock().unwrap();
            active
                .values()
                .map(|turn| turn.done.subscribe())
                .collect::<Vec<_>>()
        };
        let drained = tokio::time::timeout(
            Duration::from_secs(8),
            join_all(waiting.into_iter().map(|mut done| async move {
                while !*done.borrow_and_update() {
                    if done.changed().await.is_err() {
                        break;
                    }
                }
            })),
        )
        .await;
        // Parked ACP sessions outlive individual turns; stop them gracefully
        // (session/close, then SIGTERM-to-SIGKILL process-group escalation)
        // even when a turn drain already missed its deadline.
        self.factory.shutdown_sessions().await;
        drained.map_err(|_| "Chat shutdown exceeded cleanup deadline".to_owned())?;
        Ok(())
    }
    pub(crate) fn cancel_owner_threads(&self, owner: &str) {
        let active = self.active.turns.lock().unwrap();
        for turn in active
            .values()
            .filter(|turn| turn.thread && turn.owner == owner)
        {
            turn.cancellation.cancel();
        }
    }
    /// Cancels the native turn that `owner` runs on chat `session`, if one is active. The returned
    /// receiver resolves once that turn has released the session.
    pub(crate) fn cancel_thread_turn(
        &self,
        owner: &str,
        session: &str,
    ) -> Option<watch::Receiver<bool>> {
        let turns = self.active.turns.lock().unwrap();
        let turn = turns
            .get(session)
            .filter(|turn| turn.thread && turn.owner == owner)?;
        turn.cancellation.cancel();
        Some(turn.done.subscribe())
    }

    async fn drain_for_local_steer(
        &self,
        owner: &str,
        thread: &str,
        session: &str,
    ) -> Result<Option<Arc<TeamSteerHandoff>>, Response> {
        let active = {
            let turns = self.active.turns.lock().unwrap();
            turns
                .get(session)
                .filter(|turn| turn.owner == owner)
                .map(|turn| {
                    (
                        turn.cancellation.clone(),
                        turn.done.subscribe(),
                        turn.local_team.clone(),
                    )
                })
        };
        let Some((cancellation, mut done, previous)) = active else {
            return Err(steering_conflict("No running thread session to steer"));
        };

        let handoff = if let Some(previous) = previous {
            let handoff = Arc::new(TeamSteerHandoff {
                previous,
                auth: self.auth.clone(),
                wake: self.team_wake.clone(),
                runtime: tokio::runtime::Handle::current(),
                reserved: AtomicBool::new(false),
                applied: AtomicBool::new(false),
            });
            let reserve = handoff.clone();
            let (owner, thread, session) =
                (owner.to_owned(), thread.to_owned(), session.to_owned());
            let reserved = self
                .auth
                .with_database(move |db| {
                    let tx = rusqlite::Transaction::new_unchecked(
                        db,
                        rusqlite::TransactionBehavior::Immediate,
                    )?;
                    if cancellation.is_cancelled()
                        || reserve.previous.redirecting.load(Ordering::Acquire)
                        || !reserve
                            .previous
                            .admission
                            .may_steer(&tx, &thread, &owner, &session, "running")?
                    {
                        return Ok(false);
                    }
                    tx.commit()?;
                    // The old finish checks this flag on the same writer lane.
                    reserve.reserved.store(true, Ordering::Release);
                    reserve.previous.redirecting.store(true, Ordering::Release);
                    cancellation.cancel();
                    Ok(true)
                })
                .await
                .map_err(|_| auth::internal_error())?;
            if !reserved {
                return Err(steering_conflict("The running team assignment changed"));
            }
            Some(handoff)
        } else {
            cancellation.cancel();
            None
        };
        let drained = tokio::time::timeout(Duration::from_secs(8), async {
            while !*done.borrow_and_update() {
                if done.changed().await.is_err() {
                    break;
                }
            }
        })
        .await;
        if drained.is_err() {
            return Err(response(
                500,
                json!({"error":"STEER_FAILED","details":"Running turn did not stop"}),
            ));
        }
        Ok(handoff)
    }

    /// Admits one thread turn for the mounted `thread.control` tool. This is
    /// the same admission the HTTP thread routes run, minus request parsing:
    /// `kind` is `start`, `send`, `resume` or `steer`, and `payload` carries
    /// the turn body (`message`, optional selection fields, `detach`).
    /// Resolves with the admission response body; a refusal (400/409/…)
    /// resolves as `Err` carrying the response's error detail.
    pub(crate) async fn mounted_admit_thread_turn(
        &self,
        owner: &str,
        thread_id: &str,
        kind: &str,
        payload: Value,
    ) -> Result<Value, String> {
        self.admit_mounted(owner, thread_id, kind, payload, None)
            .await
    }

    pub(crate) async fn start_scheduled_check(
        &self,
        owner: &str,
        thread_id: &str,
        message: String,
        admission: crate::services::persona_self_check::ScheduledAdmission,
    ) -> Result<Value, String> {
        self.admit_mounted(
            owner,
            thread_id,
            "start",
            json!({"message":message}),
            Some(ThreadStatusGuard::Scheduled(admission)),
        )
        .await
    }

    async fn admit_mounted(
        &self,
        owner: &str,
        thread_id: &str,
        kind: &str,
        payload: Value,
        guard: Option<ThreadStatusGuard>,
    ) -> Result<Value, String> {
        let action = match kind {
            "send" => ThreadAction::Send,
            "resume" => ThreadAction::Resume,
            "steer" => ThreadAction::Steer,
            _ => ThreadAction::Start,
        };
        let owner_lookup = owner.to_owned();
        let username = self
            .auth
            .with_database(move |db| {
                use rusqlite::OptionalExtension;
                db.query_row(
                    "SELECT username FROM users WHERE id = ?1",
                    rusqlite::params![&owner_lookup],
                    |row| row.get::<_, String>(0),
                )
                .optional()
                .map(|name| name.unwrap_or_default())
                .map_err(|error| -> Box<dyn std::error::Error + Send + Sync> { Box::new(error) })
            })
            .await
            .map_err(|error| error.to_string())?;
        let user = AuthUser {
            id: owner.to_owned(),
            username,
        };
        let response = admit_thread_turn(
            self.clone(),
            user,
            thread_id.to_owned(),
            action,
            payload,
            None,
            guard,
        )
        .await;
        let status = response.status().as_u16();
        let bytes = axum::body::to_bytes(response.into_body(), 16 * 1024 * 1024)
            .await
            .map_err(|error| error.to_string())?;
        let parsed: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        if status >= 400 {
            let detail = parsed["details"]
                .as_str()
                .or_else(|| parsed["error"].as_str())
                .or_else(|| parsed["message"].as_str())
                .unwrap_or("Thread turn was refused");
            return Err(detail.to_owned());
        }
        Ok(parsed)
    }
    pub fn with_thread_events(mut self, events: ThreadEventSink) -> Self {
        self.thread_events = Some(events);
        self
    }
    pub(crate) fn with_session_events(mut self, events: SessionEventSink) -> Self {
        self.session_events = Some(events);
        self
    }
    fn try_admit(&self, owner: &str, session: &str, thread: bool) -> Result<TurnLease, AdmitError> {
        self.try_admit_inner(owner, session, thread, false)
    }
    fn try_admit_inner(
        &self,
        owner: &str,
        session: &str,
        thread: bool,
        queued: bool,
    ) -> Result<TurnLease, AdmitError> {
        let mut active = self.active.turns.lock().unwrap();
        if self.active.closed.load(Ordering::Acquire) {
            return Err(AdmitError::Closed);
        }
        if let Some(turn) = active.get(session) {
            if queued {
                self.active.queue_waiters.lock().unwrap().insert(
                    session.into(),
                    (owner.into(), tokio::runtime::Handle::current()),
                );
            }
            return Err(AdmitError::Busy {
                chat_turn: !turn.thread,
            });
        }
        if self
            .active
            .idle_session_changes
            .lock()
            .unwrap()
            .contains(session)
        {
            if queued {
                self.active.queue_waiters.lock().unwrap().insert(
                    session.into(),
                    (owner.into(), tokio::runtime::Handle::current()),
                );
            }
            return Err(AdmitError::Busy { chat_turn: false });
        }
        if active.len() >= usize::from(self.limits.max_active.get()) {
            if queued {
                self.active.queue_waiters.lock().unwrap().insert(
                    session.into(),
                    (owner.into(), tokio::runtime::Handle::current()),
                );
            }
            return Err(AdmitError::Capacity);
        }
        let cancellation = ProcessCancellation::default();
        let interrupted_by_shutdown = Arc::new(AtomicBool::new(false));
        let (done, _) = watch::channel(false);
        active.insert(
            session.into(),
            ActiveTurn {
                owner: owner.into(),
                control_id: uuid::Uuid::new_v4().to_string(),
                started_at: crate::security::protocols::now_iso8601(),
                thread,
                stream_turn_id: None,
                receipt_stream: None,
                steering: None,
                accepted_steers: Default::default(),
                pending_steers: Default::default(),
                cancellation: cancellation.clone(),
                interrupted_by_shutdown: interrupted_by_shutdown.clone(),
                local_team: None,
                done: done.clone(),
            },
        );
        self.active.changed(session);

        Ok(TurnLease {
            routes: self.clone(),
            session: session.into(),
            cancellation,
            interrupted_by_shutdown,
            done,
        })
    }
    fn admit(&self, owner: &str, session: &str, thread: bool) -> Result<TurnLease, Box<Response>> {
        self.try_admit(owner, session, thread)
            .map_err(|error| Box::new(error.response()))
    }
}
/// Why a turn was not admitted. Only a chat turn that is running lets a send queue behind it.
enum AdmitError {
    Closed,
    Busy { chat_turn: bool },
    Capacity,
}
impl AdmitError {
    fn response(self) -> Response {
        match self {
            Self::Closed => response(503, json!({"error":"CHAT_CLOSED"})),
            Self::Busy { .. } => response(409, json!({"error":"CHAT_BUSY"})),
            Self::Capacity => response(503, json!({"error":"CHAT_CAPACITY"})),
        }
    }
}
struct IdleSessionLease {
    routes: ChatRoutes,
    session: String,
}
impl Drop for IdleSessionLease {
    fn drop(&mut self) {
        let turns = self.routes.active.turns.lock().unwrap();
        self.routes
            .active
            .idle_session_changes
            .lock()
            .unwrap()
            .remove(&self.session);
        let waiters = std::mem::take(&mut *self.routes.active.queue_waiters.lock().unwrap());
        drop(turns);
        self.routes.active.admission_changed.notify_waiters();
        self.routes.wake_queue_waiters(waiters);
    }
}

struct TurnLease {
    routes: ChatRoutes,
    session: String,
    cancellation: ProcessCancellation,
    interrupted_by_shutdown: Arc<AtomicBool>,
    done: watch::Sender<bool>,
}
impl TurnLease {
    fn start_streaming(
        &self,
        admission: Admission,
        turn_id: &str,
        receipt_stream: ReceiptStream,
        steering: Option<SteeringSender>,
    ) {
        let mut turns = self.routes.active.turns.lock().unwrap();
        let turn = turns.get_mut(&self.session).expect("admitted chat lease");
        turn.stream_turn_id = Some(turn_id.to_owned());
        turn.receipt_stream = Some(receipt_stream);
        turn.steering = steering;
        self.publish_streaming(&turn.owner, true);
        let source = match admission {
            Admission::Drained => Some("queued_messages"),
            Admission::Synthetic => Some("system_notification"),
            _ => None,
        };
        if let (Some(source), Some(events)) = (source, &self.routes.session_events) {
            events(
                &turn.owner,
                &self.session,
                "message.started",
                json!({"source": source}),
            );
        }
    }

    fn take_undelivered_steering(&self) -> Vec<String> {
        let mut turns = self.routes.active.turns.lock().unwrap();
        let Some(turn) = turns.get_mut(&self.session) else {
            return Vec::new();
        };
        turn.steering = None;
        turn.pending_steers.take_undelivered()
    }

    fn publish_streaming(&self, owner: &str, streaming: bool) {
        if let Some(events) = &self.routes.session_events {
            events(
                owner,
                &self.session,
                "session.streaming",
                json!({"sessionId": self.session, "streaming": streaming}),
            );
        }
    }
}
impl Drop for TurnLease {
    fn drop(&mut self) {
        self.cancellation.cancel();
        let waiters = {
            let mut turns = self.routes.active.turns.lock().unwrap();
            if let Some(turn) = turns.remove(&self.session)
                && turn.stream_turn_id.is_some()
            {
                self.publish_streaming(&turn.owner, false);
                if let Some(events) = &self.routes.session_events {
                    events(&turn.owner, &self.session, "message.complete", json!({}));
                }
            }
            self.routes.active.changed(&self.session);
            std::mem::take(&mut *self.routes.active.queue_waiters.lock().unwrap())
        };
        let _ = self.done.send(true);
        self.routes.active.admission_changed.notify_waiters();
        self.routes.wake_queue_waiters(waiters);
    }
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct ChatBody {
    #[serde(rename = "temporaryContext", default)]
    temporary_context: Option<crate::runtime::temporary_chat::Context>,
    #[serde(rename = "sessionId", alias = "session_id")]
    session_id: String,
    #[serde(alias = "message", default)]
    content: String,
    // Like the Node route, anything but a well-formed string is ignored.
    #[serde(rename = "clientMessageId", default)]
    client_message_id: Option<Value>,
    // Filled from the web options by `parse_chat_request`, never read from the body itself.
    #[serde(skip)]
    selection: TurnSelection,
    #[serde(skip)]
    display_segments: Option<String>,
    #[serde(skip)]
    uploads: crate::runtime::chat_attachments::Uploads,
    // The queue entry this send was taken from. `parse_chat_request` sets it from the body's
    // `queuedMessageId`. A drain also carries the ID for request events.
    #[serde(skip)]
    queued_message_id: Option<String>,
    // Hidden system text that starts the turn without a user bubble. The reference calls it
    // `_systemNotification`; loop continuations and background-command continuations carry it.
    #[serde(skip)]
    system_notification: Option<String>,
    // The gray one-line notice the chat shows for an internal continuation. Display only: the
    // projection persists it as a system row and it never reaches the provider (`chat.ts:4562`).
    #[serde(skip)]
    system_notice: Option<String>,
    // The loop revision the sender based this continuation on. A stale value drops the turn with a
    // `202 loop-changed` (`chat.ts:4233`). Kept raw because the reference compares it strictly.
    #[serde(skip)]
    loop_revision: Option<Value>,
    // Internal follow-up from the terminal dispatcher. It does not start a goal-loop turn.
    #[serde(skip)]
    background_terminal_continuation: bool,
    #[serde(skip)]
    admission_scope: Option<crate::services::input_requests::QuestionResume>,
    #[serde(skip)]
    controlled: Option<actions::Submission>,
}
fn client_message_id(input: &ChatBody) -> Option<String> {
    let id = input.client_message_id.as_ref()?.as_str()?;
    let suffix = id.strip_prefix("user-")?;
    ((8..=100).contains(&suffix.len())
        && suffix
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-'))
    .then(|| id.to_owned())
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CancelBody {
    #[serde(rename = "sessionId", alias = "session_id")]
    session_id: String,
}
fn valid_session(id: &str) -> bool {
    !id.is_empty() && id.len() <= 256 && !id.chars().any(char::is_control)
}
async fn body(state: &ChatRoutes, request: Request) -> Result<Value, Box<Response>> {
    let headers = request.headers().clone();
    let bytes = tokio::time::timeout(
        Duration::from_secs(10),
        to_bytes(request.into_body(), state.limits.body_bytes),
    )
    .await
    .map_err(|_| Box::new(response(408, json!({"error":"BODY_TIMEOUT"}))))?
    .map_err(|_| Box::new(response(413, json!({"error":"BODY_TOO_LARGE"}))))?;
    auth::parse_body(Body::from(bytes), &headers).await
}
pub(crate) async fn owned_session(
    state: &ChatRoutes,
    owner: &str,
    session: &str,
) -> Result<SessionRecord, Box<Response>> {
    let owner = owner.to_owned();
    let session = session.to_owned();
    match state
        .auth
        .with_read_database(move |db| {
            Ok(SessionService::new(db)
                .get(&session, Some(&owner))?
                .filter(|session| session.status.as_deref() == Some("active")))
        })
        .await
    {
        Ok(Some(session)) => Ok(session),
        Ok(None) => Err(Box::new(response(
            404,
            json!({"error":"SESSION_NOT_FOUND"}),
        ))),
        Err(_) => Err(Box::new(auth::internal_error())),
    }
}
async fn local_turn_session(
    state: &ChatRoutes,
    owner: &str,
    session: &str,
) -> Result<SessionRecord, Box<Response>> {
    Ok(local_turn_session_and_mode(state, owner, session, false)
        .await?
        .0)
}

fn saved_chat_mode(
    db: &rusqlite::Connection,
    owner: &str,
    session: &str,
) -> rusqlite::Result<Option<String>> {
    let saved = resolve_chat_selection(Some(session), Some(&SessionStateService::new(db)))?;
    if saved.runtime_mode.is_some() {
        return Ok(saved.runtime_mode);
    }
    Ok(UserService::new(db)
        .get_settings_if_present(owner)?
        .map(|settings| settings.default_chat_runtime_mode))
}

// Check session ownership, project authority, and saved runtime posture together on the read pool.
// A later project change is not synchronized with an already running turn.
async fn local_turn_session_and_mode(
    state: &ChatRoutes,
    owner: &str,
    session: &str,
    load_runtime_mode: bool,
) -> Result<(SessionRecord, Option<String>), Box<Response>> {
    let owner = owner.to_owned();
    let session = session.to_owned();
    match state
        .auth
        .with_read_database(move |db| {
            let session_rec = SessionService::new(db)
                .get(&session, Some(&owner))?
                .filter(|session| session.status.as_deref() == Some("active"));
            let Some(session_rec) = session_rec else {
                return Ok(None);
            };
            let local = session_rec.allows_local_execution(db, &owner)?;
            let saved_mode = if local && load_runtime_mode {
                saved_chat_mode(db, &owner, &session)?
            } else {
                None
            };
            Ok(Some((session_rec, local, saved_mode)))
        })
        .await
    {
        Ok(Some((session, true, saved_mode))) => Ok((session, saved_mode)),
        Ok(Some((_, false, _))) => Err(Box::new(response(
            503,
            json!({"error":"REMOTE_NODE_UNAVAILABLE"}),
        ))),
        Ok(None) => Err(Box::new(response(
            404,
            json!({"error":"SESSION_NOT_FOUND"}),
        ))),
        Err(_) => Err(Box::new(auth::internal_error())),
    }
}
// These fields carry semantics the native turn does not implement yet. Reject their presence,
// including null or empty values: omission can select a server default while an explicit value can
// express provider or security intent.
const UNSUPPORTED_CHAT_OPTIONS: &[&str] =
    &["_queuedDrain", "_queuedMessageId", "_recoveryAttempts"];

fn invalid_chat_request() -> Box<Response> {
    Box::new(response(400, json!({"error":"INVALID_CHAT_REQUEST"})))
}

/// Parses a request. The web options the native turn applies are read here and removed from the
/// body, so `deny_unknown_fields` still rejects every other key.
fn parse_chat_request(mut value: Value) -> Result<ChatBody, Box<Response>> {
    if let Some(object) = value.as_object()
        && let Some(option) = UNSUPPORTED_CHAT_OPTIONS
            .iter()
            .find(|key| object.contains_key(**key))
    {
        return Err(Box::new(response(
            400,
            json!({
                "error": "UNSUPPORTED_CHAT_OPTION", "option": option
            }),
        )));
    }
    let uploads = crate::runtime::chat_attachments::Uploads::parse(&value)
        .ok_or_else(invalid_chat_request)?;
    if let Some(fields) = value.as_object_mut() {
        fields.remove("attachments");
    }
    let choices = chat_selection(&mut value)?;
    let mut body: ChatBody = serde_json::from_value(value).map_err(|_| invalid_chat_request())?;
    body.selection = choices.selection;
    body.display_segments = if uploads.is_empty() {
        choices.display_segments
    } else {
        if choices.system_notification.is_some() {
            return Err(invalid_chat_request());
        }
        Some(
            uploads
                .add_display_segments(&body.content, choices.display_segments)
                .ok_or_else(invalid_chat_request)?,
        )
    };
    body.uploads = uploads;
    body.queued_message_id = choices.queued_message_id;
    body.system_notification = choices.system_notification;
    body.system_notice = choices.system_notice;
    body.loop_revision = choices.loop_revision;
    Ok(body)
}

/// The web options one send carries, read out of the body before it is deserialized.
#[derive(Default)]
struct WebChoices {
    selection: TurnSelection,
    display_segments: Option<String>,
    queued_message_id: Option<String>,
    system_notification: Option<String>,
    system_notice: Option<String>,
    loop_revision: Option<Value>,
}

/// Reads the web options out of the body. A malformed value is refused rather than replaced with a
/// default, because a silent default would run a provider, model or posture the user did not ask for.
fn chat_selection(value: &mut Value) -> Result<WebChoices, Box<Response>> {
    let temporary = value
        .get("sessionId")
        .or_else(|| value.get("session_id"))
        .and_then(Value::as_str)
        .is_some_and(crate::runtime::temporary_chat::is_temporary);
    let Some(object) = value.as_object_mut() else {
        return Ok(WebChoices::default());
    };
    // Unlike the other options, an explicit null revision is stale.
    let loop_revision = object.remove("_loopRevision");
    let persona = persona::Choice::parse(object.remove("personaAgentId"))?;
    let mut take = |key: &str| object.remove(key).filter(|v| !v.is_null());
    let (ask_mode, swarm_mode, plan_mode) = match take("mode") {
        None => (false, false, false),
        Some(Value::String(mode)) if mode == "agent" => (false, false, false),
        Some(Value::String(mode)) if mode == "ask" => (true, false, false),
        Some(Value::String(mode)) if mode == "swarm" => (false, true, false),
        Some(Value::String(mode)) if mode == "plan" => (true, false, true),
        Some(_) => {
            return Err(Box::new(response(
                400,
                json!({"error":"UNSUPPORTED_CHAT_OPTION","option":"mode"}),
            )));
        }
    };
    // Leave omitted choices unset until the session, owner and handoff are known.
    let runtime_mode = match take("runtimeMode") {
        None => None,
        Some(Value::String(mode)) if mode == "supervised" => {
            Some(crate::providers::contracts::RuntimeMode::Supervised)
        }
        Some(Value::String(mode)) if mode == "full-access" => {
            Some(crate::providers::contracts::RuntimeMode::FullAccess)
        }
        Some(_) => return Err(invalid_chat_request()),
    };
    let provider = option_text(take("provider"))?;
    if provider
        .as_deref()
        .is_some_and(|id| id.len() > 128 || id.chars().any(char::is_control))
    {
        return Err(invalid_chat_request());
    }
    let model = option_text(take("model"))?;
    if model
        .as_deref()
        .is_some_and(|id| id.len() > 256 || id.chars().any(char::is_control))
    {
        return Err(invalid_chat_request());
    }
    let reasoning_effort = match option_text(take("reasoningEffort"))? {
        None => None,
        Some(effort) if valid_reasoning_effort(&effort) => Some(effort),
        Some(_) => return Err(invalid_chat_request()),
    };
    // A style the server does not know is refused, not replaced with `normal`. `normal` is the
    // default, so it is carried as no style.
    let response_style = match take("responseStyle") {
        None => None,
        Some(Value::String(style)) if crate::prompts::is_response_style(&style) => {
            (style != "normal").then_some(style)
        }
        Some(_) => return Err(invalid_chat_request()),
    };
    let display_segments = display_segments(take("displaySegments"))?;
    // Hidden system text (`chat.ts:4153`). Internal-only: the gateway's own injects set it, and it
    // starts a turn with no user bubble. The reference requires a non-blank `trim()` but forwards
    // the raw string, and it ignores a non-string value rather than refusing the send.
    let system_notification = match take("_systemNotification") {
        Some(Value::String(text)) if !text.trim().is_empty() => Some(text),
        _ => None,
    };
    // The short human line shown in place of that text (`chat.ts:4159`). Display only: it is
    // trimmed, persisted as a system row, and never reaches the provider.
    let system_notice = match take("_systemNotice") {
        Some(Value::String(text)) if !text.trim().is_empty() => Some(text.trim().to_owned()),
        _ => None,
    };
    let queued_message_id = option_text(take("queuedMessageId"))?;
    if queued_message_id
        .as_deref()
        .is_some_and(|id| id.len() > 128 || id.chars().any(char::is_control))
    {
        return Err(invalid_chat_request());
    }
    // A continuation names its provider even when the owner otherwise defaults to ACP.
    let provider = provider.filter(|id| id != "jait" || temporary || system_notification.is_some());
    Ok(WebChoices {
        selection: TurnSelection {
            temporary_context: None,
            provider,
            model,
            reasoning_effort,
            response_style,
            ask_mode,
            swarm_mode,
            plan_mode,
            operator_acp: false,
            terminal_node: None,
            routed_backend: None,
            routed_label: None,
            persona,
            handoff: None,
            assigned_check: None,
            thread_execution: false,
            runtime_mode,
        },
        display_segments,
        queued_message_id,
        system_notification,
        system_notice,
        loop_revision,
    })
}

// A restart can restrict execution, but it never grants full access. Keep the
// restriction across repeated interruptions without changing session settings.
#[derive(Deserialize, serde::Serialize)]
struct RestartSelection {
    #[serde(flatten)]
    selection: TurnSelection,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    supervised: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    background_terminal_continuation: bool,
}

impl RestartSelection {
    fn encode(
        selection: &TurnSelection,
        background_terminal_continuation: bool,
    ) -> serde_json::Result<String> {
        serde_json::to_string(&Self {
            selection: selection.clone(),
            background_terminal_continuation,
            supervised: selection.runtime_mode
                == Some(crate::providers::contracts::RuntimeMode::Supervised),
        })
    }

    fn decode(raw: &str) -> serde_json::Result<Self> {
        let mut saved: Self = serde_json::from_str(raw)?;
        if saved.supervised {
            saved.selection.runtime_mode =
                Some(crate::providers::contracts::RuntimeMode::Supervised);
        }
        Ok(saved)
    }
}

/// Reuse web validation for the explicitly recorded parts of a stopped Node request.
pub(crate) fn imported_selection(request: &Value, marker: &Value) -> Option<String> {
    let mut options = json!({
        "provider": request["provider"], "model": request["model"], "mode": request["mode"],
        "personaAgentId": null, "reasoningEffort": marker["reasoningEffort"],
        "responseStyle": marker["responseStyle"], "runtimeMode": request["runtimeMode"],
    });
    let mut selection = chat_selection(&mut options).ok()?.selection;
    if request["provider"] == "jait" {
        selection.provider = Some("jait".into());
    }
    selection.provider.as_ref()?;
    selection.model.as_ref()?;
    selection.runtime_mode = Some(crate::providers::contracts::RuntimeMode::Supervised);
    RestartSelection::encode(&selection, false).ok()
}

fn option_text(value: Option<Value>) -> Result<Option<String>, Box<Response>> {
    match value {
        None => Ok(None),
        Some(Value::String(text)) => {
            let text = text.trim();
            Ok((!text.is_empty()).then(|| text.to_owned()))
        }
        Some(_) => Err(invalid_chat_request()),
    }
}

/// The Node gateway's effort pattern: one alphanumeric character, then up to 63 of `[a-z0-9._-]`.
pub(super) fn valid_reasoning_effort(value: &str) -> bool {
    let bytes = value.as_bytes();
    (1..=64).contains(&bytes.len())
        && bytes[0].is_ascii_alphanumeric()
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// Display segments are stored as given on the user message. Each one must be an object with a
/// short string `type`, and the whole list is bounded.
fn display_segments(value: Option<Value>) -> Result<Option<String>, Box<Response>> {
    const MAX_SEGMENTS: usize = 64;
    match value {
        None => Ok(None),
        Some(Value::Array(segments)) if segments.is_empty() => Ok(None),
        Some(Value::Array(segments))
            if segments.len() <= MAX_SEGMENTS
                && segments.iter().all(|segment| {
                    segment
                        .get("type")
                        .and_then(Value::as_str)
                        .is_some_and(|kind| (1..=32).contains(&kind.len()))
                }) =>
        {
            crate::runtime::chat_attachments::Uploads::encode_display(&segments)
                .map(Some)
                .ok_or_else(invalid_chat_request)
        }
        Some(_) => Err(invalid_chat_request()),
    }
}

async fn chat(State(state): State<ChatRoutes>, request: Request) -> Response {
    let user = match auth::require_user(&state.auth, request.headers()).await {
        Ok(user) => user,
        Err(error) => return *error,
    };
    let input = match uploads::parse(&state, request).await {
        Ok(input) => input,
        Err(error) => return *error,
    };
    if crate::runtime::temporary_chat::is_temporary(&input.session_id) {
        return temporary::send(&state, user, input).await;
    }
    admit_chat_input(&state, user, input).await
}

impl ChatRoutes {
    pub(super) async fn terminal_send(
        &self,
        user: AuthUser,
        node: String,
        value: Value,
    ) -> Response {
        let mut input = match parse_chat_request(value) {
            Ok(input) => input,
            Err(error) => return *error,
        };
        if let Err(error) = input.selection.bind_terminal(TerminalNode {
            id: node,
            web_client: None,
        }) {
            return *error;
        }
        admit_chat_input(self, user, input).await
    }

    pub(super) async fn terminal_cancel(&self, owner: &str, session: &str) -> Response {
        match self.stop_owned_chat(owner, session, None, None).await {
            Ok(cancelled) => response(200, json!({"ok":true,"cancelled":cancelled})),
            Err(error) => *error,
        }
    }
}

impl TurnSelection {
    fn bind_terminal(&mut self, node: TerminalNode) -> Result<(), Box<Response>> {
        if !matches!(self.provider.as_deref(), None | Some("jait" | "auto")) {
            return Err(Box::new(response(
                400,
                json!({"error":"CHAT_OPTION_UNSUPPORTED_FOR_PROVIDER"}),
            )));
        }
        if self.swarm_mode
            || self.runtime_mode == Some(crate::providers::contracts::RuntimeMode::FullAccess)
        {
            return Err(Box::new(response(
                400,
                json!({"error":"CHAT_OPTION_UNSUPPORTED_FOR_TERMINAL_NODE"}),
            )));
        }
        self.provider.get_or_insert_with(|| "jait".into());
        self.terminal_node = Some(node);
        Ok(())
    }
}

async fn admit_chat_input(state: &ChatRoutes, user: AuthUser, mut input: ChatBody) -> Response {
    // A turn that carries hidden system text does not need a user message: the reference allows
    // exactly this so an internal continuation can start a turn with no user bubble.
    let carries_notification = input.system_notification.is_some();
    if input.temporary_context.is_some()
        || crate::runtime::temporary_chat::is_temporary(&input.session_id)
        || input.session_id.starts_with("thread-run-")
        || !valid_session(&input.session_id)
        || (input.content.trim().is_empty() && !carries_notification && input.uploads.is_empty())
        || input.content.len() > 32 * 1024
    {
        return response(400, json!({"error":"INVALID_CHAT_REQUEST"}));
    }
    let client_id = client_message_id(&input);
    let can_preload = input.selection.terminal_node.is_none()
        && input.queued_message_id.is_none()
        && input.loop_revision.is_none();
    if !can_preload || client_id.is_some() {
        if let Err(error) = owned_session(state, &user.id, &input.session_id).await {
            return *error;
        }
        // A queued send whose entry already ran is answered before anything else. It neither starts a
        // turn nor joins the queue again, so a client that retries a delivered message gets no duplicate.
        if let Some(id) = input.queued_message_id.clone() {
            match state
                .queue_id_consumed(&user.id, &input.session_id, &id)
                .await
            {
                Ok(Some(false)) => {}
                Ok(Some(true)) => return skipped_queued_send(&id),
                Ok(None) => return response(404, json!({"error":"SESSION_NOT_FOUND"})),
                Err(()) => return auth::internal_error(),
            }
        }
        if let Some(id) = client_id.clone() {
            let taken = state
                .auth
                .with_database(move |db| {
                    // SQLite resolves table names at prepare time, so the table must exist.
                    db.execute_batch(crate::runtime::chat_projection::CLIENT_IDS_SCHEMA)?;
                    let known: bool = db.query_row(
                        "SELECT EXISTS(SELECT 1 FROM messages WHERE id=?1) OR EXISTS(SELECT 1 FROM rust_chat_client_ids WHERE client_id=?1)",
                        [&id],
                        |row| row.get(0),
                    )?;
                    Ok(known)
                })
                .await;
            match taken {
                Ok(false) => {}
                Ok(true) => return response(409, json!({"error":"MESSAGE_ID_ALREADY_EXISTS"})),
                Err(_) => return auth::internal_error(),
            }
        }
        // chat.ts:4233-4237: a continuation built against a stale loop revision is dropped, not failed.
        // The answer is a 202 with no error key, so the sender neither retries nor pauses the loop.
        if let Some(revision) = input.loop_revision.as_ref() {
            let session_id = input.session_id.clone();
            let owner_id = user.id.clone();
            let live = state
                .auth
                .with_database(move |db| {
                    Ok(crate::services::chat_loops::ChatLoopService::new(
                        db,
                        crate::services::chat_loops::LoopRuntime::default(),
                    )
                    .get(&session_id, Some(&owner_id)))
                })
                .await;
            let live = match live {
                Ok(Ok(record)) => record,
                Ok(Err(error)) => {
                    eprintln!("chat loop revision check failed: {error}");
                    None
                }
                Err(_) => return auth::internal_error(),
            };
            let running = live
                .as_ref()
                .is_some_and(|record| record.status == "running");
            if input.system_notification.is_none()
                || !running
                || live.as_ref().map(|record| record.revision) != revision.as_f64()
            {
                return response(202, json!({"ok": true, "skipped": "loop-changed"}));
            }
        }
    }
    let preloaded = if can_preload {
        let session = match preload_chat_session(
            state,
            &user.id,
            &input.session_id,
            input.selection.handoff.is_none(),
            &input.selection.persona,
        )
        .await
        {
            Ok(session) => session,
            Err(error) => return *error,
        };
        if !session.local && !carries_notification {
            let unavailable = || response(503, json!({"error":"REMOTE_NODE_UNAVAILABLE"}));
            let Some(node) = session.paired_node else {
                return unavailable();
            };
            let Some(hub) = state
                .ws_hub
                .as_ref()
                .and_then(|slot| slot.lock().ok()?.clone())
            else {
                return unavailable();
            };
            let Some(client) = hub.web_terminal_client(&user.id, &node).await else {
                return unavailable();
            };
            if let Err(error) = input.selection.bind_terminal(TerminalNode {
                id: node,
                web_client: Some(client),
            }) {
                return *error;
            }
            // Revalidate the session and project under the turn lease, just
            // like a terminal send. Busy device sends cannot enter a local queue.
            None
        } else {
            Some(session)
        }
    } else {
        None
    };
    let lease = match state.try_admit(&user.id, &input.session_id, false) {
        Ok(lease) => lease,
        Err(AdmitError::Busy { chat_turn: true }) if carries_notification => {
            return response(202, json!({"ok": true, "skipped": "already-streaming"}));
        }
        // A send during a chat turn joins the session's queue, as Node's does. A thread turn or a
        // device change still refuses with CHAT_BUSY.
        Err(AdmitError::Busy { chat_turn: true }) if input.selection.terminal_node.is_none() => {
            return state.queue_send(&user.id, &input).await;
        }
        Err(error) => return error.response(),
    };
    let admission = if carries_notification {
        Admission::Synthetic
    } else {
        Admission::Direct
    };
    start_scoped_turn_inner(state, user, input, lease, admission, None, preloaded).await
}

/// How a turn was admitted. A direct send is checked against the queue and claims its entry before
/// it runs. A queue drain has already taken its entry out of the queue.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Admission {
    Direct,
    Synthetic,
    Drained,
    Recovery { attempts: i64 },
}

/// What a direct send did to the queue when it claimed its place to run.
enum Claim {
    MissingSession,
    /// The send's queue id already ran, so no turn starts.
    Consumed,
    /// The send may run. The queue is returned when the claim changed it.
    Claimed(Option<Vec<Value>>),
}

/// What a send that arrived during a turn did with the queue.
enum Queueing {
    MissingSession,
    ProjectChanged,
    Changed,
    Consumed,
    Joined {
        entry: Value,
        queue: Vec<Value>,
        created: bool,
    },
}

impl ChatRoutes {
    pub(crate) async fn admit_profile_relay(&self, relay: DirectRelay) -> Result<(), &'static str> {
        let lease = self
            .try_admit(&relay.user.id, &relay.session, false)
            .map_err(|_| "Direct chat is busy or unavailable.")?;
        let mut input =
            parse_chat_request(json!({"sessionId":relay.session,"content":relay.prompt}))
                .map_err(|_| "Invalid direct message.")?;
        input.selection.provider = Some(relay.agent.provider_id.clone());
        input.selection.model = relay.agent.model.clone();
        input.selection.handoff = relay.grant.clone();
        let cancel = relay.cancellation.clone();
        let user = relay.user.clone();
        let result = tokio::select! {biased;
            ()=cancel.wait_cancelled()=>return Err("Cancelled"),
            response=start_scoped_turn(self,user,input,lease,Admission::Direct,Some(relay))=>response,
        };
        if result.status() == axum::http::StatusCode::OK {
            // The profile chat is a separate session. Its subscribers get
            // persisted events, never the source tool's private response.
            tokio::spawn(async move {
                let mut stream = result.into_body().into_data_stream();
                while let Some(Ok(_)) = stream.next().await {}
            });
            Ok(())
        } else {
            Err("The agent's direct chat could not start a turn.")
        }
    }
}

/// Resolve the execution node that governs a chat's Auto candidates. A project
/// chat always uses the project's recorded node (never personal metadata);
/// a personal chat uses `metadata.chat.nodeId`. Missing, blank, or malformed
/// values fall back to the gateway exactly like `resolveChatNodeId`.
fn resolve_auto_chat_node(
    project_id: Option<&str>,
    project_node: Option<&str>,
    metadata: Option<&str>,
) -> String {
    let nonempty = |value: Option<&str>| {
        value
            .map(str::trim)
            .filter(|node| !node.is_empty())
            .map(str::to_owned)
    };
    if project_id.is_some_and(|id| !id.is_empty()) {
        return nonempty(project_node).unwrap_or_else(|| "gateway".to_owned());
    }
    let personal = metadata
        .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
        .and_then(|meta| {
            meta.pointer("/chat/nodeId")
                .and_then(Value::as_str)
                .map(str::to_owned)
        });
    nonempty(personal.as_deref()).unwrap_or_else(|| "gateway".to_owned())
}

/// Read the owning project's node through the same access check used by the
/// authenticated routes, then apply the shared Auto node rule.
async fn auto_chat_node(
    state: &ChatRoutes,
    owner: &str,
    session: &SessionRecord,
) -> Result<String, Box<Response>> {
    if session.project_id.is_none() {
        return Ok(resolve_auto_chat_node(
            None,
            None,
            session.metadata.as_deref(),
        ));
    }
    let project_id = session.project_id.clone().unwrap_or_default();
    let owner = owner.to_owned();
    let project = state
        .auth
        .with_database(move |db| {
            Ok(crate::services::projects::ProjectService::new(db)
                .get_accessible(&project_id, &owner)?)
        })
        .await
        .map_err(|_| Box::new(auth::internal_error()))?;
    let project_node = project.and_then(|project| project.node_id);
    Ok(resolve_auto_chat_node(
        session.project_id.as_deref(),
        project_node.as_deref(),
        session.metadata.as_deref(),
    ))
}

/// Route only an explicit Auto request, after admission and local session
/// checks. An interrupted or failed decision starts no provider and records
/// no message. The ordinary factory still enforces the chosen account's
/// availability, model configuration and the original turn's tool limits.
async fn route_auto(
    state: &ChatRoutes,
    owner: &str,
    session: &SessionRecord,
    task: &str,
    selection: &mut TurnSelection,
    thread: bool,
    remote_node: Option<&str>,
    paired: Option<crate::runtime::auto_provider::Paired<'_>>,
    allow_reuse: bool,
) -> Result<(), Box<Response>> {
    use crate::{runtime::auto_provider, services::jait_models::JaitBackend};
    let Some(runtime) = &state.auto_provider else {
        return Err(Box::new(response(
            503,
            json!({"error":"Provider registry unavailable"}),
        )));
    };
    let uid = owner.to_owned();
    let settings = state
        .auth
        .with_database(move |db| Ok(UserService::new(db).get_settings(&uid)?))
        .await
        .map_err(|_| Box::new(auth::internal_error()))?;
    let keys = settings.api_keys.into_iter().collect();
    let meta: Value = serde_json::from_str(session.metadata.as_deref().unwrap_or("{}"))
        .map_err(|_| Box::new(auth::internal_error()))?;
    let native_only = selection.handoff.is_some()
        || selection.ask_mode
        || (remote_node.is_some() && paired.is_none())
        || meta["branch"]["kind"] == "question"
        || meta.get("todoDelivery").is_some()
        || meta.get("teamDelivery").is_some();
    let request = auto_provider::Request {
        owner,
        keys: &keys,
        task,
        native_only,
        paired,
        thread_backend: if thread {
            JaitBackend::parse(&settings.jait_backend)
        } else {
            None
        },
        conversation: Some(auto_provider::Conversation {
            id: session.id.clone(),
            // TS scope: [chatMode, requestRuntimeMode, personaProfile?.id].
            mode: serde_json::to_string(&json!([
                meta.get("chatMode"),
                selection.runtime_mode.map(|mode| match mode {
                    crate::providers::contracts::RuntimeMode::FullAccess => "full-access",
                    crate::providers::contracts::RuntimeMode::Supervised => "supervised",
                }),
                selection.persona.id(),
            ]))
            .unwrap_or_default(),
            allow_reuse: allow_reuse && meta["branch"]["kind"] != "question",
        }),
        signal: None,
        usage: Some(state.auth.provider_usage.clone()),
    };
    let choice = tokio::time::timeout(
        Duration::from_secs(90),
        auto_provider::route(runtime, request),
    )
    .await
    .unwrap_or(Err(
        "Auto selection timed out. Retry or select a provider manually.",
    ))
    .map_err(|details| {
        Box::new(response(
            400,
            json!({"error":"AUTO_SELECTION_FAILED","details":details}),
        ))
    })?;
    // A provider or credential change during routing invalidates the choice.
    let uid = owner.to_owned();
    let same_settings = state
        .auth
        .with_database(move |db| {
            let current = UserService::new(db).get_settings(&uid)?;
            Ok(current.jait_backend == settings.jait_backend
                && current
                    .api_keys
                    .into_iter()
                    .collect::<std::collections::HashMap<_, _>>()
                    == keys)
        })
        .await
        .map_err(|_| Box::new(auth::internal_error()))?;
    if !same_settings {
        return Err(Box::new(response(
            409,
            json!({"error":"AUTO_SELECTION_FAILED","details":"Provider settings changed during selection."}),
        )));
    }
    selection.routed_label = Some(choice.provider_label.clone());
    selection.provider = Some(choice.provider);
    selection.model = Some(choice.model);
    selection.routed_backend = choice.backend;
    selection.operator_acp = false;
    Ok(())
}

/// Runs an admitted chat turn and returns its event stream. Dropping the stream does not stop the
/// turn: delivery failures are recorded, and the turn still completes and is persisted.
async fn start_turn(
    state: &ChatRoutes,
    user: AuthUser,
    input: ChatBody,
    lease: TurnLease,
    admission: Admission,
) -> Response {
    start_scoped_turn(state, user, input, lease, admission, None).await
}

struct PreloadedChatSession {
    session: SessionRecord,
    local: bool,
    paired_node: Option<String>,
    saved_runtime_mode: Option<String>,
    resolved_persona: Option<Result<persona::Choice, (u16, Value)>>,
}

async fn preload_chat_session(
    state: &ChatRoutes,
    owner: &str,
    session: &str,
    load_runtime_mode: bool,
    persona_choice: &persona::Choice,
) -> Result<PreloadedChatSession, Box<Response>> {
    let owner = owner.to_owned();
    let session = session.to_owned();
    let choice = persona_choice.clone();
    match state
        .auth
        .with_read_database(move |db| {
            let session_rec = SessionService::new(db)
                .get(&session, Some(&owner))?
                .filter(|session| session.status.as_deref() == Some("active"));
            let Some(session_rec) = session_rec else {
                return Ok(None);
            };
            let local = session_rec.allows_local_execution(db, &owner)?;
            let saved_runtime_mode = if local && load_runtime_mode {
                saved_chat_mode(db, &owner, &session)?
            } else {
                None
            };
            let resolved_persona = if local {
                Some(persona::resolve_on_db(db, &owner, &session_rec, &choice)?)
            } else {
                None
            };
            let paired_node = if !local
                && choice.omitted()
                && let Some(node) =
                    super::terminal_chat::terminal_session_node(db, &session_rec, &owner)?
                && matches!(
                    persona::resolve_on_db(db, &owner, &session_rec, &choice)?,
                    Ok(persona::Choice::Inherit)
                ) {
                Some(node)
            } else {
                None
            };
            Ok(Some(PreloadedChatSession {
                session: session_rec,
                local,
                paired_node,
                saved_runtime_mode,
                resolved_persona,
            }))
        })
        .await
    {
        Ok(Some(preloaded)) => Ok(preloaded),
        Ok(None) => Err(Box::new(response(
            404,
            json!({"error":"SESSION_NOT_FOUND"}),
        ))),
        Err(_) => Err(Box::new(auth::internal_error())),
    }
}

async fn start_scoped_turn(
    state: &ChatRoutes,
    user: AuthUser,
    input: ChatBody,
    lease: TurnLease,
    admission: Admission,
    relay: Option<DirectRelay>,
) -> Response {
    start_scoped_turn_inner(state, user, input, lease, admission, relay, None).await
}

async fn start_scoped_turn_inner(
    state: &ChatRoutes,
    user: AuthUser,
    mut input: ChatBody,
    lease: TurnLease,
    admission: Admission,
    relay: Option<DirectRelay>,
    preloaded: Option<PreloadedChatSession>,
) -> Response {
    let client_id = client_message_id(&input);
    let owner = user.id.clone();
    let terminal_node = input
        .selection
        .terminal_node
        .as_ref()
        .map(|target| target.id.clone());
    let (session, saved_runtime_mode, preloaded_persona) = if let Some(node) = terminal_node.clone()
    {
        let id = input.session_id.clone();
        let owner = owner.clone();
        let lookup = state
            .auth
            .with_read_database(move |db| {
                let Some(session) = SessionService::new(db).get(&id, Some(&owner))? else {
                    return Ok(None);
                };
                Ok(
                    super::terminal_chat::terminal_session_matches(db, &session, &owner, &node)?
                        .then_some(session),
                )
            })
            .await;
        match lookup {
            Ok(Some(session)) => (session, None, None),
            Ok(None) => return response(404, json!({"error":"SESSION_NOT_FOUND"})),
            Err(_) => return auth::internal_error(),
        }
    } else {
        match preloaded {
            Some(preloaded) => {
                if !preloaded.local {
                    return response(503, json!({"error":"REMOTE_NODE_UNAVAILABLE"}));
                }
                (
                    preloaded.session,
                    preloaded.saved_runtime_mode,
                    preloaded.resolved_persona,
                )
            }
            None => match local_turn_session_and_mode(
                state,
                &user.id,
                &input.session_id,
                input.selection.handoff.is_none(),
            )
            .await
            {
                Ok((session, saved_mode)) => (session, saved_mode, None),
                Err(error) => return *error,
            },
        }
    };
    let project_root = session
        .project_path
        .as_ref()
        .map(PathBuf::from)
        .unwrap_or_else(|| state.project_root.clone());
    if input.selection.terminal_node.is_none() && !project_root.is_absolute() {
        return response(409, json!({"error":"SESSION_PROJECT_ROOT_INVALID"}));
    }
    if let Some(source) = &relay
        && (source.root != project_root || source.project != session.project_id)
    {
        return response(409, json!({"error":"SESSION_PROJECT_CHANGED"}));
    }
    if let Some(scope) = &input.admission_scope
        && (session.project_id != scope.project_id
            || project_root.as_path() != std::path::Path::new(&scope.project_root))
    {
        return response(409, json!({"error":"SESSION_PROJECT_CHANGED"}));
    }
    if let Some(resolved) = preloaded_persona {
        match resolved {
            Ok(choice) => persona::apply_resolved(&session.id, choice, &mut input.selection),
            Err((status, body)) => return response(status, body),
        }
    } else if input.selection.terminal_node.is_none()
        && let Err(error) = persona::apply(state, &user.id, &session, &mut input.selection).await
    {
        return *error;
    }
    if let Some(guard) = input.controlled.clone() {
        let (who, id) = (user.id.clone(), session.id.clone());
        if !guard.matches(&id, &input.selection)
            || !matches!(
                state
                    .auth
                    .with_read_database(move |db| Ok(guard.current(db, &who, &id)))
                    .await,
                Ok(true)
            )
        {
            return response(409, json!({"error":"CHAT_DESTINATION_CHANGED"}));
        }
    }
    // Human sends extend the ACP CLI idle lease. Synthetic notifications, queued drains and
    // recovery must not, matching the TypeScript route's guard.
    if admission == Admission::Direct {
        state.factory.record_user_message(&input.session_id);
    }
    // Resolve the turn's provider posture. A stored team handoff owns its thread's posture;
    // otherwise an explicit request choice wins over the session's saved preference, then the
    // owner's default. Missing settings fall back to supervised.
    let explicit_runtime_mode = input.selection.runtime_mode;
    let saved_runtime_mode = if input.selection.handoff.is_some() {
        None
    } else {
        saved_runtime_mode
    };
    let resolved_runtime_mode = match &input.selection.handoff {
        _ if terminal_node.is_some() => crate::providers::contracts::RuntimeMode::Supervised,
        Some(grant) if grant.requires_supervision() => {
            crate::providers::contracts::RuntimeMode::Supervised
        }
        Some(_) => crate::providers::contracts::RuntimeMode::FullAccess,
        None => explicit_runtime_mode
            .or(match saved_runtime_mode.as_deref() {
                Some("full-access") => Some(crate::providers::contracts::RuntimeMode::FullAccess),
                Some("supervised") => Some(crate::providers::contracts::RuntimeMode::Supervised),
                _ => None,
            })
            .unwrap_or(crate::providers::contracts::RuntimeMode::Supervised),
    };
    // Persist an explicit choice, as the reference does, except for synthetic notifications,
    // queued messages and team-profile turns, whose posture comes from their own authority.
    if terminal_node.is_none()
        && !matches!(admission, Admission::Recovery { .. })
        && let (Some(mode), None, None, None) = (
            explicit_runtime_mode,
            &input.selection.handoff,
            &input.system_notification,
            &input.queued_message_id,
        )
    {
        let wire = match mode {
            crate::providers::contracts::RuntimeMode::FullAccess => "full-access",
            crate::providers::contracts::RuntimeMode::Supervised => "supervised",
        };
        let session_id = session.id.clone();
        let saved = state
            .auth
            .with_database(move |db| {
                let entries = serde_json::Map::from_iter([(
                    "chat.providerRuntimeMode".to_owned(),
                    Value::String(wire.to_owned()),
                )]);
                Ok(SessionStateService::new(db).set(&session_id, &entries)?)
            })
            .await;
        if saved.is_err() {
            return auth::internal_error();
        }
    }
    input.selection.runtime_mode = Some(resolved_runtime_mode);
    let loop_at_start = crate::services::chat_loops::read_chat_loop(session.metadata.as_deref());
    let reply_project = session.project_id.clone();
    let reply_path = session.project_path.clone();
    let team_at_start = input.selection.handoff.is_some()
        || crate::services::team_chat::read_team_work(session.metadata.as_deref()).is_some();
    if input.background_terminal_continuation && loop_at_start.is_some() {
        return response(202, json!({"ok": true, "skipped": "loop-changed"}));
    }
    if let Some(revision) = input.loop_revision.as_ref()
        && !loop_at_start.as_ref().is_some_and(|state| {
            state.status == "running" && Some(state.revision) == revision.as_f64()
        })
    {
        return response(202, json!({"ok": true, "skipped": "loop-changed"}));
    }
    // Reference chat.ts:4497: a goal loop turn is timed from here so the loop can
    // record how long the turn took once it finishes.
    let loop_turn_started = std::time::Instant::now();
    let cancellation = lease.cancellation.clone();
    if input.selection.provider.as_deref() == Some("auto") {
        let task = input
            .system_notification
            .as_deref()
            .unwrap_or(&input.content);
        let node = if let Some(node) = terminal_node.clone() {
            node
        } else {
            match auto_chat_node(state, &user.id, &session).await {
                Ok(node) => node,
                Err(error) => return *error,
            }
        };
        let remote_node = (node != "gateway").then_some(node.as_str());
        let hub = state
            .ws_hub
            .as_ref()
            .and_then(|slot| slot.lock().ok()?.clone());
        let accounts = state.provider_directory.as_ref();
        let paired = match (remote_node, hub.as_deref(), accounts) {
            (Some(node), Some(hub), Some(accounts)) if input.selection.terminal_node.is_none() => {
                Some(crate::runtime::auto_provider::Paired {
                    node,
                    hub,
                    accounts,
                })
            }
            _ => None,
        };
        let routed = tokio::select! {biased;
            _=cancellation.wait_cancelled()=>return response(409,json!({"error":"CHAT_CANCELLED"})),
            routed=route_auto(state,&user.id,&session,task,&mut input.selection,false,remote_node,paired,input.system_notification.is_none() && input.uploads.is_empty())=>routed,
        };
        if let Err(error) = routed {
            return *error;
        }
    } else {
        crate::runtime::auto_provider::forget_auto_conversation(&user.id, &session.id);
    }
    let mut prepared = tokio::select! {biased;
        _=cancellation.wait_cancelled()=>return response(409,json!({"error":"CHAT_CANCELLED"})),
        result=tokio::time::timeout(Duration::from_secs(10),state.factory.prepare(user.clone(),session,input.selection.clone()))=>match result{
            Ok(Ok(prepared))=>prepared,
            Ok(Err(PrepareError::Refused{status,code}))=>return response(status,json!({"error":code})),
            _=>return response(503,json!({"error":"CHAT_CONFIGURATION_UNAVAILABLE"})),
        },
    };
    let selection =
        match RestartSelection::encode(&input.selection, input.background_terminal_continuation) {
            Ok(selection) => selection,
            Err(_) => return auth::internal_error(),
        };
    let attempts = match admission {
        Admission::Recovery { attempts } => attempts,
        _ => 0,
    };
    let display_segments = input.display_segments.clone();
    let store = match SqliteTurnStore::new(
        state.auth.clone(),
        user.id.clone(),
        input.session_id.clone(),
    )
    .map(|store| {
        let store = store
            .with_events(state.events.clone())
            .with_database_owner(state.active.database_owner.clone())
            .with_turn()
            .with_request_context(
                input.queued_message_id.clone(),
                input.uploads.len(),
                state.session_events.clone(),
            )
            .with_chat_activity(state.user_events.clone())
            .with_submission(input.controlled.clone())
            .with_persona(input.selection.persona.clone());
        if (admission == Admission::Synthetic && !input.background_terminal_continuation)
            || relay.is_some()
        {
            // Ordinary send recovery cannot safely replay work tied to its source.
            store
        } else {
            let store = store
                .with_client_message_id(client_id)
                .with_display_segments(display_segments)
                .with_project_activity(state.project_activity.clone());
            if input.selection.terminal_node.is_some() {
                // A restart cannot reauthorize a new terminal turn on the device.
                store
            } else {
                store.with_recovery(selection, attempts, cancellation.clone())
            }
        }
    }) {
        Ok(store) => store,
        Err(_) => return auth::internal_error(),
    };
    let context = ToolExecutionContext {
        user_id: user.id,
        session_id: input.session_id.clone(),
        action_id: uuid::Uuid::new_v4().to_string(),
        project_root,
        origin: ExecutionOrigin::Agent,
        runtime_mode: if let Some(grant) = &input.selection.handoff {
            grant.executor_runtime_mode()
        } else {
            resolved_runtime_mode.into()
        },
        cancellation: cancellation.clone(),
        on_output: None,
        on_nested_event: None,
    };
    let check_empty_queue = terminal_node.is_none()
        && relay.is_none()
        && admission == Admission::Direct
        && input.controlled.is_none()
        && input.queued_message_id.is_none();
    // Combine turn readiness check, history load, and empty-queue check into one read-pool hop.
    enum TurnPreflight {
        NeedsInit,
        ReadinessErr,
        HistoryErr,
        Ready {
            history: crate::runtime::chat_turn::TurnHistory<crate::runtime::chat_turn::TurnEvent>,
            queue_empty: bool,
        },
    }
    let max_history_bytes = prepared.config.max_history_bytes;
    let preflight_owner = owner.clone();
    let preflight_session = input.session_id.clone();
    let preflight = state
        .auth
        .with_read_database(move |db| {
            let tx = db.unchecked_transaction()?;
            match chat_store::check_turn_ready_on_db(&tx, &preflight_owner, &preflight_session) {
                Ok(chat_store::TurnReadiness::NeedsInit) => {
                    return Ok(TurnPreflight::NeedsInit);
                }
                Ok(chat_store::TurnReadiness::Ok) => {}
                Err(error) => {
                    eprintln!("[chat_store] turn readiness check failed: {error}");
                    return Ok(TurnPreflight::ReadinessErr);
                }
            }
            let history = match chat_store::load_history_on_db(
                &tx,
                &preflight_owner,
                &preflight_session,
                Some(max_history_bytes),
            ) {
                Ok(history) => history,
                Err(_) => return Ok(TurnPreflight::HistoryErr),
            };
            let queue_empty = if check_empty_queue {
                chat_queue::read(&tx, &preflight_session)?.0.is_empty()
            } else {
                false
            };
            Ok(TurnPreflight::Ready {
                history,
                queue_empty,
            })
        })
        .await;
    let (mut admitted, preflight_queue_empty) = match preflight {
        Ok(TurnPreflight::Ready {
            history,
            queue_empty,
        }) => {
            let admitted = match state.manager.prepare_with_loaded_history(
                &prepared.config,
                &store,
                &context,
                history,
            ) {
                Ok(admitted) => admitted,
                Err(SessionTurnError::SessionBusy) => {
                    return response(409, json!({"error":"CHAT_BUSY"}));
                }
                Err(SessionTurnError::Turn(TurnError::Cancelled)) => {
                    return response(409, json!({"error":"CHAT_CANCELLED"}));
                }
                Err(_) => return response(503, json!({"error":"CHAT_ADMISSION_UNAVAILABLE"})),
            };
            (admitted, queue_empty)
        }
        Ok(TurnPreflight::ReadinessErr) => {
            return response(503, json!({"error":"CHAT_STREAM_CAPACITY_UNAVAILABLE"}));
        }
        Ok(TurnPreflight::HistoryErr) => {
            return response(503, json!({"error":"CHAT_ADMISSION_UNAVAILABLE"}));
        }
        Ok(TurnPreflight::NeedsInit) | Err(_) => {
            if store.check_turn_ready().await.is_err() {
                return response(503, json!({"error":"CHAT_STREAM_CAPACITY_UNAVAILABLE"}));
            }
            let admitted = match state
                .manager
                .prepare(&prepared.config, &store, &context)
                .await
            {
                Ok(admitted) => admitted,
                Err(SessionTurnError::SessionBusy) => {
                    return response(409, json!({"error":"CHAT_BUSY"}));
                }
                Err(SessionTurnError::Turn(TurnError::Cancelled)) => {
                    return response(409, json!({"error":"CHAT_CANCELLED"}));
                }
                Err(_) => return response(503, json!({"error":"CHAT_ADMISSION_UNAVAILABLE"})),
            };
            (admitted, false)
        }
    };
    if !input.uploads.is_empty() {
        match upload_event(state, input.uploads.clone(), input.content.clone()).await {
            Ok(event) => admitted.upload_event = Some(event),
            Err(refusal) => return refusal,
        }
    }
    let turn_content = input
        .system_notification
        .as_deref()
        .unwrap_or(&input.content);
    if admitted
        .validate_user_content(turn_content, prepared.config.max_history_bytes)
        .is_err()
    {
        return response(503, json!({"error":"CHAT_ADMISSION_UNAVAILABLE"}));
    }
    // The claim is the last check before the turn starts, so a refused send keeps its queue entry.
    if let Some(source) = relay {
        if !matches!(
            state
                .auth
                .with_database(move |db| Ok(source.valid(db)?))
                .await,
            Ok(true)
        ) {
            return response(409, json!({"error":"DIRECT_CHAT_CHANGED"}));
        }
    } else if terminal_node.is_none()
        && admission == Admission::Direct
        && input.controlled.is_none()
        && !preflight_queue_empty
    {
        match state
            .claim_send(
                &owner,
                &input.session_id,
                input.queued_message_id.as_deref(),
                &input.content,
                &input.uploads,
                input.selection.persona.id(),
            )
            .await
        {
            Ok(Claim::MissingSession) => {
                return response(404, json!({"error":"SESSION_NOT_FOUND"}));
            }
            Ok(Claim::Claimed(queue)) => {
                if let Some(queue) = queue {
                    state.publish_queue(&owner, &input.session_id, &queue);
                }
            }
            Ok(Claim::Consumed) => {
                return skipped_queued_send(input.queued_message_id.as_deref().unwrap_or_default());
            }
            Err(()) => return auth::internal_error(),
        }
    }
    // Keep the previous failure visible if preparation or capacity checks fail.
    state.events.clear_failure(&input.session_id);
    let acp = prepared.steering.is_some();
    let usage_model = prepared.config.model.clone();
    let usage_provider = input
        .selection
        .provider
        .as_deref()
        .map(provider_type_from_id)
        .unwrap_or(if acp { "Unknown" } else { "jait" })
        .to_owned();
    let store = if acp {
        store.with_immediate_stream_writes()
    } else {
        store
    };
    let capacity = if acp {
        ACP_LIVE_QUEUE_FRAMES
    } else {
        state.limits.channel_capacity
    };
    let (sender, receiver) = mpsc::channel(capacity);
    if admission == Admission::Synthetic {
        let start =
            crate::runtime::chat_store::synthetic_request_frame(input.system_notice.as_deref());
        // The channel is open and empty, so this frame precedes provider output.
        sender
            .try_send(LiveFrame {
                data: format!("data: {start}\n\n"),
                _bytes: None,
            })
            .expect("empty chat channel");
    }
    // The terminal frame has its own bounded slot, so a full token channel
    // cannot discard completion/error after cancellation.
    let (terminal_sender, terminal_receiver) = ChatStreamEnd::channel();
    let serial = Arc::new(tokio::sync::Mutex::new(()));
    let (steering, native_input) = if let Some(sender) = prepared.steering.take() {
        (SteeringSender::Acp(sender), None)
    } else {
        let (sender, input) = mpsc::channel(16);
        (SteeringSender::Native(sender), Some(input))
    };
    let flags = StreamFlags {
        persists_steering_in_turn: native_input.is_some(),
        acp_live: acp.then(|| AcpLiveStream {
            terminal: terminal_sender.clone(),
            bytes: Arc::new(Semaphore::new(
                ACP_LIVE_QUEUE_BYTES.max(state.limits.event_bytes),
            )),
        }),
        ..StreamFlags::default()
    };
    lease.start_streaming(
        admission,
        store.turn_id().expect("admitted durable chat turn"),
        ReceiptStream {
            sender: sender.downgrade(),
            serial: serial.clone(),
            flags: flags.clone(),
        },
        Some(steering),
    );
    let ws_session_events = state
        .session_events
        .clone()
        .map(|sink| (sink, owner.clone(), input.session_id.clone()));
    let sink = event_sink(
        sender.clone(),
        cancellation.clone(),
        state.limits.clone(),
        store.clone(),
        serial.clone(),
        flags.clone(),
        ws_session_events.clone(),
    );
    let batch_sink = event_batch_sink(
        sender.clone(),
        cancellation.clone(),
        state.limits.clone(),
        store.clone(),
        serial.clone(),
        flags.clone(),
        ws_session_events,
    );
    let manager = state.manager.clone();
    let events = state.events.clone();
    let drain = state.clone();
    let session_id = input.session_id;
    tokio::spawn(async move {
        let _lease = lease;
        let task = input.content.clone();
        // chat.ts:4558-4562: an internal continuation is the turn's user message, while only the
        // optional notice becomes a visible row. The hidden text never renders as a user bubble.
        let synthetic = input.system_notification.is_some().then(|| {
            crate::runtime::chat_sessions::SyntheticUser {
                notice: input.system_notice.clone(),
            }
        });
        let user_content = input.system_notification.unwrap_or(input.content);
        let store = if let Some(skills) = &drain.turn_skills
            && let Some(loaded) = crate::runtime::chat_turn::bounded(
                skills.load(
                    &drain.auth,
                    &context.user_id,
                    input.selection.persona.id(),
                    &task,
                    &cancellation,
                ),
                &cancellation,
                admitted.deadline(),
            )
            .await
            .ok()
            .flatten()
        {
            admitted.add_system_context(
                loaded.block,
                Some(loaded.card),
                &task,
                prepared.config.max_history_bytes,
            );
            store.with_skill_context()
        } else {
            store
        };
        let sink_ptr = Arc::as_ptr(&sink) as *const () as usize;
        let result = ACTIVE_BATCH_SINK
            .scope(
                ScopedBatchSink {
                    sink_ptr,
                    batch: batch_sink,
                },
                manager.run_prepared(
                    SessionTurn {
                        config: prepared.config,
                        provider: &*prepared.provider,
                        tools: &*prepared.tools,
                        store: &store,
                        context: &context,
                        user_content,
                        synthetic,
                        sink,
                    },
                    admitted,
                    native_input,
                ),
            )
            .await;
        let _serial = serial.lock().await;
        flags.closed.store(true, Ordering::Release);
        if result.is_err() && _lease.interrupted_by_shutdown.load(Ordering::Acquire) {
            // Cancellation can arrive through a provider or tool error. Leave the durable
            // turn open for restart recovery and signal only the live client here.
            let terminal = json!({"type":"done","session_id":session_id,"cancelled":true,"prompt_count":null,"remaining_prompts":null});
            terminal_sender.send(terminal);
            return;
        }
        for queued_id in _lease.take_undelivered_steering() {
            let frame = json!({"type":"steering.undelivered","queuedMessageId":queued_id});
            let encoded = frame.to_string();
            if let Err(error) = store
                .append_stream_event_serialized(frame, encoded.clone(), None)
                .await
            {
                eprintln!(
                    "[chat] undelivered steering could not be persisted (session={session_id}): {error}"
                );
                flags.stream_failed.store(true, Ordering::Release);
                break;
            }
            if !flags.delivery_failed.load(Ordering::Acquire) {
                let data = format!("data: {encoded}\n\n");
                if flags.reserve_frame(&drain.limits, data.len()) {
                    flags
                        .deliver_live(&sender, data, drain.limits.send_timeout)
                        .await;
                } else {
                    flags.detach_live();
                }
            }
        }
        let has_timed_out_tools = flags.has_timed_out_tools.load(Ordering::Acquire);
        let event = if flags.stream_failed.load(Ordering::Acquire) {
            json!({"type":"error","message":"Chat stream could not be persisted"})
        } else {
            match &result {
                Ok(outcome) => {
                    json!({"type":"done","session_id":session_id,"prompt_count":null,"remaining_prompts":null,"rounds":outcome.rounds,"has_timed_out_tools":has_timed_out_tools})
                }
                Err(SessionTurnError::Turn(TurnError::Cancelled)) => {
                    json!({"type":"done","session_id":session_id,"cancelled":true,"prompt_count":null,"remaining_prompts":null})
                }
                Err(SessionTurnError::Turn(TurnError::RoundLimit)) => {
                    // The client uses this terminal frame to offer Continue.
                    json!({"type":"done","session_id":session_id,"hit_max_rounds":true,"prompt_count":null,"remaining_prompts":null,"has_timed_out_tools":has_timed_out_tools})
                }
                Err(error) => public_error_event(error),
            }
        };
        let usage = result.as_ref().ok().and_then(|outcome| outcome.usage_summary.as_ref())
            .filter(|_| event["type"] == "done")
            .map(|summary| json!({"provider":usage_provider,"model":usage_model,"usageSummary":summary}));
        // Dropping the lease also cancels the token on normal completion.
        let failed = !cancellation.is_cancelled()
            && !team_at_start
            && !flags.stream_failed.load(Ordering::Acquire)
            && result.as_ref().is_err_and(notifiable_turn_error);
        let persisted = store.finish_turn(event, Box::new(_lease), usage).await;
        // A goal created during this turn also participates in settlement.
        // Compare the saved state even when there was no goal at turn start.
        let ordinary_turn = {
            let loop_error = match &result {
                Ok(_) | Err(SessionTurnError::Turn(TurnError::Cancelled)) => None,
                Err(error) => Some(public_error(error)),
            };
            let loop_cancelled =
                matches!(&result, Err(SessionTurnError::Turn(TurnError::Cancelled)));
            let loop_summary = match &result {
                Ok(outcome) => {
                    // finish_turn retains at most 4000 UTF-16 units. Bound the
                    // copy sent to the database worker even for long replies.
                    let start = outcome
                        .content
                        .char_indices()
                        .rev()
                        .nth(3999)
                        .map_or(0, |(index, _)| index);
                    Some(outcome.content[start..].to_owned())
                }
                _ => None,
            };
            let loop_duration_ms = loop_turn_started.elapsed().as_secs_f64() * 1000.0;
            // `chat-loops.ts:480`: the loop only waits while a blocking question is open. The
            // waits live in their own task, so the turn end reads one snapshot.
            let waits = match &drain.session_waits {
                Some(waits) => waits.snapshot().await.unwrap_or_default(),
                None => Vec::new(),
            };
            let session_waits: Vec<&crate::services::session_waits::SessionWait> = waits
                .iter()
                .filter(|wait| String::from_utf16_lossy(&wait.session_id.0) == session_id)
                .collect();
            let is_question = |wait: &&crate::services::session_waits::SessionWait| {
                matches!(
                    wait.kind,
                    crate::services::session_waits::SessionWaitKind::Question
                )
            };
            let blocking_question = session_waits
                .iter()
                .any(|wait| wait.blocking && is_question(wait));
            let question_wait = session_waits.iter().any(is_question);
            let loop_session = session_id.clone();
            let loop_owner = owner.clone();
            let loop_runtime = drain.loop_runtime();
            let before_turn = loop_at_start.clone();
            // The loop is attached to the session. A goal set or replaced inside
            // this turn must advance too, and an unchanged paused goal stays paused.
            // The read is owner-scoped, so a goal cannot advance under a
            // different owner than the one that started this turn.
            let settlement = drain
                .auth
                .with_database(move |db| {
                    let service =
                        crate::services::chat_loops::ChatLoopService::new(db, loop_runtime);
                    let current = match service.get(&loop_session, Some(&loop_owner)) {
                        Ok(Some(current)) => current,
                        Ok(None) => return Ok(Ok(None)),
                        Err(error) => return Ok(Err(error)),
                    };
                    if before_turn.as_ref().is_some_and(|before| {
                        before.status != "running"
                            && before.id == current.id
                            && before.revision == current.revision
                    }) {
                        return Ok(Ok(None));
                    }
                    let finished = service.finish_selected_turn(
                        &loop_session,
                        Some(&loop_owner),
                        current,
                        loop_error,
                        loop_cancelled,
                        Some(loop_duration_ms),
                        loop_summary.as_deref(),
                        blocking_question,
                    );
                    let state = match finished {
                        Ok(Some(state)) => state,
                        Ok(None) => return Ok(Ok(None)),
                        Err(error) => return Ok(Err(error)),
                    };
                    let pause = service.verification_pause(&loop_session, &loop_owner, &state)?;
                    Ok(Ok(Some((state, pause))))
                })
                .await;
            let ordinary = matches!(&settlement, Ok(Ok(None)));
            let finished_loop_state = match settlement {
                Ok(Ok(state)) => state,
                Ok(Err(error)) => {
                    eprintln!("chat loop finish failed: {error}");
                    None
                }
                Err(error) => {
                    eprintln!("chat loop finish failed: {error}");
                    None
                }
            };
            // Reference chat.ts:6453-6462: a goal-loop turn sends an attention
            // notification instead of the completion notification.
            if let (Some((state, verification_pause)), Some(attention)) =
                (finished_loop_state, drain.loop_attention.as_ref())
            {
                let summary = String::from_utf16_lossy(&state.summary.0);
                let title = match state.status.as_str() {
                    "error" => Some("Loop stopped"),
                    "paused" if verification_pause.is_some() => Some("Loop verification paused"),
                    "paused" if !loop_cancelled && summary.starts_with("Turn budget spent") => {
                        Some("Loop turn budget spent")
                    }
                    "waiting" if !question_wait => Some("Loop needs your answer"),
                    _ => None,
                };
                if let Some(title) = title {
                    attention(crate::runtime::chat_completion::LoopAttention {
                        owner: owner.clone(),
                        session: session_id.clone(),
                        title: title.to_owned(),
                        body: summary,
                        verification_pause,
                    });
                }
            }
            ordinary
        };
        use crate::runtime::chat_completion::ChatResult;
        let completed = match (result, persisted.as_ref()) {
            (Ok(outcome), Ok(event))
                if ordinary_turn && !team_at_start && event["type"] == "done" =>
            {
                Some(ChatResult::Reply {
                    task,
                    content: outcome.content,
                    model: prepared.notification_model,
                    profile_selected: input.selection.persona.id().is_some(),
                })
            }
            (Err(_), Ok(event)) if failed && ordinary_turn && event["type"] == "error" => {
                Some(ChatResult::Failed)
            }
            _ => None,
        };
        let terminal = match persisted {
            Ok(_) if flags.delivery_failed.load(Ordering::Acquire) => {
                json!({"type":"replay_required"})
            }
            Ok(event) => event,
            Err(_) => {
                let failure =
                    json!({"type":"error","message":"Chat stream could not be persisted"});
                events.publish_failure(&session_id, &context.user_id, failure.to_string());
                failure
            }
        };
        terminal_sender.send(terminal);
        drop(sender);
        // Poll the notification first so its queue lookup precedes the drain.
        // Slow summarization or push delivery must not hold up the next turn.
        let notify = async {
            // Each finished command can start its own follow-up. Keep those replies in chat
            // without sending a separate completion alert for each background command.
            if let (Some(result), Some(completion), Some(turn_id)) =
                (completed, &drain.completion, store.turn_id())
                && !input.background_terminal_continuation
            {
                completion(crate::runtime::chat_completion::CompletedChatTurn {
                    owner: owner.clone(),
                    session: session_id.clone(),
                    result,
                    turn_id: turn_id.to_owned(),
                    project_id: reply_project,
                    project_path: reply_path,
                    loop_at_start,
                })
                .await;
            }
        };
        let resume = async {
            drain.drain_queued_soon(&owner, &session_id);
            drain.wake_loop(&session_id);
        };
        tokio::join!(biased; notify, resume);
    });
    let stream = ChatStream {
        receiver,
        terminal: Some(terminal_receiver),
        ready_terminal: None,
    };
    (
        [
            (header::CONTENT_TYPE, "text/event-stream"),
            (header::CACHE_CONTROL, "no-cache, no-transform"),
            (header::CONTENT_ENCODING, "identity"),
            (header::HeaderName::from_static("x-accel-buffering"), "no"),
        ],
        Body::from_stream(stream),
    )
        .into_response()
}
impl ChatRoutes {
    /// Keeps a send that arrived during a chat turn in the session's queue, and answers it the way
    /// Node does: an event stream with a `queued` event and `done`, status 202. A send that names an
    /// entry joins that entry, and so does a send with the same text as a queued entry.
    async fn queue_send(&self, owner: &str, input: &ChatBody) -> Response {
        let session_db = input.session_id.clone();
        let content_db = input.content.clone();
        let uploads = input.uploads.clone();
        let queued_db = input.queued_message_id.clone();
        let mut selection = input.selection.clone();
        let row = match owned_session(self, owner, &input.session_id).await {
            Ok(row) => row,
            Err(error) => return *error,
        };
        if let Some(scope) = &input.admission_scope
            && (row.project_id != scope.project_id
                || row
                    .project_path
                    .as_deref()
                    .map(std::path::Path::new)
                    .unwrap_or(&self.project_root)
                    != std::path::Path::new(&scope.project_root))
        {
            return response(409, json!({"error":"SESSION_PROJECT_CHANGED"}));
        }
        if let Err(error) = persona::apply(self, owner, &row, &mut selection).await {
            return *error;
        }
        let segments = input
            .display_segments
            .as_deref()
            .and_then(|text| serde_json::from_str::<Value>(text).ok());
        let controlled = input.controlled.clone();
        let owner_db = owner.to_owned();
        let stored = self
            .auth
            .with_database(move |db| {
                let Some(tx) = chat_queue::owned_transaction(db, &owner_db, &session_db)? else {
                    return Ok(Queueing::MissingSession);
                };
                if !chat_queue::same_project(
                    &tx,
                    &session_db,
                    row.project_id.as_deref(),
                    row.project_path.as_deref(),
                )? {
                    return Ok(Queueing::ProjectChanged);
                }
                if let Some(guard) = &controlled
                    && (!guard.matches(&session_db, &selection)
                        || !guard.current(&tx, &owner_db, &session_db))
                {
                    return Ok(Queueing::Changed);
                }
                let requested = controlled.as_ref().map(|guard| json!(guard));
                let (stored, consumed) = chat_queue::read(&tx, &session_db)?;
                // An entry whose id already ran is neither joined nor counted as waiting.
                if queued_db
                    .as_deref()
                    .is_some_and(|id| consumed.iter().any(|known| known == id))
                {
                    return Ok(Queueing::Consumed);
                }
                let mut queue = chat_queue::without_consumed(stored, &consumed);
                let existing = queue
                    .iter()
                    .find(|entry| {
                        queued_db
                            .as_deref()
                            .is_some_and(|id| chat_queue::id_of(entry) == Some(id))
                    })
                    .or_else(|| {
                        queue.iter().find(|entry| {
                            requested.as_ref() == entry.get("controlScope")
                                && (requested.is_none()
                                    || (entry["held"] != true && entry["content"] == content_db))
                                && chat_queue::same_send(
                                    entry,
                                    &content_db,
                                    &uploads,
                                    selection.persona.id(),
                                )
                        })
                    })
                    .cloned();
                if let Some(entry) = existing {
                    return Ok(Queueing::Joined {
                        entry,
                        queue,
                        created: false,
                    });
                }
                let mut entry = chat_queue::new_entry(
                    queued_db.as_deref(),
                    &content_db,
                    &selection,
                    segments.as_ref(),
                );
                if !uploads.is_empty() {
                    entry["attachments"] = uploads.originals();
                }
                if let Some(scope) = requested {
                    entry["controlScope"] = scope;
                }
                queue.push(entry.clone());
                chat_queue::write(&tx, &session_db, &queue, &consumed)?;
                tx.commit()?;
                Ok(Queueing::Joined {
                    entry,
                    queue,
                    created: true,
                })
            })
            .await;
        match stored {
            Ok(Queueing::MissingSession) => response(404, json!({"error":"SESSION_NOT_FOUND"})),
            Ok(Queueing::ProjectChanged) => {
                response(409, json!({"error":"SESSION_PROJECT_CHANGED"}))
            }
            Ok(Queueing::Changed) => response(409, json!({"error":"CHAT_DESTINATION_CHANGED"})),
            Ok(Queueing::Consumed) => {
                skipped_queued_send(input.queued_message_id.as_deref().unwrap_or_default())
            }
            Ok(Queueing::Joined {
                entry,
                queue,
                created,
            }) => {
                if let Some(guard) = &input.controlled {
                    guard.confirm_commit();
                }
                if created {
                    self.publish_queue(owner, &input.session_id, &queue);
                }
                // The turn may have ended while this write was in flight; the queue must not wait for it.
                self.drain_queued_soon(owner, &input.session_id);
                queued_stream(&input.session_id, &entry, queue.len())
            }
            Err(_) => auth::internal_error(),
        }
    }

    /// Whether the session's queue has already consumed this id.
    async fn queue_id_consumed(
        &self,
        owner: &str,
        session: &str,
        id: &str,
    ) -> Result<Option<bool>, ()> {
        let owner = owner.to_owned();
        let (session_db, id_db) = (session.to_owned(), id.to_owned());
        self.auth
            .with_database(move |db| {
                let Some(tx) = chat_queue::owned_transaction(db, &owner, &session_db)? else {
                    return Ok(None);
                };
                let consumed = chat_queue::consumed(&tx, &session_db)?;
                Ok(Some(consumed.contains(&id_db)))
            })
            .await
            .map_err(|_| ())
    }

    /// Claims a direct send's place in the queue. An id that already ran is not run again. Otherwise
    /// the id and every queued entry with the same text are consumed, as Node's send does, in one
    /// state write.
    async fn claim_send(
        &self,
        owner: &str,
        session: &str,
        queued: Option<&str>,
        content: &str,
        uploads: &crate::runtime::chat_attachments::Uploads,
        persona: Option<&str>,
    ) -> Result<Claim, ()> {
        // Common fast path: when no queuedMessageId is supplied and the session has no
        // queued entries, verify via the read pool without taking the SQLite writer lane.
        if queued.is_none() {
            let owner_read = owner.to_owned();
            let session_read = session.to_owned();
            let empty = self
                .auth
                .with_read_database(move |db| {
                    let Some(tx) = chat_queue::owned_transaction(db, &owner_read, &session_read)?
                    else {
                        return Ok(None);
                    };
                    let (stored, _) = chat_queue::read(&tx, &session_read)?;
                    Ok(Some(stored.is_empty()))
                })
                .await
                .map_err(|_| ())?;
            match empty {
                None => return Ok(Claim::MissingSession),
                Some(true) => return Ok(Claim::Claimed(None)),
                Some(false) => {}
            }
        }
        let owner = owner.to_owned();
        let persona = persona.map(str::to_owned);
        let uploads = uploads.clone();
        let (session_db, queued_db, content_db) = (
            session.to_owned(),
            queued.map(str::to_owned),
            content.to_owned(),
        );
        self.auth
            .with_database(move |db| {
                let Some(tx) = chat_queue::owned_transaction(db, &owner, &session_db)? else {
                    return Ok(Claim::MissingSession);
                };
                let (stored, mut consumed) = chat_queue::read(&tx, &session_db)?;
                if queued_db
                    .as_deref()
                    .is_some_and(|id| consumed.iter().any(|known| known == id))
                {
                    return Ok(Claim::Consumed);
                }
                let mut kept = Vec::new();
                for entry in chat_queue::without_consumed(stored.clone(), &consumed) {
                    if chat_queue::same_send(&entry, &content_db, &uploads, persona.as_deref()) {
                        if let Some(id) = chat_queue::id_of(&entry) {
                            chat_queue::remember(&mut consumed, id);
                        }
                    } else {
                        kept.push(entry);
                    }
                }
                if let Some(id) = queued_db.as_deref() {
                    chat_queue::remember(&mut consumed, id);
                }
                let kept = chat_queue::without_consumed(kept, &consumed);
                let changed = kept != stored;
                if changed || queued_db.is_some() {
                    chat_queue::commit(tx, &session_db, &kept, &consumed)?;
                }
                Ok(Claim::Claimed(changed.then_some(kept)))
            })
            .await
            .map_err(|_| ())
    }

    /// Stop-and-send: moves a queued entry to the head of the queue and releases its hold. Only an
    /// entry still waiting in the queue can be selected, and only while a turn is running to stop.
    async fn select_queued_now(
        &self,
        owner: &str,
        session: &str,
        id: &str,
    ) -> Result<String, Box<Response>> {
        enum SelectionError {
            MissingSession,
            Missing,
            TurnChanged,
        }
        let binding = self
            .active
            .turns
            .lock()
            .unwrap()
            .get(session)
            .filter(|turn| turn.owner == owner && !turn.cancellation.is_cancelled())
            .map(|turn| turn.control_id.clone());
        let Some(binding) = binding else {
            return Err(Box::new(response(
                409,
                json!({"error":"CONFLICT","details":"No active turn to stop"}),
            )));
        };
        let active = self.active.clone();
        let expected = binding.clone();
        let owner_db = owner.to_owned();
        let (session_db, id_db) = (session.to_owned(), id.to_owned());
        let moved = self
            .auth
            .with_database(move |db| {
                let Some(tx) = chat_queue::owned_transaction(db, &owner_db, &session_db)? else {
                    return Ok(Err(SelectionError::MissingSession));
                };
                let (stored, consumed) = chat_queue::read(&tx, &session_db)?;
                let mut queue = chat_queue::without_consumed(stored, &consumed);
                let Some(position) = queue
                    .iter()
                    .position(|entry| chat_queue::id_of(entry) == Some(id_db.as_str()))
                else {
                    return Ok(Err(SelectionError::Missing));
                };
                let mut selected = queue.remove(position);
                let steer_id = selected["steerQueuedMessageId"]
                    .as_str()
                    .map(crate::text::js_trim)
                    .filter(|id| !id.is_empty());
                let ticket = {
                    let turns = active.turns.lock().unwrap();
                    let Some(turn) = turns.get(&session_db).filter(|turn| {
                        turn.owner == owner_db
                            && turn.control_id == expected
                            && !turn.cancellation.is_cancelled()
                    }) else {
                        return Ok(Err(SelectionError::TurnChanged));
                    };
                    steer_id
                        .and_then(|id| turn.pending_steers.find(id))
                        .or_else(|| turn.pending_steers.find(&id_db))
                };
                if let Some(fields) = selected.as_object_mut() {
                    fields.insert("held".to_owned(), Value::Bool(false));
                    fields.remove("pendingSteer");
                    fields.remove("steerQueuedMessageId");
                }
                queue.insert(0, selected);
                let commit = || chat_queue::commit(tx, &session_db, &queue, &consumed);
                match ticket {
                    Some(ticket) => ticket.withdraw_on_commit(commit)?,
                    None => commit()?,
                }
                Ok(Ok(queue))
            })
            .await;
        match moved {
            Ok(Ok(queue)) => {
                self.publish_queue(owner, session, &queue);
                Ok(binding)
            }
            Ok(Err(SelectionError::MissingSession)) => Err(Box::new(response(
                404,
                json!({"error":"SESSION_NOT_FOUND"}),
            ))),
            Ok(Err(SelectionError::TurnChanged)) => Err(Box::new(response(
                409,
                json!({"error":"CHAT_TURN_CHANGED"}),
            ))),
            Ok(Err(SelectionError::Missing)) => Err(Box::new(response(
                404,
                json!({"error":"NOT_FOUND","details":"Queued message not found"}),
            ))),
            Err(_) => Err(Box::new(auth::internal_error())),
        }
    }

    /// Starts the next queued message once the session is idle. Each queue write and each turn end
    /// calls this. A write that lands while another turn holds the session is picked up by that
    /// turn's end, so no entry waits behind an idle session.
    pub(crate) fn drain_queued_soon(&self, owner: &str, session: &str) {
        let routes = self.clone();
        let (owner, session) = (owner.to_owned(), session.to_owned());
        tokio::spawn(async move { routes.drain_queued(&owner, &session).await });
    }

    fn wake_queue_waiters(&self, waiters: HashMap<String, (String, tokio::runtime::Handle)>) {
        if waiters.is_empty() || self.active.closed.load(Ordering::Acquire) {
            return;
        }
        let runtime = waiters.values().next().unwrap().1.clone();
        let routes = self.clone();
        runtime.spawn(async move {
            for (session, (owner, _)) in waiters {
                if routes.active.closed.load(Ordering::Acquire) {
                    break;
                }
                routes.drain_queued(&owner, &session).await;
            }
        });
    }

    async fn drain_queued(&self, owner: &str, session: &str) {
        // Only a head that can start earns a lease. Admitting an idle session that has nothing to
        // start would hold it for a moment, and a send or a thread turn arriving then would see it busy.
        if !self.head_startable(owner, session).await {
            return;
        }
        // Admission comes first. While another turn holds the session, the queue stays as it is.
        let Ok(lease) = self.try_admit_inner(owner, session, false, true) else {
            return;
        };
        let (owner_db, session_db) = (owner.to_owned(), session.to_owned());
        let next = self
            .auth
            .with_database(move |db| {
                let Some(tx) = chat_queue::owned_transaction(db, &owner_db, &session_db)? else {
                    return Ok(None);
                };
                let Some(user) = UserService::new(&tx).find_by_id(&owner_db)? else {
                    return Ok(None);
                };
                let (stored, mut consumed) = chat_queue::read(&tx, &session_db)?;
                let stored_len = stored.len();
                let mut queue = chat_queue::without_consumed(stored, &consumed);
                let Some(next_index) = queue
                    .iter()
                    .position(|entry| !chat_queue::is_parked_steer(entry))
                else {
                    if stored_len > 0 && queue.is_empty() {
                        chat_queue::commit(tx, &session_db, &queue, &consumed)?;
                    }
                    return Ok(None);
                };
                let head = queue[next_index].clone();
                // A held entry, or one whose options this binary cannot honor, stays queued rather
                // than being dropped or run as something else.
                if head.get("held") == Some(&Value::Bool(true)) {
                    return Ok(None);
                }
                let Some(mut input) = queued_request(&session_db, &head) else {
                    return Ok(None);
                };
                queue.remove(next_index);
                if let Some(id) = chat_queue::id_of(&head) {
                    input.queued_message_id = Some(id.to_owned());
                    chat_queue::remember(&mut consumed, id);
                }
                chat_queue::commit(tx, &session_db, &queue, &consumed)?;
                let user = AuthUser {
                    id: user.id,
                    username: user.username,
                };
                Ok(Some((user, head, input, queue)))
            })
            .await;
        let next = match next {
            Ok(next) => next,
            Err(_) => return,
        };
        let Some((user, entry, input, rest)) = next else {
            drop(lease);
            // A write that landed while this drain held the session would otherwise wait for a turn
            // end that never comes. Look again now that the session is free.
            if self.head_startable(owner, session).await {
                self.drain_queued_soon(owner, session);
            }
            return;
        };
        self.publish_queue(owner, session, &rest);
        let started = start_turn(self, user, input, lease, Admission::Drained).await;
        if !started.status().is_success() {
            // The turn did not start (for example, the configured provider is unavailable), so the
            // message stays queued for the next turn end or queue write.
            self.restore_queued(owner, session, entry).await;
        }
    }

    /// Drain queued thread messages after a thread turn finishes (matching the TS
    /// `drainQueuedThreadMessages` decoration).
    pub(crate) fn drain_queued_threads_soon(&self, owner: &str, session: &str) {
        let routes = self.clone();
        let (owner, session) = (owner.to_owned(), session.to_owned());
        tokio::spawn(async move {
            routes.drain_queued_thread_session(&owner, &session).await;
        });
    }

    /// TS `drainQueuedThreadMessages()` with no session id: walk every session
    /// holding queued thread messages, one after another.
    pub(crate) fn drain_all_queued_threads_soon(&self) {
        let routes = self.clone();
        tokio::spawn(async move { routes.drain_all_queued_threads().await });
    }

    async fn drain_all_queued_threads(&self) {
        use crate::services::queued_thread_messages::QUEUED_THREAD_MESSAGES_KEY;
        let sessions = self
            .auth
            .with_database(move |db| {
                let mut statement = db.prepare(
                    "SELECT ss.session_id, s.user_id FROM session_state ss \
                     JOIN sessions s ON s.id = ss.session_id \
                     WHERE ss.key = ?1 AND s.user_id IS NOT NULL",
                )?;
                let rows = statement
                    .query_map(rusqlite::params![QUEUED_THREAD_MESSAGES_KEY], |row| {
                        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                    })?;
                Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
            })
            .await;
        let Ok(sessions) = sessions else {
            return;
        };
        for (session, owner) in sessions {
            self.drain_queued_thread_session(&owner, &session).await;
        }
    }

    async fn drain_queued_thread_session(&self, owner: &str, session: &str) {
        struct DrainGuard {
            sessions: Arc<std::sync::Mutex<std::collections::HashSet<String>>>,
            session: String,
        }
        impl Drop for DrainGuard {
            fn drop(&mut self) {
                let mut sessions = self
                    .sessions
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                sessions.remove(&self.session);
            }
        }
        {
            let mut draining = self
                .draining_thread_sessions
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if !draining.insert(session.to_owned()) {
                return;
            }
        }
        let _guard = DrainGuard {
            sessions: self.draining_thread_sessions.clone(),
            session: session.to_owned(),
        };
        self.drain_queued_threads(owner, session).await;
    }

    async fn drain_queued_threads(&self, owner: &str, session: &str) {
        use crate::services::json_state::SessionStateService;
        use crate::services::queued_thread_messages::{
            QUEUED_THREAD_MESSAGES_KEY, QueuedThreadMessage, parse_queued_thread_messages_state,
        };
        loop {
            let (owner_db, session_db) = (owner.to_owned(), session.to_owned());
            let next = self
                .auth
                .with_database(move |db| {
                    use rusqlite::OptionalExtension;
                    let service = SessionStateService::new(db);
                    let map = service.get(&session_db, None)?;
                    let raw = map
                        .get(QUEUED_THREAD_MESSAGES_KEY)
                        .cloned()
                        .unwrap_or(Value::Null);
                    let mut state = parse_queued_thread_messages_state(&raw);
                    if state.is_empty() {
                        return Ok(None);
                    }
                    let username: Option<String> = db
                        .query_row(
                            "SELECT username FROM users WHERE id = ?1",
                            [&owner_db],
                            |row| row.get(0),
                        )
                        .optional()?;
                    let Some(username) = username else {
                        return Ok(None);
                    };
                    // Only threads owned by this session's owner are eligible;
                    // deleted or unowned threads are dropped from the queue.
                    let mut meta: HashMap<String, (String, bool)> = HashMap::new();
                    for (thread_id, _) in &state.entries {
                        let found = db
                            .query_row(
                                "SELECT provider_session_id, status FROM agent_threads \
                                 WHERE id = ?1 AND user_id = ?2",
                                rusqlite::params![thread_id, &owner_db],
                                |row| {
                                    Ok((
                                        row.get::<_, Option<String>>(0)?,
                                        row.get::<_, Option<String>>(1)?,
                                    ))
                                },
                            )
                            .optional()?;
                        if let Some((provider_session, status)) = found {
                            meta.insert(
                                thread_id.clone(),
                                (
                                    provider_session.unwrap_or_default(),
                                    status.as_deref() == Some("running"),
                                ),
                            );
                        }
                    }
                    state.entries.retain(|(id, _)| meta.contains_key(id));
                    let Some(selected) = state.take_next(|thread_id| {
                        meta.get(thread_id).is_some_and(|(_, running)| !running)
                    }) else {
                        // Persist removal of deleted threads if any changed.
                        let mut updated = map.clone();
                        updated.insert(QUEUED_THREAD_MESSAGES_KEY.into(), state.to_value());
                        service.set(&session_db, &updated)?;
                        return Ok(None);
                    };
                    let provider_session = meta
                        .get(&selected.thread_id)
                        .map(|(provider, _)| provider.clone())
                        .unwrap_or_default();
                    let mut updated = map;
                    updated.insert(QUEUED_THREAD_MESSAGES_KEY.into(), state.to_value());
                    service.set(&session_db, &updated)?;
                    Ok(Some((
                        AuthUser {
                            id: owner_db.clone(),
                            username,
                        },
                        selected.thread_id,
                        if provider_session.is_empty() {
                            None
                        } else {
                            Some(provider_session)
                        },
                        selected.message,
                    )))
                })
                .await;
            let next = match next {
                Ok(next) => next,
                Err(error) => {
                    eprintln!(
                        "Queued thread message drain failed; messages remain queued: {error}"
                    );
                    return;
                }
            };
            let Some((user, thread_id, provider_session, message)) = next else {
                return;
            };
            let payload = message.dispatch_payload();
            let action = if QueuedThreadMessage::uses_send_route(provider_session.as_deref()) {
                ThreadAction::Send
            } else {
                ThreadAction::Start
            };
            let admitted = admit_thread_turn(
                self.clone(),
                user,
                thread_id.clone(),
                action,
                payload,
                None,
                None,
            )
            .await;
            if admitted.status().as_u16() >= 400 {
                let (owner_db, session_db, thread_id_db, message) = (
                    owner.to_owned(),
                    session.to_owned(),
                    thread_id.clone(),
                    message.clone(),
                );
                let _ = self
                    .auth
                    .with_database(move |db| {
                        let service = SessionStateService::new(db);
                        let mut map = service.get(&session_db, None)?;
                        let raw = map
                            .get(QUEUED_THREAD_MESSAGES_KEY)
                            .cloned()
                            .unwrap_or(Value::Null);
                        let mut state = parse_queued_thread_messages_state(&raw);
                        state.requeue_front(&thread_id_db, message);
                        map.insert(QUEUED_THREAD_MESSAGES_KEY.into(), state.to_value());
                        service.set(&session_db, &map)?;
                        let _ = owner_db;
                        Ok(())
                    })
                    .await;
                return;
            }
        }
    }

    /// Drops the entries that already ran, then reports whether the head could start now: its owner
    /// exists and nothing holds it. It takes no lease, so an idle session is never held for this check.
    async fn head_startable(&self, owner: &str, session: &str) -> bool {
        let (owner_read, session_read) = (owner.to_owned(), session.to_owned());
        let fast = self
            .auth
            .with_read_database(move |db| {
                let Some(tx) = chat_queue::owned_transaction(db, &owner_read, &session_read)?
                else {
                    return Ok(Some(false));
                };
                if !UserService::new(&tx).exists(&owner_read)? {
                    return Ok(Some(false));
                }
                let (stored, consumed) = chat_queue::read(&tx, &session_read)?;
                if stored.is_empty() {
                    return Ok(Some(false));
                }
                let stored_len = stored.len();
                let queue = chat_queue::without_consumed(stored, &consumed);
                if queue.len() != stored_len {
                    // Consumed entries need pruning on the writer lane.
                    return Ok(None);
                }
                Ok(Some(
                    queue
                        .iter()
                        .find(|entry| !chat_queue::is_parked_steer(entry))
                        .is_some_and(|head| {
                            head.get("held") != Some(&Value::Bool(true))
                                && queued_request(&session_read, head).is_some()
                        }),
                ))
            })
            .await;
        if let Ok(Some(result)) = fast {
            return result;
        }
        let (owner_db, session_db) = (owner.to_owned(), session.to_owned());
        self.auth
            .with_database(move |db| {
                let Some(tx) = chat_queue::owned_transaction(db, &owner_db, &session_db)? else {
                    return Ok(false);
                };
                if UserService::new(&tx).find_by_id(&owner_db)?.is_none() {
                    return Ok(false);
                }
                let (stored, consumed) = chat_queue::read(&tx, &session_db)?;
                let stored_len = stored.len();
                let queue = chat_queue::without_consumed(stored, &consumed);
                if queue.len() != stored_len {
                    chat_queue::commit(tx, &session_db, &queue, &consumed)?;
                }
                Ok(queue
                    .iter()
                    .find(|entry| !chat_queue::is_parked_steer(entry))
                    .is_some_and(|head| {
                        head.get("held") != Some(&Value::Bool(true))
                            && queued_request(&session_db, head).is_some()
                    }))
            })
            .await
            .unwrap_or(false)
    }

    /// Puts a message back at the head of the queue after its turn failed to start.
    async fn restore_queued(&self, owner: &str, session: &str, entry: Value) {
        let session_db = session.to_owned();
        let owner_db = owner.to_owned();
        let restored = self
            .auth
            .with_database(move |db| {
                let Some(tx) = chat_queue::owned_transaction(db, &owner_db, &session_db)? else {
                    return Ok(None);
                };
                let (queue, mut consumed) = chat_queue::read(&tx, &session_db)?;
                let entry_id = chat_queue::id_of(&entry).map(str::to_owned);
                if let Some(id) = entry_id.as_deref() {
                    chat_queue::forget(&mut consumed, id);
                }
                let mut restored = vec![entry];
                restored.extend(queue.into_iter().filter(|item| {
                    entry_id.is_none() || chat_queue::id_of(item) != entry_id.as_deref()
                }));
                chat_queue::commit(tx, &session_db, &restored, &consumed)?;
                Ok(Some(restored))
            })
            .await;
        if let Ok(Some(queue)) = restored {
            self.publish_queue(owner, session, &queue);
        }
    }

    /// Sends the queue to the owner's sockets as Node does: `ui.state-sync` with the whole queue,
    /// or null when it is empty.
    fn publish_queue(&self, owner: &str, session: &str, queue: &[Value]) {
        let Some(sink) = &self.session_events else {
            return;
        };
        let value = if queue.is_empty() {
            Value::Null
        } else {
            Value::Array(queue.to_vec())
        };
        sink(
            owner,
            session,
            "ui.state-sync",
            json!({"key": chat_queue::QUEUE_KEY, "value": value}),
        );
    }
}

/// The options a queue entry carries, under the names a send uses.
const QUEUED_OPTIONS: &[&str] = &[
    "provider",
    "model",
    "reasoningEffort",
    "displaySegments",
    "mode",
    "runtimeMode",
    "responseStyle",
    "personaAgentId",
    "attachments",
];

/// The request a queue entry replays. The queue is also written by the client, so an entry goes
/// through the validation a send gets. An option this binary cannot honor keeps the entry queued,
/// rather than running it as something else.
fn queued_request(session: &str, entry: &Value) -> Option<ChatBody> {
    let content = entry.get("content")?.as_str()?;
    if content.len() > 32 * 1024 {
        return None;
    }
    let mut value = json!({"sessionId": session, "content": content});
    for key in QUEUED_OPTIONS {
        if *key == "personaAgentId"
            && let Some(choice) = entry.get(*key)
        {
            value[*key] = choice.clone();
            continue;
        }
        let Some(option) = entry.get(*key).filter(|option| !option.is_null()) else {
            continue;
        };
        // An empty list is the same as no list, and the normal response style is the default.
        let empty = option.as_array().is_some_and(Vec::is_empty);
        if empty || (*key == "responseStyle" && option.as_str() == Some("normal")) {
            continue;
        }
        value[*key] = option.clone();
    }
    let mut body = parse_chat_request(value).ok()?;
    if let Some(scope) = entry.get("controlScope") {
        // Preserve the explicit native provider carried by a controlled send.
        // Read it from the queued options, never infer it from the restriction.
        if entry["provider"] == "jait" {
            body.selection.provider = Some("jait".to_owned());
        }
        body.controlled = Some(serde_json::from_value(scope.clone()).ok()?);
    }
    (!body.content.trim().is_empty() || !body.uploads.is_empty()).then_some(body)
}

/// The answer to a queued send whose entry already ran: accepted, with no turn and no queue change.
fn skipped_queued_send(id: &str) -> Response {
    response(
        202,
        json!({"ok":true,"skipped":"queue-already-consumed","queuedMessageId":id}),
    )
}

/// The 202 answer to a send that joined the queue: a `queued` event, then `done`.
fn queued_stream(session: &str, message: &Value, queue_length: usize) -> Response {
    let queued = json!({
        "type": "queued",
        "session_id": session,
        "message": message,
        "queue_length": queue_length,
    });
    let done = json!({
        "type": "done",
        "session_id": session,
        "prompt_count": null,
        "remaining_prompts": null,
    });
    (
        StatusCode::ACCEPTED,
        [
            (header::CONTENT_TYPE, "text/event-stream"),
            (header::CACHE_CONTROL, "no-cache"),
            (header::HeaderName::from_static("x-accel-buffering"), "no"),
        ],
        format!("data: {queued}\n\ndata: {done}\n\n"),
    )
        .into_response()
}
#[derive(Clone, Copy, PartialEq)]
enum ThreadAction {
    Start,
    Send,
    Resume,
    Steer,
}
const RESUME_PROMPT: &str = "Continue the interrupted task from the saved history and current workspace. Preserve completed work, verify side effects before repeating actions, and finish the remaining steps.";
type DbError = Box<dyn std::error::Error + Send + Sync>;

async fn check_thread_halt(
    state: &ChatRoutes,
    owner: &str,
    action: ThreadAction,
) -> Result<(), Box<Response>> {
    let owner = owner.to_owned();
    let control = state
        .auth
        .with_database(move |db| {
            Ok::<_, DbError>(
                crate::services::agent_control::AgentControlService::new(db, &String::new)
                    .get_state(&owner)?,
            )
        })
        .await
        .map_err(|_| Box::new(auth::internal_error()))?;
    if control.halted {
        let action = match action {
            ThreadAction::Start => "start-thread",
            ThreadAction::Send => "send-message",
            ThreadAction::Resume => "resume-thread",
            ThreadAction::Steer => "steer-thread",
        };
        return Err(Box::new(response(
            409,
            json!(crate::services::agent_control::agent_halted_body(
                &control,
                Some(action)
            )),
        )));
    }
    Ok(())
}

async fn thread_start(
    State(state): State<ChatRoutes>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    thread_turn(state, id, request, ThreadAction::Start).await
}
async fn thread_send(
    State(state): State<ChatRoutes>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    thread_turn(state, id, request, ThreadAction::Send).await
}
async fn thread_steer(
    State(state): State<ChatRoutes>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    thread_turn(state, id, request, ThreadAction::Steer).await
}
/// Compatibility endpoint for older clients. Threads have no approval queue.
async fn thread_approve(
    State(state): State<ChatRoutes>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    let user = match auth::require_user(&state.auth, request.headers()).await {
        Ok(user) => user,
        Err(error) => return *error,
    };
    let value = match body(&state, request).await {
        Ok(value) => value,
        Err(error) => return *error,
    };
    let (owner, lookup) = (user.id.clone(), id);
    let query_lookup = lookup.clone();
    let query_owner = owner.clone();
    let row = state
        .auth
        .with_database(move |db| {
            use rusqlite::OptionalExtension;
            Ok::<_, DbError>(
                db.query_row(
                    "SELECT session_id FROM agent_threads WHERE id = ?1 AND user_id = ?2",
                    rusqlite::params![query_lookup, query_owner],
                    |row| row.get::<_, Option<String>>(0),
                )
                .optional()?,
            )
        })
        .await;
    let session_id = match row {
        Ok(Some(session_id)) => session_id,
        Ok(None) => return response(404, json!({"error":"Thread not found"})),
        Err(_) => return auth::internal_error(),
    };
    let request_id = value["requestId"].as_str().unwrap_or_default();
    if request_id.trim().is_empty() || !value["approved"].is_boolean() {
        return response(
            400,
            json!({"error":"A requestId and explicit approval decision are required"}),
        );
    }
    if session_id.as_deref().is_none_or(str::is_empty) {
        return response(409, json!({"error":"Thread has no active session"}));
    }
    response(
        409,
        json!({"error":"Thread approval is not supported by this provider"}),
    )
}
async fn thread_resume(
    State(state): State<ChatRoutes>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    thread_turn(state, id, request, ThreadAction::Resume).await
}

/// Commits status, message activity and the terminal activity together.
/// A guarded write never replaces `interrupted` after a stop.
struct ThreadStatusUpdate {
    status: Value,
    message: Option<Value>,
    terminal_activity: Option<Value>,
    notification: Option<Value>,
}

pub(crate) async fn check_workspace(
    root: &str,
    base: Option<&str>,
    thread: &str,
) -> Option<(String, Option<String>, Option<String>)> {
    thread_workspace::team(root, base, thread).await
}

enum ThreadStatusGuard {
    Start(Option<team_handoff_authority::ThreadHandoff>),
    TodoStart(String),
    Scheduled(crate::services::persona_self_check::ScheduledAdmission),
    TeamStart(Arc<team_execution::Admission>),
    TeamSteerStart {
        handoff: Arc<TeamSteerHandoff>,
        session: String,
        turn: ProcessCancellation,
    },
    TeamFinish(Arc<LocalTeamTurn>),
    Finish,
    Recovery {
        handoff: Option<team_handoff_authority::ThreadHandoff>,
        session_id: String,
        stopped: ProcessCancellation,
        turn: Option<ProcessCancellation>,
    },
}

struct RestartAdmission<'a> {
    session_id: &'a str,
    stopped: &'a ProcessCancellation,
}

/// A validated per-turn selection change, applied in the same transaction
/// as the status write that starts the turn, so a failed start never leaves
/// the thread half-switched. Provider/model/effort are the effective values
/// for the turn; a 'None' runtime mode leaves the stored mode untouched and
/// the retired provider session is cleared, while the persona agent link,
/// working directory, branch and saved activities carry over.
struct ThreadSelectionUpdate {
    provider_id: Option<String>,
    model: Option<String>,
    reasoning_effort: Option<String>,
}

fn persist_thread_handoff(
    tx: &rusqlite::Transaction<'_>,
    id: &str,
    owner: &str,
    expected: Option<&team_handoff_authority::ThreadHandoff>,
) -> rusqlite::Result<bool> {
    if team_handoff_authority::for_thread(tx, owner, id)?.as_ref() != expected {
        return Ok(false);
    }
    let Some(handoff) = expected else {
        return Ok(true);
    };
    let mode = match handoff.runtime_mode() {
        team_handoff_authority::StoredRuntimeMode::Supervised => "supervised",
        team_handoff_authority::StoredRuntimeMode::FullAccess => "full-access",
    };
    tx.execute(
        "UPDATE agent_threads SET runtime_mode=?3 WHERE id=?1 AND user_id=?2",
        rusqlite::params![id, owner, mode],
    )
    .map(|rows| rows == 1)
}

#[allow(clippy::too_many_arguments)]
async fn write_thread_status(
    auth: &AuthState,
    owner: &str,
    id: &str,
    status: &'static str,
    error: Option<&str>,
    activity: Option<(&'static str, String, Value)>,
    guard: ThreadStatusGuard,
    selection_update: Option<ThreadSelectionUpdate>,
) -> Result<Option<ThreadStatusUpdate>, ()> {
    let (id, owner, error) = (id.to_owned(), owner.to_owned(), error.map(str::to_owned));
    auth.with_database(move |db| {
        let transaction = rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)?;
        let now = "strftime('%Y-%m-%dT%H:%M:%fZ','now')";
        let redirecting = matches!(&guard, ThreadStatusGuard::TeamFinish(turn)
            if turn.redirecting.load(Ordering::Acquire));
        let (status, error, activity) = if redirecting {
            ("interrupted", None, None)
        } else {
            (status, error, activity)
        };
        let recovering = if let ThreadStatusGuard::Recovery { session_id, stopped, turn, .. } = &guard {
            let stopped = || stopped.is_cancelled() || turn.as_ref().is_some_and(ProcessCancellation::is_cancelled);
            if stopped() {
                return Ok::<_, DbError>(None);
            }
            let Some(entry) = thread_recovery::pending_owned_recovery(&transaction, &id, &owner, session_id)? else {
                return Ok(None);
            };
            if status == "running" {
                let session = SessionService::new(&transaction).get(session_id, Some(&owner))?;
                let Some(session) = session.filter(|session| session.status.as_deref() == Some("active")) else {
                    return Ok(None);
                };
                let pinned = thread_recovery::pending_recovery_node(&transaction, &id, &owner)?;
                let node_matches = match session.execution_node_id() {
                    Some(node) if !node.is_empty() && node != "gateway" => {
                        pinned.as_deref() == Some(node.as_str())
                    }
                    _ => pinned.is_none()
                        && session.allows_local_execution(&transaction, &owner)?,
                };
                if entry.attempts >= MAX_RESTART_ATTEMPTS
                    || !node_matches
                    || crate::services::agent_control::AgentControlService::new(&transaction, &String::new)
                        .get_state(&owner)?.halted
                    || stopped()
                    || !thread_recovery::claim_recovery(&transaction, &id)?
                {
                    return Ok(None);
                }
            } else if entry.attempts < MAX_RESTART_ATTEMPTS {
                return Ok(None);
            }
            true
        } else {
            false
        };
        if let ThreadStatusGuard::Scheduled(admission) = &guard
            && !admission.may_start(&transaction, &owner, &id)?
        {
            return Ok(None);
        }
        if let ThreadStatusGuard::TodoStart(todo_id) = &guard
            && !todo_execution::may_admit(&transaction, todo_id, &id, &owner)?
        {
            return Ok(None);
        }
        if let ThreadStatusGuard::TeamStart(admission) = &guard
            && !admission.may_admit(&transaction, &id, &owner)?
        {
            return Ok(None);
        }
        if let ThreadStatusGuard::TeamSteerStart { handoff, session, turn } = &guard
            && (turn.is_cancelled()
                || !handoff.previous.admission.may_steer(&transaction, &id, &owner, session, "interrupted")?)
        {
            return Ok(None);
        }
        let notify = super::threads::can_notify_thread_finish(&transaction, &id, &owner, status)
            .unwrap_or_else(|error| {
                eprintln!("Could not determine whether to notify the owner of thread completion: {error}");
                false
            });
        let predicate = if matches!(guard, ThreadStatusGuard::Finish | ThreadStatusGuard::TeamFinish(_)) {
            " AND status IS NOT 'interrupted'"
        } else {
            ""
        };
        let changed = transaction.execute(
            &format!(
                "UPDATE agent_threads SET status = ?2, error = ?3, \
                 completed_at = CASE WHEN ?2 IN ('completed','error','interrupted') THEN {now} ELSE NULL END, \
                 updated_at = {now} WHERE id = ?1 AND user_id = ?4{predicate}"
            ),
            rusqlite::params![id, status, error, owner],
        )?;
        if changed == 0 {
            return Ok(None);
        }
        if let Some(selection) = &selection_update {
            transaction.execute(
                &format!(
                    "UPDATE agent_threads SET provider_id = ?2, model = ?3, reasoning_effort = ?4, provider_session_id = NULL, updated_at = {now} WHERE id = ?1 AND user_id = ?5"
                ),
                rusqlite::params![
                    id,
                    selection.provider_id.as_deref(),
                    selection.model.as_deref(),
                    selection.reasoning_effort.as_deref(),
                    owner,
                ],
            )?;
        }
        // An intervening delivery can narrow permissions while the provider is
        // preparing. Roll back the start if its grant is no longer current.
        if status == "running" {
            let scheduled_scope;
            let expected = match &guard {
                ThreadStatusGuard::Scheduled(admission) => {
                    scheduled_scope = team_handoff_authority::for_thread(&transaction, &owner, &id)?;
                    if !scheduled_scope.as_ref().is_some_and(|grant| admission.matches_grant(&id, grant)) {
                        return Ok(None);
                    }
                    scheduled_scope.as_ref()
                }
                ThreadStatusGuard::Start(scope) | ThreadStatusGuard::Recovery{handoff:scope,..} => scope.as_ref(),
                ThreadStatusGuard::TeamStart(admission) => admission.handoff.as_ref(),
                ThreadStatusGuard::TeamSteerStart { handoff, .. } => handoff.previous.admission.handoff.as_ref(),
                _ => None,
            };
            if !persist_thread_handoff(&transaction, &id, &owner, expected)? {
                return Ok(None);
            }
        }
        if !(status == "running" && recovering) {
            thread_recovery::clear_recovery(&transaction, &id)?;
        }
        if let ThreadStatusGuard::TeamFinish(turn) = &guard
            && !redirecting
        {
            let answer = activity.as_ref().and_then(|(_,_,payload)|payload["content"].as_str());
            team_execution::settle(&transaction, &turn.admission.id, &owner, &id, status, error.as_deref(), answer)?;
        }
        if let ThreadStatusGuard::TeamSteerStart { handoff, .. } = &guard {
            handoff.previous.admission.record_steer(&transaction)?;
        }
        let activity = if let Some((kind, summary, payload)) = activity {
            Some(transaction.query_row(
                &format!(
                    "INSERT INTO agent_thread_activities (id, thread_id, kind, summary, payload, created_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, {now}) \
                     RETURNING id, thread_id, kind, summary, payload, created_at"
                ),
                rusqlite::params![
                    crate::db::identifiers::uuidv7().to_string(),
                    id,
                    kind,
                    summary.chars().take(500).collect::<String>(),
                    payload.to_string()
                ],
                super::threads::activity_json,
            )?)
        } else {
            None
        };
        let terminal_activity = match (status, error.as_deref()) {
            ("completed", _) => Some((
                "session",
                crate::services::thread_provider_events::TURN_COMPLETED_SUMMARY,
            )),
            ("error", Some(error)) => Some(("error", error)),
            _ => None,
        }
        .map(|(kind, summary)| {
            crate::services::thread_activity::append_activity(&transaction, &id, kind, summary, None)
        })
        .transpose()?;
        let status_event = thread_status_event(&transaction, &id, status, error.as_deref())?;
        let notification = if notify {
            super::threads::record_thread_finish(&transaction, &id, &owner, &status_event["thread"], status)
                .unwrap_or_else(|error| {
                    eprintln!("Could not store the owner's thread completion notification: {error}");
                    None
                })
        } else {
            None
        };
        transaction.commit()?;
        if let ThreadStatusGuard::TeamSteerStart { handoff, .. } = &guard {
            handoff.applied.store(true, Ordering::Release);
        }
        Ok::<_, DbError>(Some(ThreadStatusUpdate { status: status_event, message: activity, terminal_activity, notification }))
    })
    .await
    .map_err(|_| ())
}

impl ChatRoutes {
    pub(crate) async fn recover_interrupted_chats(&self, stopped: &ProcessCancellation) {
        let mut after = None;
        while !stopped.is_cancelled() {
            let candidates = match self
                .auth
                .with_read_database(move |db| {
                    Ok(chat_store::list_restart_candidates(db, after.as_deref())?)
                })
                .await
            {
                Ok(batch) if batch.is_empty() => return,
                Ok(batch) => batch,
                Err(error) => {
                    eprintln!("Chat restart recovery could not read its queue: {error}");
                    return;
                }
            };
            after = candidates
                .last()
                .map(|candidate| candidate.session_id.clone());
            futures_util::stream::iter(candidates)
                .for_each_concurrent(CHAT_RECOVERY_CONCURRENCY, |candidate| {
                    self.recover_chat_candidate(candidate, stopped)
                })
                .await;
        }
    }

    async fn recover_chat_candidate(
        &self,
        candidate: chat_store::RestartCandidate,
        stopped: &ProcessCancellation,
    ) {
        if stopped.is_cancelled() {
            return;
        }
        let Ok(lease) = self.try_admit(&candidate.owner.id, &candidate.session_id, false) else {
            return;
        };
        let Ok(saved) = RestartSelection::decode(&candidate.selection) else {
            return;
        };
        let attempts = candidate.attempts + 1;
        let owner = candidate.owner.clone();
        let session_id = candidate.session_id.clone();
        let stopped_at_claim = stopped.clone();
        let claim = self
            .auth
            .with_database(move |db| {
                if stopped_at_claim.is_cancelled() {
                    return Ok(None);
                }
                chat_store::claim_restart(db, &candidate)
            })
            .await;
        let Ok(Some(settlements)) = claim else {
            return;
        };
        let prompt = if settlements.is_empty() {
            RECOVERY_PROMPT.to_owned()
        } else {
            format!(
                "{RECOVERY_PROMPT}\n\nSaved terminal settlements:\n{}",
                settlements.join("\n")
            )
        };
        let response = start_turn(
            self,
            owner,
            ChatBody {
                temporary_context: None,
                session_id,
                content: prompt.clone(),
                selection: saved.selection,
                client_message_id: None,
                display_segments: None,
                uploads: Default::default(),
                queued_message_id: None,
                system_notification: Some(prompt),
                system_notice: Some("Gateway restarted. Continuing from saved progress.".into()),
                loop_revision: None,
                background_terminal_continuation: saved.background_terminal_continuation,
                admission_scope: None,
                controlled: None,
            },
            lease,
            Admission::Recovery { attempts },
        )
        .await;
        // The stream is still persisted and available to reconnecting subscribers.
        drop(response);
    }

    pub(crate) async fn recover_interrupted_threads(&self, stopped: &ProcessCancellation) {
        let mut after = None;
        while !stopped.is_cancelled() {
            let batch = self
                .auth
                .with_database(move |db| {
                    Ok(thread_recovery::list_restart_candidates(
                        db,
                        after.as_deref(),
                    )?)
                })
                .await;
            let candidates = match batch {
                Ok(batch) if batch.is_empty() => return,
                Ok(batch) => batch,
                Err(error) => {
                    eprintln!("Thread restart recovery could not read its queue: {error}");
                    return;
                }
            };
            after = candidates
                .last()
                .map(|candidate| candidate.thread_id.clone());
            futures_util::stream::iter(candidates)
                .for_each_concurrent(THREAD_RECOVERY_CONCURRENCY, |candidate| {
                    self.recover_thread_candidate(candidate, stopped)
                })
                .await;
        }
    }

    async fn recover_thread_candidate(
        &self,
        candidate: thread_recovery::RestartCandidate,
        stopped: &ProcessCancellation,
    ) {
        if stopped.is_cancelled() {
            return;
        }
        if candidate.attempts >= MAX_RESTART_ATTEMPTS {
            let updated = write_thread_status(
                &self.auth,
                &candidate.owner.id,
                &candidate.thread_id,
                "error",
                Some(thread_recovery::RESTART_ATTEMPTS_EXHAUSTED),
                None,
                ThreadStatusGuard::Recovery {
                    handoff: None,
                    session_id: candidate.session_id,
                    stopped: stopped.clone(),
                    turn: None,
                },
                None,
            )
            .await;
            if let (Ok(Some(update)), Some(events)) = (updated, &self.thread_events) {
                events("thread.status", update.status);
            }
        } else {
            let _ = admit_thread_turn(
                self.clone(),
                candidate.owner,
                candidate.thread_id,
                ThreadAction::Resume,
                json!({"message":RECOVERY_PROMPT}),
                Some(RestartAdmission {
                    session_id: &candidate.session_id,
                    stopped,
                }),
                None,
            )
            .await;
        }
    }
}

/// Authenticates the thread turn request and decodes its message.
async fn thread_turn(
    state: ChatRoutes,
    id: String,
    request: Request,
    action: ThreadAction,
) -> Response {
    let user = match auth::require_user(&state.auth, request.headers()).await {
        Ok(user) => user,
        Err(error) => return *error,
    };
    if matches!(action, ThreadAction::Send | ThreadAction::Steer)
        && let Err(error) = check_thread_halt(&state, &user.id, action).await
    {
        return *error;
    }
    let parsed = match uploads::parse_value(&state, request).await {
        Ok(value) => value,
        Err(error) => return *error,
    };
    let body = if action == ThreadAction::Resume {
        // An explicit per-turn pick (and message) wins over the defaults, so a
        // resume after e.g. a quota failure continues the same thread on the
        // provider the user just picked. Without a pick this keeps the
        // previous behaviour: the thread's stored selection.
        let mut resumed = match parsed {
            Value::Object(object) => Value::Object(object),
            _ => json!({}),
        };
        if resumed["message"]
            .as_str()
            .is_none_or(|m| m.trim().is_empty())
        {
            resumed["message"] = json!(RESUME_PROMPT);
        }
        if resumed["displayContent"]
            .as_str()
            .is_none_or(|m| m.trim().is_empty())
        {
            resumed["displayContent"] = json!("Continue from where you left off.");
        }
        resumed
    } else {
        parsed
    };
    admit_thread_turn(state, user, id, action, body, None, None).await
}

/// Normalize the display segments accepted by the manager thread routes. These values
/// describe the displayed message and never grant access to the referenced resources.
fn thread_display_segment(entry: &Value) -> Option<Value> {
    let text = |key| entry[key].as_str();
    let kind = text("type")?;
    Some(match kind {
        "text" => json!({"type":kind,"text":text("text")?}),
        "file" => {
            let path = text("path")?;
            let name = text("name").unwrap_or_else(|| path.rsplit('/').next().unwrap_or(path));
            json!({"type":kind,"path":path,"name":name})
        }
        "chat" => {
            let session_id = text("sessionId").filter(|id| !id.trim().is_empty())?;
            let name = text("name")
                .filter(|name| !name.trim().is_empty())
                .unwrap_or(session_id);
            json!({"type":kind,"sessionId":session_id,"name":name})
        }
        "skill" => {
            let id = text("id")?;
            json!({"type":kind,"id":id,"name":text("name").unwrap_or(id)})
        }
        "image" | "attachment" => {
            let mime = text("mimeType")?;
            if mime.starts_with("image/") != (kind == "image") {
                return None;
            }
            json!({"type":kind,"mimeType":mime,"name":text("name")?,"data":text("data")?})
        }
        _ => return None,
    })
}

async fn upload_event(
    state: &ChatRoutes,
    uploads: crate::runtime::chat_attachments::Uploads,
    text: String,
) -> Result<crate::runtime::chat_turn::TurnEvent, Response> {
    let slot = if let Some(slots) = &state.upload_slots
        && uploads.large()
    {
        let Ok(permit) = slots.clone().try_acquire_owned() else {
            return Err(response(
                503,
                json!({"error":"CHAT_UPLOAD_CAPACITY_UNAVAILABLE"}),
            ));
        };
        Some(permit)
    } else {
        None
    };
    tokio::task::spawn_blocking(move || {
        let _slot = slot;
        uploads.user_event(&text)
    })
    .await
    .map_err(|_| auth::internal_error())
}

fn thread_message_activity(body: &Value, message: &str) -> (&'static str, String, Value) {
    let shown = body["displayContent"].as_str().unwrap_or(message);
    let mut payload = json!({"role":"user","content":shown,"fullContent":message});
    if let Some(files) = body["referencedFiles"].as_array() {
        payload["referencedFiles"] = Value::Array(
            files
                .iter()
                .filter_map(|file| {
                    let path = file["path"].as_str().filter(|path| !path.is_empty())?;
                    let name = file["name"].as_str().filter(|name| !name.is_empty())?;
                    Some(json!({"path":path,"name":name}))
                })
                .collect(),
        );
    }
    if let Some(segments) = body["displaySegments"].as_array() {
        let parsed: Vec<_> = segments.iter().filter_map(thread_display_segment).collect();
        if !parsed.is_empty() {
            payload["displaySegments"] = Value::Array(parsed);
        }
    }
    ("message", shown.to_owned(), payload)
}

// A repository assignment is a routing hint. A provider operation still needs a
// current paired-node credential and the owner's agent grant at dispatch.
fn provider_type_from_id(provider_id: &str) -> &str {
    provider_id.split(':').next().unwrap_or(provider_id)
}

/// Mirrors `findRemoteNodeForPath` plus the repository-device branch in
/// `routes/threads.ts`: a device-pinned project only accepts that device; a
/// non-local path accepts a connected node with the requested provider and a
/// matching Windows platform when the path looks like a Windows path.
fn select_remote_node_for_provider(
    nodes: &[Value],
    working_directory: &str,
    provider_id: &str,
    repository_device: Option<&str>,
) -> Option<String> {
    let provider_type = provider_type_from_id(provider_id);
    let is_auto =
        provider_type.eq_ignore_ascii_case("auto") || provider_id.eq_ignore_ascii_case("auto");
    let has_provider = |node: &Value| {
        node.get("providers")
            .and_then(Value::as_array)
            .is_some_and(|providers| {
                providers.iter().filter_map(Value::as_str).any(|offered| {
                    offered == provider_id
                        || offered == provider_type
                        || provider_type_from_id(offered) == provider_id
                })
            })
    };
    let bytes = working_directory.as_bytes();
    let is_windows_path = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/');
    nodes.iter().find_map(|node| {
        if node.get("isGateway").and_then(Value::as_bool) == Some(true)
            || node.get("id").and_then(Value::as_str) == Some("gateway")
        {
            return None;
        }
        if is_windows_path && node.get("platform").and_then(Value::as_str) != Some("windows") {
            return None;
        }
        let id = node.get("id").and_then(Value::as_str)?;
        // A pinned device must satisfy the same path rules. Never substitute
        // another device if the requested one is missing or incompatible.
        let eligible = match repository_device {
            Some(device) => id == device && (is_auto || has_provider(node)),
            None => has_provider(node),
        };
        eligible.then(|| id.to_owned())
    })
}

fn thread_repository_device(
    db: &rusqlite::Connection,
    owner: &str,
    working_directory: &str,
) -> rusqlite::Result<Option<String>> {
    let directory = normalize_root(working_directory);
    let repositories = RepositoryService::new(db);
    let Some((root, Some(device))) = repositories
        .list(Some(owner))?
        .into_iter()
        .filter_map(|repo| {
            let mut root = normalize_root(&repo.local_path);
            if root.is_empty() && repo.local_path.starts_with('/') {
                root.push('/');
            }
            let contained = !root.is_empty()
                && (directory == root
                    || (root == "/" && directory.starts_with('/'))
                    || directory
                        .strip_prefix(&root)
                        .is_some_and(|rest| rest.starts_with('/')));
            contained.then_some((root, repo.device_id))
        })
        .max_by_key(|(root, _)| root.len())
    else {
        return Ok(None);
    };
    if device.is_empty() || device == "gateway" {
        return Ok(None);
    }
    // A separate repository inside the project must not inherit the parent's device.
    if root != directory && repositories.has_nested_root(&root, &directory)? {
        return Ok(None);
    }
    Ok(Some(device))
}

#[derive(Clone)]
struct RemoteThreadBinding {
    owner: String,
    thread_id: String,
    chat_session: Option<String>,
    node: String,
    provider_session: String,
}

impl RemoteThreadBinding {
    fn current_status(&self, db: &rusqlite::Connection) -> rusqlite::Result<Option<String>> {
        use rusqlite::OptionalExtension;
        db.query_row(
            "SELECT status FROM agent_threads AS thread
             WHERE id = ?1 AND user_id = ?2 AND session_id IS ?3
               AND execution_node_id = ?4 AND provider_session_id = ?5
               AND NOT EXISTS (SELECT 1 FROM agent_threads AS other
                 WHERE other.user_id = thread.user_id AND other.id <> thread.id
                   AND other.execution_node_id = thread.execution_node_id
                   AND other.provider_session_id = thread.provider_session_id)",
            rusqlite::params![
                self.thread_id,
                self.owner,
                self.chat_session,
                self.node,
                self.provider_session
            ],
            |row| row.get::<_, Option<String>>(0),
        )
        .optional()
        .map(Option::flatten)
    }

    fn may_clean_up_start(
        &self,
        db: &rusqlite::Connection,
        started_at: &str,
        activity_id: &str,
    ) -> rusqlite::Result<bool> {
        let tx = rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Deferred)?;
        // Never stop a handle reclaimed by another turn, thread or recovery record.
        let (bound, recovering): (i64, bool) = tx.query_row(
            "SELECT (SELECT COUNT(*) FROM agent_threads WHERE execution_node_id=?1 AND provider_session_id=?2),
                    EXISTS(SELECT 1 FROM thread_recovery AS recovery JOIN agent_threads AS thread ON thread.id=recovery.thread_id
                           WHERE thread.execution_node_id=?1 AND recovery.stale_provider_session_id=?2)",
            rusqlite::params![self.node,self.provider_session], |row| Ok((row.get(0)?,row.get(1)?)))?;
        Ok(!recovering
            && (bound == 0
                || (bound == 1 && self.turn_is_current(&tx, started_at, activity_id)?)))
    }

    fn turn_is_current(
        &self,
        db: &rusqlite::Connection,
        started_at: &str,
        activity_id: &str,
    ) -> rusqlite::Result<bool> {
        if self.current_status(db)?.as_deref() != Some("running") {
            return Ok(false);
        }
        db.query_row(
            "SELECT EXISTS (SELECT 1 FROM agent_threads AS thread
                 JOIN agent_thread_activities AS admitted ON admitted.thread_id = thread.id
               WHERE thread.id = ?1 AND thread.updated_at = ?2 AND admitted.id = ?3
                 AND NOT EXISTS (SELECT 1 FROM agent_thread_activities AS newer
                   WHERE newer.thread_id = thread.id AND newer.kind = 'message'
                     AND newer.rowid > admitted.rowid
                     AND json_extract(CASE WHEN json_valid(newer.payload) THEN newer.payload END, '$.role') = 'user'))",
            rusqlite::params![self.thread_id, started_at, activity_id],
            |row| row.get(0),
        )
    }
}

async fn complete_acknowledged_remote_turn(
    state: &ChatRoutes,
    binding: Arc<RemoteThreadBinding>,
    started_at: String,
    activity_id: String,
    team_delivery: Option<String>,
    answer: Option<String>,
) -> Result<(), DbError> {
    use crate::services::{
        node_credentials::NodeCredentialsService,
        node_permissions::{NodeCapability, NodePermissionsService},
        paired_assistant::PairedAssistant,
        thread_provider_events::ThreadProviderEvents,
    };
    let lookup = binding.clone();
    let completion = state
        .auth
        .with_database(move |db| {
            let tx =
                rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)?;
            // A provider event can settle this turn before the response reaches the HTTP handler.
            if !lookup.turn_is_current(&tx, &started_at, &activity_id)?
                || NodeCredentialsService::new(Some(&tx))
                    .owner(&lookup.node)?
                    .as_deref()
                    != Some(lookup.owner.as_str())
                || !NodePermissionsService::new(Some(&tx))
                    .is_granted(&lookup.node, NodeCapability::Agent)
            {
                return Ok::<_, DbError>(None);
            }
            let mut events = Vec::new();
            PairedAssistant::load(&tx, &lookup.thread_id)?.finish(
                &lookup.provider_session,
                None,
                &mut events,
            )?;
            let event = json!({"type":"turn.completed","sessionId":lookup.provider_session});
            let activity = ThreadProviderEvents::default().log_provider_event(
                &tx,
                &lookup.thread_id,
                &event,
            )?;
            if let Some(delivery) = team_delivery.as_deref() {
                team_execution::settle(
                    &tx,
                    delivery,
                    &lookup.owner,
                    &lookup.thread_id,
                    "completed",
                    None,
                    answer.as_deref(),
                )?;
            }
            let now = crate::security::protocols::now_iso8601();
            thread_recovery::mark_completed(&tx, &lookup.thread_id, &now)?;
            if let Some(activity) = activity {
                events.push((
                    "thread.activity",
                    json!({
                        "threadId": lookup.thread_id, "event": event, "activity": activity,
                    }),
                ));
            }
            events.push((
                "thread.status",
                thread_status_event(&tx, &lookup.thread_id, "completed", None)?,
            ));
            tx.commit()?;
            Ok(Some(events))
        })
        .await?;
    if let (Some(publish), Some(events)) = (&state.user_events, completion) {
        for (kind, body) in events {
            publish(&binding.owner, kind, body);
        }
    }
    Ok(())
}

struct RemoteStart {
    previous_status: String,
    previous_session: Option<String>,
    provider: String,
    routed: Option<(String, String)>,
    grants: crate::providers::paired_mcp::Grants,
}

impl RemoteStart {
    fn selected_provider(&self) -> &str {
        self.routed
            .as_ref()
            .map_or(self.provider.as_str(), |(provider, _)| provider.as_str())
    }

    fn prepare(
        &self,
        db: &rusqlite::Connection,
        binding: &RemoteThreadBinding,
    ) -> rusqlite::Result<Option<(crate::providers::paired_mcp::Lease, Value)>> {
        use rusqlite::OptionalExtension;
        let Some(chat) = binding.chat_session.as_deref() else {
            return Ok(None);
        };
        let routed_provider = self.routed.as_ref().map(|(provider, _)| provider.as_str());
        let Some(scope) = crate::runtime::tools_mount::paired_mcp_scope_for_provider(
            db,
            &binding.owner,
            &binding.thread_id,
            chat,
            &binding.node,
            &binding.provider_session,
            routed_provider,
        )?
        else {
            return Ok(None);
        };
        // Read execution options from the owned row in the admission transaction.
        let provider = self.selected_provider();
        let Some(kind) = crate::providers::paired_mcp::provider_type(provider) else {
            return Ok(None);
        };
        let params = db.query_row(
            "SELECT model, reasoning_effort, runtime_mode FROM agent_threads
             WHERE id=?1 AND user_id=?2 AND session_id=?3 AND execution_node_id=?4
               AND provider_session_id IS ?5 AND status=?6 AND provider_id=?7 AND working_directory=?8",
            rusqlite::params![binding.thread_id,binding.owner,chat,binding.node,self.previous_session,self.previous_status,self.provider,scope.working_directory],
            |row| {
                let mut params=json!({"providerId":provider,"providerType":kind,"workingDirectory":scope.working_directory,
                    "threadExecution":true,
                    "mode":if row.get::<_,Option<String>>(2)?.as_deref()==Some("full-access") {"full-access"} else {"supervised"}});
                for (i,key) in ["model","reasoningEffort"].iter().enumerate() {
                    if let Some(value) = row.get::<_,Option<String>>(i)? {params[*key]=json!(value);}
                }
                Ok(params)
            }).optional()?;
        let Some(mut params) = params else {
            return Ok(None);
        };
        if let Some((provider, model)) = &self.routed {
            // Commit the concrete selection in the same admission transaction as
            // the new provider session. Subsequent turns use the admitted account.
            db.execute(
                "UPDATE agent_threads SET provider_id=?1, model=?2, reasoning_effort=NULL
                 WHERE id=?3 AND user_id=?4",
                rusqlite::params![provider, model, binding.thread_id, binding.owner],
            )?;
            params["model"] = json!(model);
            if let Some(fields) = params.as_object_mut() {
                fields.remove("reasoningEffort");
            }
        }
        let lease = self.grants.issue(scope);
        params["mcpServers"] = json!(lease.servers());
        Ok(Some((lease, params)))
    }
}

async fn send_bound_remote_thread(
    state: ChatRoutes,
    hub: Arc<crate::ws::WsHub>,
    binding: RemoteThreadBinding,
    startup: Option<RemoteStart>,
    previous_turn: Option<(String, String)>,
    restart: Option<(String, ProcessCancellation)>,
    params: Value,
    team_admission: Option<Arc<team_execution::Admission>>,
    (kind, summary, payload): (&'static str, String, Value),
) -> Response {
    use crate::{
        services::{
            agent_control,
            node_credentials::NodeCredentialsService,
            node_permissions::{NodeCapability, NodePermissionsService},
            paired_assistant::PairedAssistant,
            thread_activity,
        },
        ws::FilesystemRequestError,
    };
    if !hub.has_connected_paired_node(&binding.node) {
        return response(503, json!({"error":"REMOTE_NODE_UNAVAILABLE"}));
    }
    if let Some((restart_session, stopped)) = &restart
        && (binding.chat_session.as_deref() != Some(restart_session.as_str())
            || stopped.is_cancelled())
    {
        return response(409, json!({"error":"THREAD_RECOVERY_CANCELLED"}));
    }
    let binding = Arc::new(binding);
    let expected_handoff = team_admission
        .as_ref()
        .and_then(|admission| admission.handoff.clone());
    let team_continuation = previous_turn.as_ref().and(team_admission.as_ref()).cloned();
    let team_admission_for_db = team_admission;
    let lookup = binding.clone();
    let restart_for_db = restart.clone();
    let admission = state
        .auth
        .with_database(move |db| {
            let tx =
                rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)?;
            let control = agent_control::AgentControlService::new(&tx, &String::new)
                .get_state(&lookup.owner)?;
            if control.halted {
                return Ok::<_, DbError>(Err(response(
                    409,
                    json!(agent_control::agent_halted_body(
                        &control,
                        Some("send-message")
                    )),
                )));
            }
            if let Some((restart_session, stopped)) = &restart_for_db {
                let session = SessionService::new(&tx).get(restart_session, Some(&lookup.owner))?;
                let Some(session) =
                    session.filter(|session| session.status.as_deref() == Some("active"))
                else {
                    return Ok(Err(response(
                        409,
                        json!({"error":"THREAD_RECOVERY_CANCELLED"}),
                    )));
                };
                let Some(entry) = thread_recovery::pending_owned_recovery(
                    &tx,
                    &lookup.thread_id,
                    &lookup.owner,
                    restart_session,
                )?
                else {
                    return Ok(Err(response(
                        409,
                        json!({"error":"THREAD_RECOVERY_CANCELLED"}),
                    )));
                };
                let pinned =
                    thread_recovery::pending_recovery_node(&tx, &lookup.thread_id, &lookup.owner)?;
                let node_matches = pinned.as_deref() == Some(lookup.node.as_str())
                    && session.execution_node_id().as_deref() == Some(lookup.node.as_str());
                if stopped.is_cancelled()
                    || entry.attempts >= MAX_RESTART_ATTEMPTS
                    || lookup.chat_session.as_deref() != Some(restart_session.as_str())
                    || !node_matches
                    || !thread_recovery::claim_recovery(&tx, &lookup.thread_id)?
                {
                    return Ok(Err(response(
                        409,
                        json!({"error":"THREAD_RECOVERY_CANCELLED"}),
                    )));
                }
            }
            let stale_provider_session: Option<String> = if restart_for_db.is_some() {
                tx.query_row(
                    "SELECT provider_session_id FROM agent_threads WHERE id = ?1 AND user_id = ?2",
                    rusqlite::params![lookup.thread_id, lookup.owner],
                    |row| row.get(0),
                )?
            } else {
                None
            };
            let prepared = if let Some(start) = startup {
                let Some(prepared) = start.prepare(&tx, &lookup)? else {
                    return Ok(Err(response(
                        503,
                        json!({"error":"REMOTE_NODE_UNAVAILABLE"}),
                    )));
                };
                Some(prepared)
            } else {
                match lookup.current_status(&tx)?.as_deref() {
                    Some("running") => {
                        let same_turn = if let Some((started_at, activity_id)) = &previous_turn {
                            lookup.turn_is_current(&tx, started_at, activity_id)?
                        } else {
                            false
                        };
                        if !same_turn {
                            return Ok(Err(response(
                                409,
                                json!({"error":"A turn is already in progress"}),
                            )));
                        }
                    }
                    None => {
                        return Ok(Err(response(
                            409,
                            json!({"error":"Thread session changed before sending"}),
                        )));
                    }
                    _ => {}
                }
                None
            };

            if NodeCredentialsService::new(Some(&tx))
                .owner(&lookup.node)?
                .as_deref()
                != Some(lookup.owner.as_str())
            {
                return Ok(Err(response(
                    503,
                    json!({"error":"REMOTE_NODE_UNAVAILABLE"}),
                )));
            }
            if !NodePermissionsService::new(Some(&tx))
                .is_granted(&lookup.node, NodeCapability::Agent)
            {
                return Ok(Err(response(403, json!({"error":"PERMISSION_DENIED"}))));
            }
            if let Some(team) = &team_admission_for_db {
                let allowed = if let Some((started_at, activity_id)) = &previous_turn {
                    lookup.turn_is_current(&tx, started_at, activity_id)?
                        && team.may_continue_paired(
                            &tx,
                            &lookup.thread_id,
                            &lookup.owner,
                            lookup.chat_session.as_deref(),
                            &lookup.node,
                        )?
                } else {
                    team.may_admit(&tx, &lookup.thread_id, &lookup.owner)?
                };
                if !allowed {
                    return Ok(Err(response(409, json!({"error":"TEAM_HANDOFF_CHANGED"}))));
                }
            }
            let mut events = Vec::new();
            if previous_turn.is_some() {
                // Finalize the reply before mark_running changes the checkpoint's turn stamp.
                PairedAssistant::load(&tx, &lookup.thread_id)?.finish(
                    &lookup.provider_session,
                    None,
                    &mut events,
                )?;
            }
            let summary: String = summary.chars().take(500).collect();
            let activity = thread_activity::append_committed_activity(
                &tx,
                &lookup.thread_id,
                kind,
                &summary,
                &payload,
            )?;
            let started_at = crate::security::protocols::now_iso8601();
            thread_recovery::clear_recovery(&tx, &lookup.thread_id)?;
            thread_recovery::mark_running(
                &tx,
                &lookup.thread_id,
                &lookup.provider_session,
                &started_at,
            )?;
            if previous_turn.is_some()
                && let Some(team) = &team_admission_for_db
            {
                team.record_steer(&tx)?;
            }
            let activity_id = activity["id"].as_str().unwrap_or_default().to_owned();
            events.push((
                "thread.activity",
                json!({"threadId":lookup.thread_id,"activity":activity}),
            ));
            events.push((
                "thread.status",
                thread_status_event(&tx, &lookup.thread_id, "running", None)?,
            ));
            tx.commit()?;
            Ok(Ok((
                started_at,
                activity_id,
                events,
                prepared,
                stale_provider_session,
                team_admission_for_db,
            )))
        })
        .await;
    let (started_at, activity_id, events, prepared, stale_provider_session, team_admission) =
        match admission {
            Ok(Ok(admission)) => admission,
            Ok(Err(response)) => return response,
            Err(_) => return auth::internal_error(),
        };
    if let Some(publish) = &state.user_events {
        for (kind, body) in events {
            publish(&binding.owner, kind, body);
        }
    }
    let dispatch_check = {
        let (auth, binding, started_at, activity_id, expected_handoff) = (
            state.auth.clone(),
            binding.clone(),
            started_at.clone(),
            activity_id.clone(),
            expected_handoff,
        );
        Arc::new(move || -> BoxFuture<'static, bool> {
            let (auth, binding, started_at, activity_id, expected_handoff) = (
                auth.clone(),
                binding.clone(),
                started_at.clone(),
                activity_id.clone(),
                expected_handoff.clone(),
            );
            let team_continuation = team_continuation.clone();
            Box::pin(async move {
                auth.with_database(move |db| {
                    let tx = rusqlite::Transaction::new_unchecked(
                        db,
                        rusqlite::TransactionBehavior::Deferred,
                    )?;
                    if let Some(team) = &team_continuation
                        && !team.may_continue_paired(
                            &tx,
                            &binding.thread_id,
                            &binding.owner,
                            binding.chat_session.as_deref(),
                            &binding.node,
                        )?
                    {
                        return Ok::<_, DbError>(false);
                    }
                    Ok::<_, DbError>(
                        binding.turn_is_current(&tx, &started_at, &activity_id)?
                            && !agent_control::AgentControlService::new(&tx, &String::new)
                                .is_halted(&binding.owner)?
                            && team_handoff_authority::for_thread(
                                &tx,
                                &binding.owner,
                                &binding.thread_id,
                            )? == expected_handoff,
                    )
                })
                .await
                .unwrap_or(false)
            })
        })
    };
    if prepared.is_some()
        || restart.is_some()
        || stale_provider_session
            .as_deref()
            .is_some_and(|stale| !stale.is_empty() && stale != binding.provider_session)
    {
        hub.clear_paired_steers(&binding.thread_id);
    }
    let mut dispatch_check: crate::ws::ProviderDispatchCheck = dispatch_check;
    let run_turn = async {
        if let Some(stale) = stale_provider_session.as_deref()
            && !stale.is_empty()
            && stale != binding.provider_session
            && hub
                .request_bound_provider_stop(
                    &binding.owner,
                    &binding.node,
                    stale,
                    dispatch_check.clone(),
                )
                .await
                .is_err()
        {
            eprintln!("Could not stop stale paired provider session during recovery");
        }
        let mut lease = None;
        if let Some((pending, options)) = prepared {
            let grant = pending.grant().ok_or(FilesystemRequestError::Unavailable)?;
            let check = dispatch_check.clone();
            let auth = state.auth.clone();
            let provider_hub = hub.clone();
            let authorized: crate::ws::ProviderDispatchCheck = Arc::new(move || {
                let (auth, grant, check) = (auth.clone(), grant.clone(), check.clone());
                let provider_hub = provider_hub.clone();
                Box::pin(async move {
                    check().await
                        && crate::providers::paired_mcp::provider_type(&grant.scope.provider_id)
                            .is_some_and(|kind| {
                                provider_hub.has_paired_provider(&grant.scope.node, kind)
                            })
                        && crate::runtime::tools_mount::paired_mcp_grant_is_current(&auth, &grant)
                            .await
                            .unwrap_or(false)
                })
            });
            // Never forward a device's startup error containing echoed credentials.
            let socket = hub
                .request_bound_provider_start(
                    &binding.owner,
                    &binding.node,
                    &binding.provider_session,
                    options,
                    authorized.clone(),
                )
                .await
                .map_err(|e| match e {
                    FilesystemRequestError::Remote(_) => {
                        FilesystemRequestError::Remote("Provider startup failed".into())
                    }
                    other => other,
                })?;
            dispatch_check = crate::ws::WsHub::check_provider_socket(authorized, socket.clone());
            if !dispatch_check().await {
                drop(pending);
                let cleanup: crate::ws::ProviderDispatchCheck = Arc::new({
                    let (auth, binding, at, id) = (
                        state.auth.clone(),
                        binding.clone(),
                        started_at.clone(),
                        activity_id.clone(),
                    );
                    move || {
                        let (auth, binding, at, id) =
                            (auth.clone(), binding.clone(), at.clone(), id.clone());
                        Box::pin(async move {
                            auth.with_database(move |db| {
                                Ok(binding.may_clean_up_start(db, &at, &id)?)
                            })
                            .await
                            .unwrap_or(false)
                        })
                    }
                });
                let check = crate::ws::WsHub::check_provider_socket(cleanup, socket);
                if hub
                    .request_bound_provider_stop(
                        &binding.owner,
                        &binding.node,
                        &binding.provider_session,
                        check,
                    )
                    .await
                    .is_err()
                {
                    eprintln!("Could not clean up late paired provider startup");
                }
                return Err(FilesystemRequestError::Unavailable);
            }
            lease = Some(pending);
        }
        let result = hub
            .request_bound_provider_turn(
                &binding.owner,
                &binding.node,
                &binding.provider_session,
                params,
                dispatch_check,
            )
            .await?;
        if let Some(pending) = lease
            && !pending.commit_session()
        {
            return Err(FilesystemRequestError::Unavailable);
        }
        Ok(result)
    };
    let failure = match run_turn.await {
        Ok(result) => {
            let answer = ["text", "answer", "content"]
                .iter()
                .find_map(|key| result.get(*key).and_then(Value::as_str))
                .map(str::to_owned);
            let team_delivery = team_admission
                .as_ref()
                .map(|admission| admission.id.clone());
            if result["completed"] == true
                && let Some(pending) = hub.take_paired_steer(
                    &binding.owner,
                    &binding.node,
                    &binding.thread_id,
                    &binding.provider_session,
                )
            {
                let params = json!({
                    "threadId": binding.thread_id,
                    "sessionId": binding.provider_session,
                    "providerThreadId": binding.provider_session,
                    "message": pending.message,
                });
                let follow_up = Box::pin(send_bound_remote_thread(
                    state.clone(),
                    hub,
                    binding.as_ref().clone(),
                    None,
                    Some((started_at.clone(), activity_id.clone())),
                    None,
                    params,
                    team_admission,
                    ("message", pending.summary, pending.payload),
                ))
                .await;
                // The exact-turn guard makes this a no-op after replacement admission
                // or a newer stop. A refused admission must not strand the prior turn.
                if !follow_up.status().is_success()
                    && complete_acknowledged_remote_turn(
                        &state,
                        binding,
                        started_at,
                        activity_id,
                        team_delivery,
                        answer,
                    )
                    .await
                    .is_err()
                {
                    return auth::internal_error();
                }
                return follow_up;
            }
            if result["completed"] == true
                && complete_acknowledged_remote_turn(
                    &state,
                    binding.clone(),
                    started_at,
                    activity_id,
                    team_delivery,
                    answer,
                )
                .await
                .is_err()
            {
                return auth::internal_error();
            }
            return response(
                200,
                json!({"ok":true,"remote":true,"nodeId":binding.node,"sessionId":binding.provider_session,"result":result}),
            );
        }
        Err(error) => error,
    };
    hub.clear_paired_steers(&binding.thread_id);
    let (code, error, provider_refused) = match failure {
        FilesystemRequestError::Remote(error) => (502, error, true),
        FilesystemRequestError::Permission => (403, "PERMISSION_DENIED".to_owned(), false),
        _ => (503, "REMOTE_NODE_UNAVAILABLE".to_owned(), false),
    };
    let lookup = binding.clone();
    let reason = error.clone();
    let team_delivery = team_admission
        .as_ref()
        .map(|admission| admission.id.clone());
    let status = state.auth.with_database(move |db| {
        let tx = rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)?;
        if !lookup.turn_is_current(&tx, &started_at, &activity_id)? {
            return Ok::<_, DbError>(None);
        }
        let mut events = Vec::new();
        if provider_refused
            && NodeCredentialsService::new(Some(&tx)).owner(&lookup.node)?.as_deref() == Some(lookup.owner.as_str())
            && NodePermissionsService::new(Some(&tx)).is_granted(&lookup.node, NodeCapability::Agent)
        {
            crate::services::paired_assistant::PairedAssistant::load(&tx, &lookup.thread_id)?
                .finish(&lookup.provider_session, None, &mut events)?;
        }
        let now = crate::security::protocols::now_iso8601();
        let status = if provider_refused {
            thread_recovery::mark_error(&tx, &lookup.thread_id, &reason, &now)?;
            lookup.current_status(&tx)?.unwrap_or_else(|| "error".to_owned())
        } else {
            // A transport failure can leave the worker alive. Keep its saved handle for stop.
            tx.execute("UPDATE agent_threads SET status = 'error', error = ?2, updated_at = ?3 WHERE id = ?1",
                rusqlite::params![lookup.thread_id, reason, now])?;
            "error".to_owned()
        };
        if let Some(delivery) = team_delivery.as_deref() {
            team_execution::settle(
                &tx,
                delivery,
                &lookup.owner,
                &lookup.thread_id,
                &status,
                Some(&reason),
                None,
            )?;
        }
        events.push(("thread.status", thread_status_event(&tx, &lookup.thread_id, &status, Some(&reason))?));
        tx.commit()?;
        Ok(Some(events))
    }).await;
    match status {
        Ok(Some(events)) => {
            if let Some(publish) = &state.user_events {
                for (kind, body) in events {
                    publish(&binding.owner, kind, body);
                }
            }
        }
        Ok(None) => {}
        Err(_) => return auth::internal_error(),
    }
    response(code, json!({"error":error}))
}

/// Admits one turn on the owned thread's session through the same provider, tool and consent
/// path as `/api/chat`. The result acknowledges admission. Progress and the outcome reach
/// clients through the thread status, its activities and the session event stream.
async fn admit_thread_turn(
    state: ChatRoutes,
    user: AuthUser,
    id: String,
    action: ThreadAction,
    body: Value,
    restart: Option<RestartAdmission<'_>>,
    start_guard: Option<ThreadStatusGuard>,
) -> Response {
    if action == ThreadAction::Steer && restart.is_none() && start_guard.is_none() {
        // Once the original turn starts draining, a transport disconnect cannot
        // abandon the replacement between its durable admission and startup.
        return tokio::spawn(admit_thread_turn_inner(
            state, user, id, action, body, None, None,
        ))
        .await
        .unwrap_or_else(|_| auth::internal_error());
    }
    admit_thread_turn_inner(state, user, id, action, body, restart, start_guard).await
}

async fn admit_thread_turn_inner(
    state: ChatRoutes,
    user: AuthUser,
    id: String,
    action: ThreadAction,
    body: Value,
    restart: Option<RestartAdmission<'_>>,
    start_guard: Option<ThreadStatusGuard>,
) -> Response {
    let message = body["message"].as_str().unwrap_or_default().to_owned();
    if message.trim().is_empty() || message.len() > 32 * 1024 {
        return response(
            400,
            json!({"error":"VALIDATION_ERROR","details":"message is required"}),
        );
    }
    // A follow-up may carry a new provider/model/effort/runtime selection
    // (e.g. the previous provider ran out of quota). Chat and thread are both
    // sessions, so a thread turn accepts the same per-turn fields as a chat
    // turn: absent fields keep the thread's stored selection, and a different
    // selection continues this same thread -- persona agent link, working
    // directory, branch and saved history preserved -- on a fresh provider
    // session. Steering reuses the live session and never switches. The new
    // selection is validated by the turn preparation below before anything
    // is persisted, so a failed switch keeps the previous provider.
    let requested_selection = if action == ThreadAction::Steer {
        SessionTurnSelection::default()
    } else {
        parse_session_turn_selection(&body)
    };
    let closure_selection = requested_selection.clone();
    let resuming = action == ThreadAction::Resume;
    let (owner, lookup) = (user.id.clone(), id.clone());
    let (query_owner, query_lookup) = (owner.clone(), lookup.clone());
    let row = state
        .auth
        .with_database(move |db| {
            use rusqlite::OptionalExtension;
            // All start paths use the same owner-checked binding. Never
            // allocate a personal chat, including on concurrent starts.
            if action == ThreadAction::Start {
                let tx = db.unchecked_transaction()?;
                let unbound = tx.query_row(
                    "SELECT working_directory FROM agent_threads WHERE id=?1 AND user_id=?2
                     AND session_id IS NULL AND status='idle' AND provider_session_id IS NULL",
                    rusqlite::params![query_lookup,query_owner], |r| r.get::<_,Option<String>>(0),
                ).optional()?;
                if let Some(directory) = unbound {
                    let execution = SessionService::new(&tx).create_thread_execution(
                        crate::services::sessions::CreateSession {
                            user_id: Some(query_owner.clone()), project_path: directory,
                            name: Some("Thread execution".into()), ..Default::default()
                        }, None,
                    )?;
                    if tx.execute("UPDATE agent_threads SET session_id=?2 WHERE id=?1 AND user_id=?3 AND session_id IS NULL AND status='idle'",
                        rusqlite::params![query_lookup,execution.id,query_owner])? != 1 {
                        return Ok(None);
                    }
                }
                tx.commit()?;
            }
            let row = db
                .query_row(
                    "SELECT session_id, status, pr_state, provider_id, model, reasoning_effort, \
                     execution_node_id, provider_session_id, working_directory, persona_agent_id \
                     FROM agent_threads WHERE id = ?1 AND user_id = ?2",
                    rusqlite::params![&query_lookup, &query_owner],
                    |row| {
                        Ok((
                            row.get::<_, Option<String>>(0)?,
                            row.get::<_, Option<String>>(1)?,
                            row.get::<_, Option<String>>(2)?,
                            row.get::<_, Option<String>>(3)?,
                            row.get::<_, Option<String>>(4)?,
                            row.get::<_, Option<String>>(5)?,
                            row.get::<_, Option<String>>(6)?,
                            row.get::<_, Option<String>>(7)?,
                            row.get::<_, Option<String>>(8)?,
                            row.get::<_, Option<String>>(9)?,
                        ))
                    },
                )
                .optional()?;
            let Some((
                session,
                status,
                pr,
                stored_provider,
                stored_model,
                stored_effort,
                node,
                provider_session,
                directory,
                persona_agent_id,
            )) = row
            else {
                return Ok::<_, DbError>(None);
            };
            let creator = team_handoff_authority::creator_authority(db, &query_owner, &query_lookup)?;
            if creator.as_ref().is_some_and(|creator| {
                !creator.allows_binding(persona_agent_id.as_deref(), directory.as_deref())
            }) {
                return Ok(None);
            }
            let persona_agent = match persona_agent_id.as_deref() {
                Some(_) if db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM session_state WHERE session_id=? AND key='thread.generalWork')",
                    [&query_lookup], |row| row.get::<_, bool>(0),
                )? => return Ok(None),
                Some(agent_id) if resuming => {
                    crate::routes::threads::select_persona_agent(db, agent_id, &query_owner)?
                }
                _ => None,
            };
            let stored = StoredTurnSelection {
                provider_id: stored_provider.as_deref(),
                model: stored_model.as_deref(),
                reasoning_effort: stored_effort.as_deref(),
            };
            // Resume without an explicit pick falls back to the linked persona
            // profile's provider/model, else the thread's stored selection.
            // An explicit pick (e.g. after a quota failure) wins over the profile.
            let (_provider_changed, effective_provider, effective_model_value, effective_effort) =
                if resuming {
                    let agent_provider = persona_agent
                        .as_ref()
                        .and_then(|agent| agent["providerId"].as_str());
                    let agent_model = persona_agent
                        .as_ref()
                        .and_then(|agent| agent["model"].as_str())
                        .map(str::to_owned);
                    let provider = closure_selection
                        .provider_id
                        .clone()
                        .or_else(|| agent_provider.map(str::to_owned))
                        .or_else(|| stored_provider.clone());
                    let provider_changed = provider.as_deref() != stored_provider.as_deref();
                    let model = match &closure_selection.model {
                        Some(model) => model.clone(),
                        None if closure_selection.provider_id.is_some() => {
                            if agent_provider.is_some() && provider.as_deref() == agent_provider {
                                agent_model
                            } else {
                                None
                            }
                        }
                        None => {
                            if persona_agent.is_some() {
                                agent_model
                            } else {
                                stored_model.clone()
                            }
                        }
                    };
                    let effort = match &closure_selection.reasoning_effort {
                        Some(effort) => effort.clone(),
                        None if provider_changed => None,
                        None => stored_effort.clone(),
                    };
                    (provider_changed, provider, model, effort)
                } else {
                    let provider_changed =
                        turn_provider_changed(stored.provider_id, &closure_selection);
                    (
                        provider_changed,
                        effective_provider_id(stored.provider_id, &closure_selection),
                        effective_model(stored.model, provider_changed, &closure_selection),
                        effective_reasoning_effort(
                            stored.reasoning_effort,
                            provider_changed,
                            &closure_selection,
                        ),
                    )
                };
            let selection_changed = session_turn_selection_differs(&stored, &closure_selection)
                || effective_provider.as_deref() != stored.provider_id
                || effective_model_value.as_deref() != stored.model
                || effective_effort.as_deref() != stored.reasoning_effort;
            let handoff = team_handoff_authority::for_thread(db, &query_owner, &query_lookup)?;
            // A scheduled check can create a scoped Jait child. Verify its
            // existing creator grant and recorded source; the same provider
            // still enforces the inherited allowlist during the child turn.
            let scoped_check_child = if let Some(creator) = &creator
                && creator.handoff.self_check
                && creator.handoff.allowed_tools.is_some()
                && handoff.as_ref() == Some(&creator.handoff)
                && effective_provider.as_deref() == Some("jait")
                && node.as_deref().is_none_or(|node| node.is_empty() || node == "gateway")
            {
                db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM agent_threads source
                     JOIN session_state marker ON marker.session_id=source.id AND marker.key=?1
                     WHERE source.id=?2 AND source.user_id=?3 AND source.persona_agent_id=?4
                       AND source.working_directory=?5 AND NOT EXISTS (
                           SELECT 1 FROM team_room_deliveries WHERE session_id=?6))",
                    rusqlite::params![
                        crate::services::persona_self_check::PERSONA_SELF_CHECK_SCOPE,
                        &creator.handoff.consent_session_id, &query_owner,
                        &creator.persona_agent_id, &creator.project_root, &query_lookup,
                    ],
                    |row| row.get::<_, bool>(0),
                )?
            } else {
                false
            };
            let selection = TurnSelection {
                temporary_context: None,
                provider: turn_provider_key(effective_provider.as_deref()).map(str::to_owned),
                model: effective_model_value.clone(),
                reasoning_effort: effective_effort.clone(),
                response_style: None,
                ask_mode: false,
                swarm_mode: false,
                plan_mode: false,
                operator_acp: false,
                terminal_node: None,
                routed_backend: None,
                routed_label: None,
                persona: Default::default(),
                handoff: handoff.clone(),
                assigned_check: None,
                thread_execution: true,
                runtime_mode: Some(crate::providers::contracts::RuntimeMode::FullAccess),
            };
            let repository_device = match (selection.provider.as_ref(), directory.as_deref()) {
                (Some(_), Some(directory)) => {
                    thread_repository_device(db, &query_owner, directory)?
                }
                _ => None,
            };
            let binding = (
                session,
                status,
                pr,
                selection,
                effective_provider,
                effective_model_value,
                effective_effort,
                node,
                provider_session,
                selection_changed,
                directory,
            );
            Ok(Some((binding, handoff, repository_device, scoped_check_child)))
        })
        .await;
    let (
        (
            session_id,
            status,
            pr_state,
            mut selection,
            effective_provider,
            effective_model_value,
            effective_effort,
            mut execution_node,
            provider_session_id,
            selection_changed,
            working_directory,
        ),
        handoff,
        repository_device,
        scoped_check_child,
    ) = match row {
        Ok(Some(row)) => row,
        Ok(None) => return response(404, json!({"error":"Thread not found"})),
        Err(_) => return auth::internal_error(),
    };
    // TS team-handoff fences (threads.ts start/send/steer): a supervised
    // legacy handoff is refused first; a tool-limited handoff may only run
    // on the `jait` provider, which enforces the limit locally.
    if let Some(ThreadStatusGuard::Scheduled(admission)) = &start_guard {
        if action != ThreadAction::Start
            || !handoff
                .as_ref()
                .is_some_and(|grant| admission.matches_grant(&id, grant))
            || !admission.matches_start(
                &id,
                effective_provider.as_deref(),
                working_directory.as_deref(),
            )
            || provider_session_id.is_some()
            || execution_node.is_some()
            || repository_device.is_some()
        {
            return response(403, json!({"error":"SELF_CHECK_SCOPE_CHANGED"}));
        }
        selection.assigned_check = admission.assigned_check();
        // Never substitute the operator's default CLI for a tool-free native check.
        selection.provider = effective_provider.clone();
        selection.runtime_mode = Some(
            if handoff
                .as_ref()
                .is_some_and(|grant| !grant.requires_supervision())
            {
                crate::providers::contracts::RuntimeMode::FullAccess
            } else {
                crate::providers::contracts::RuntimeMode::Supervised
            },
        );
    } else if let Some(grant) = &handoff {
        if grant.requires_supervision() && !scoped_check_child {
            return response(
                403,
                json!({"error": "Start a new assignment to authorize this legacy chat handoff."}),
            );
        }
        let limited =
            grant.allowed_tools.is_some() && effective_provider.as_deref() != Some("jait");
        const START_MESSAGE: &str = "The provider cannot enforce this team handoff's tool limits.";
        const ACTIVE_MESSAGE: &str =
            "The active thread cannot enforce this team handoff's permissions.";
        match action {
            ThreadAction::Start if limited => {
                return response(403, json!({"error": START_MESSAGE}));
            }
            ThreadAction::Send | ThreadAction::Steer if limited => {
                return response(403, json!({"error": ACTIVE_MESSAGE}));
            }
            _ => {}
        }
        if grant.self_check && provider_session_id.is_some() {
            // Provenance available here is the gateway session bound to the
            // recorded provider session at start. A recorded session with no
            // valid bound gateway session was not started for this thread by
            // this gateway. Steer has no stale exemption in TS; Send keeps it
            // for native sessions (restart path below recreates them) but not
            // for paired-node sessions, which are not provably stale here.
            let bound = session_id.as_deref().is_some_and(valid_session);
            let paired = execution_node
                .as_deref()
                .is_some_and(|node| !node.is_empty() && node != "gateway");
            if !bound && (action == ThreadAction::Steer || (action == ThreadAction::Send && paired))
            {
                return response(403, json!({"error": ACTIVE_MESSAGE}));
            }
        }
    }
    let has_remote_node = execution_node
        .as_deref()
        .is_some_and(|node| !node.is_empty() && node != "gateway");
    if !has_remote_node
        && !matches!(&start_guard, Some(ThreadStatusGuard::Scheduled(_)))
        && action != ThreadAction::Steer
        && !matches!(selection.provider.as_deref(), Some("jait"))
        && let (Some(directory), Some(provider_id), Some(nodes_handle)) = (
            working_directory.as_deref(),
            selection.provider.as_deref(),
            state.filesystem_nodes.as_ref(),
        )
    {
        let requires_remote =
            repository_device.is_some() || !std::path::Path::new(directory).exists();
        if requires_remote {
            let snapshot = nodes_handle.nodes(&owner).await;
            if let Some(node) = snapshot.as_array().and_then(|nodes| {
                select_remote_node_for_provider(
                    nodes,
                    directory,
                    provider_id,
                    repository_device.as_deref(),
                )
            }) {
                let (update_owner, update_id, update_node) =
                    (owner.clone(), lookup.clone(), node.clone());
                let _ = state
                    .auth
                    .with_database(move |db| {
                        db.execute(
                            "UPDATE agent_threads SET execution_node_id = ?1 \
                                 WHERE id = ?2 AND user_id = ?3",
                            rusqlite::params![update_node, update_id, update_owner],
                        )?;
                        Ok::<_, DbError>(())
                    })
                    .await;
                execution_node = Some(node);
            }
        }
    }
    let remote_node = execution_node
        .as_deref()
        .filter(|node| !node.is_empty() && *node != "gateway");
    let initial_team = match &start_guard {
        Some(ThreadStatusGuard::TeamStart(admission)) => {
            if admission.handoff != handoff {
                return response(403, json!({"error":"TEAM_DELIVERY_SCOPE_CHANGED"}));
            }
            Some(admission.clone())
        }
        _ => None,
    };

    let status = status.unwrap_or_default();
    if action == ThreadAction::Steer
        && (status != "running"
            || (remote_node.is_some()
                && !provider_session_id.as_deref().is_some_and(valid_session)))
    {
        return response(
            409,
            json!({"error":"CONFLICT","details":"No running thread session to steer"}),
        );
    }

    if let Some(node) = remote_node {
        let connected = state
            .ws_hub
            .as_ref()
            .and_then(|slot| slot.lock().ok()?.clone())
            .is_some_and(|hub| hub.has_connected_paired_node(node));
        if !connected {
            return response(503, json!({"error":"REMOTE_NODE_UNAVAILABLE"}));
        }
    }

    if action == ThreadAction::Resume {
        if !matches!(status.as_str(), "error" | "interrupted" | "blocked")
            || matches!(pr_state.as_deref(), Some("merged" | "closed"))
        {
            return response(
                409,
                json!({"error":"Only stopped or failed work can be resumed"}),
            );
        }
    } else if action != ThreadAction::Steer && status == "running" {
        return response(409, json!({"error":"A turn is already in progress"}));
    }
    if let Err(error) = check_thread_halt(&state, &user.id, action).await {
        return *error;
    }
    let needs_remote_start = (selection_changed && remote_node.is_some())
        || matches!(action, ThreadAction::Start | ThreadAction::Resume)
        || (action == ThreadAction::Send
            && status == "completed"
            && provider_session_id
                .as_deref()
                .is_none_or(|id| !valid_session(id)));
    if remote_node.is_none() && repository_device.is_some() {
        // Startup needs a freshly authorized provider session and scoped MCP binding.
        // An existing provider handle or a gateway chat ID cannot stand in for it.
        return response(503, json!({"error":"REMOTE_NODE_UNAVAILABLE"}));
    }
    if let Some(node) = remote_node {
        let team_admission = match start_guard {
            Some(ThreadStatusGuard::TeamStart(admission)) => Some(admission),
            Some(_) => return response(503, json!({"error":"REMOTE_NODE_UNAVAILABLE"})),
            None => None,
        };
        let steer = action == ThreadAction::Steer;
        let mut startup = None;
        let fresh;
        let remote_session = if needs_remote_start {
            let (Some(grants), Some(provider)) =
                (state.paired_mcp.clone(), effective_provider.as_deref())
            else {
                return response(503, json!({"error":"REMOTE_NODE_UNAVAILABLE"}));
            };
            if restart.as_ref().is_some_and(|restart| {
                session_id.as_deref() != Some(restart.session_id) || restart.stopped.is_cancelled()
            }) || repository_device
                .as_deref()
                .is_some_and(|device| device != node)
                || !session_id.as_deref().is_some_and(valid_session)
            {
                return response(503, json!({"error":"REMOTE_NODE_UNAVAILABLE"}));
            }
            let routed = if provider == "auto" {
                let hub = state
                    .ws_hub
                    .as_ref()
                    .and_then(|slot| slot.lock().ok()?.clone());
                let (Some(hub), Some(accounts), Some(session_id)) = (
                    hub,
                    state.provider_directory.as_ref(),
                    session_id.as_deref(),
                ) else {
                    return response(503, json!({"error":"REMOTE_NODE_UNAVAILABLE"}));
                };
                let session = match owned_session(&state, &user.id, session_id).await {
                    Ok(session) => session,
                    Err(error) => return *error,
                };
                let paired = crate::runtime::auto_provider::Paired {
                    node,
                    hub: &hub,
                    accounts,
                };
                if let Err(error) = route_auto(
                    &state,
                    &user.id,
                    &session,
                    &message,
                    &mut selection,
                    true,
                    Some(node),
                    Some(paired),
                    false,
                )
                .await
                {
                    return *error;
                }
                match (selection.provider.take(), selection.model.take()) {
                    (Some(provider), Some(model)) => Some((provider, model)),
                    _ => return auth::internal_error(),
                }
            } else {
                None
            };
            startup = Some(RemoteStart {
                previous_status: status.clone(),
                previous_session: provider_session_id.clone(),
                provider: provider.to_owned(),
                routed,
                grants,
            });
            fresh = crate::db::identifiers::uuidv7().to_string();
            Some(fresh.as_str())
        } else {
            provider_session_id.as_deref().filter(|s| valid_session(s))
        };
        let Some(remote_session) = remote_session else {
            return match action {
                ThreadAction::Send if status != "completed" => response(
                    409,
                    json!({"error":"Thread has no active session — use /start instead"}),
                ),
                _ => response(503, json!({"error":"REMOTE_NODE_UNAVAILABLE"})),
            };
        };
        if let Some(hub) = state
            .ws_hub
            .as_ref()
            .and_then(|slot| slot.lock().ok().and_then(|g| g.clone()))
        {
            if steer {
                let (_, summary, payload) = thread_message_activity(&body, &message);
                hub.queue_paired_steer(crate::ws::PendingPairedSteer {
                    owner: user.id.clone(),
                    node: node.to_owned(),
                    thread_id: id.clone(),
                    provider_session: remote_session.to_owned(),
                    message: message.clone(),
                    summary,
                    payload,
                });
                return response(200, json!({"ok":true,"steered":true,"status":"queued"}));
            }
            if let Some(start) = &startup
                && !crate::providers::paired_mcp::provider_type(start.selected_provider())
                    .is_some_and(|kind| hub.has_paired_provider(node, kind))
            {
                return response(503, json!({"error":"REMOTE_NODE_UNAVAILABLE"}));
            }
            let mut params = json!({
                "threadId": id,
                "sessionId": remote_session,
                "providerThreadId": remote_session,
                "message": message,
            });
            if let Some(attachments) = body["attachments"].as_array() {
                let images: Vec<&str> = attachments.iter().filter_map(Value::as_str).collect();
                if !images.is_empty() {
                    params["attachments"] = json!(images);
                }
            }
            let binding = RemoteThreadBinding {
                owner: user.id,
                thread_id: id,
                chat_session: session_id.clone(),
                node: node.to_owned(),
                provider_session: remote_session.to_owned(),
            };
            let activity = thread_message_activity(&body, &message);
            let recovery =
                restart.map(|restart| (restart.session_id.to_owned(), restart.stopped.clone()));
            // The caller can disconnect while the paired provider is still processing the turn.
            return tokio::spawn(send_bound_remote_thread(
                state,
                hub,
                binding,
                startup,
                None,
                recovery,
                params,
                team_admission,
                activity,
            ))
            .await
            .unwrap_or_else(|_| auth::internal_error());
        }
        return response(503, json!({"error":"REMOTE_NODE_UNAVAILABLE"}));
    }
    let Some(session_id) = session_id.filter(|s| valid_session(s)) else {
        return response(409, json!({"error":"Thread has no execution session"}));
    };
    if restart
        .as_ref()
        .is_some_and(|restart| restart.session_id != session_id || restart.stopped.is_cancelled())
    {
        return response(409, json!({"error":"THREAD_RECOVERY_CANCELLED"}));
    }
    if let Err(error) = owned_session(&state, &user.id, &session_id).await {
        return *error;
    }
    let team_steer = if action == ThreadAction::Steer {
        match state
            .drain_for_local_steer(&user.id, &id, &session_id)
            .await
        {
            Ok(handoff) => handoff,
            Err(error) => return error,
        }
    } else {
        None
    };
    let lease = match state.admit(&user.id, &session_id, true) {
        Ok(lease) => lease,
        Err(error) => return *error,
    };
    if let Err(error) = check_thread_halt(&state, &user.id, action).await {
        return *error;
    }
    let session = match local_turn_session(&state, &user.id, &session_id).await {
        Ok(session) => session,
        Err(error) => return *error,
    };
    let project_root = session
        .project_path
        .as_ref()
        .map(PathBuf::from)
        .unwrap_or_else(|| state.project_root.clone());
    if !project_root.is_absolute() {
        return response(409, json!({"error":"SESSION_PROJECT_ROOT_INVALID"}));
    }
    // Human thread messages (start/send/resume/steer and queued drains of
    // human messages) refresh the ACP idle lease, mirroring
    // `cliSessionIdle.recordUserMessage` in the TypeScript thread routes.
    // Gateway recovery (`restart`) and automatic team/todo starts
    // (`start_guard`) must not extend the lease.
    if restart.is_none() && start_guard.is_none() {
        state.factory.record_user_message(&session_id);
    }
    let cancellation = lease.cancellation.clone();
    let restart_stopped = || async {
        match &restart {
            Some(restart) => restart.stopped.wait_cancelled().await,
            None => std::future::pending().await,
        }
    };
    if selection.provider.as_deref() == Some("auto") {
        // Paired remote accounts route thread turns exactly like chat turns:
        // resolve the chat node, then offer the paired catalog when a hub and
        // account directory are live (TS `routeAuto` remote scope).
        let node = match auto_chat_node(&state, &user.id, &session).await {
            Ok(node) => node,
            Err(error) => return *error,
        };
        let remote_node = (node != "gateway").then_some(node.as_str());
        let hub = state
            .ws_hub
            .as_ref()
            .and_then(|slot| slot.lock().ok()?.clone());
        let accounts = state.provider_directory.as_ref();
        let paired = match (remote_node, hub.as_deref(), accounts) {
            (Some(node), Some(hub), Some(accounts)) => {
                Some(crate::runtime::auto_provider::Paired {
                    node,
                    hub,
                    accounts,
                })
            }
            _ => None,
        };
        let routed = tokio::select! {biased;
            _=restart_stopped()=>return response(409,json!({"error":"THREAD_RECOVERY_CANCELLED"})),
            _=cancellation.wait_cancelled()=>return response(409,json!({"error":"CHAT_CANCELLED"})),
            routed=route_auto(&state,&user.id,&session,&message,&mut selection,true,remote_node,paired,false)=>routed,
        };
        if let Err(error) = routed {
            return *error;
        }
    }
    let runtime_mode = selection.handoff.as_ref().map_or_else(
        || {
            selection
                .runtime_mode
                .map_or(RuntimeMode::Supervised, Into::into)
        },
        |grant| grant.executor_runtime_mode(),
    );
    let prepared = tokio::select! {biased;
        _=restart_stopped()=>return response(409,json!({"error":"THREAD_RECOVERY_CANCELLED"})),
        _=cancellation.wait_cancelled()=>return response(409,json!({"error":"CHAT_CANCELLED"})),
        result=tokio::time::timeout(Duration::from_secs(10),state.factory.prepare(user.clone(),session,selection))=>match result{
            Ok(Ok(prepared))=>prepared,
            Ok(Err(PrepareError::Refused{status,code}))=>return response(status,json!({"error":code})),
            _=>return response(503,json!({"error":"CHAT_CONFIGURATION_UNAVAILABLE"})),
        },
    };
    let context = ToolExecutionContext {
        user_id: user.id.clone(),
        session_id: session_id.clone(),
        action_id: uuid::Uuid::new_v4().to_string(),
        project_root,
        origin: ExecutionOrigin::Agent,
        runtime_mode,
        cancellation: cancellation.clone(),
        on_output: None,
        on_nested_event: None,
    };
    let uploads = if matches!(&start_guard, Some(ThreadStatusGuard::TeamStart(_))) {
        let Some(uploads) = crate::runtime::chat_attachments::Uploads::parse(&body) else {
            return response(400, json!({"error":"INVALID_ATTACHMENTS"}));
        };
        uploads
    } else {
        Default::default()
    };
    let mut body = body;
    let display_segments = if uploads.is_empty() {
        None
    } else {
        let shown = body["displayContent"].as_str().unwrap_or(&message);
        let Some(display) = uploads.add_display_segments(shown, None) else {
            return response(400, json!({"error":"INVALID_ATTACHMENTS"}));
        };
        body["displaySegments"] = serde_json::from_str(&display).expect("encoded display segments");
        Some(display)
    };
    let store = match SqliteTurnStore::new(state.auth.clone(), user.id.clone(), session_id.clone())
        .map(|store| {
            store
                .with_events(state.events.clone())
                .with_database_owner(state.active.database_owner.clone())
                .with_thread_turn(id.clone(), cancellation.clone(), state.user_events.clone())
                .with_display_segments(display_segments)
        }) {
        Ok(store) => store,
        Err(_) => return auth::internal_error(),
    };
    if store.check_turn_ready().await.is_err() {
        return response(503, json!({"error":"CHAT_STREAM_CAPACITY_UNAVAILABLE"}));
    }
    let admitted_upload = if uploads.is_empty() {
        None
    } else {
        let mut admitted = match state
            .manager
            .prepare(&prepared.config, &store, &context)
            .await
        {
            Ok(admitted) => admitted,
            Err(SessionTurnError::SessionBusy) => {
                return response(409, json!({"error":"CHAT_BUSY"}));
            }
            Err(SessionTurnError::Turn(TurnError::Cancelled)) => {
                return response(409, json!({"error":"CHAT_CANCELLED"}));
            }
            Err(_) => return response(503, json!({"error":"CHAT_ADMISSION_UNAVAILABLE"})),
        };
        match upload_event(&state, uploads, message.clone()).await {
            Ok(event) => admitted.upload_event = Some(event),
            Err(refusal) => return refusal,
        }
        if admitted
            .validate_user_content(&message, prepared.config.max_history_bytes)
            .is_err()
        {
            return response(503, json!({"error":"CHAT_ADMISSION_UNAVAILABLE"}));
        }
        Some(admitted)
    };
    let activity = thread_message_activity(&body, &message);
    // The new selection reached this point only after 'prepare' accepted it,
    // so applying it here -- in the transaction that marks the thread running
    // -- can never leave the thread switched to a provider that refused it.
    // A model change never changes stored runtime permissions.
    let selection_update = selection_changed.then(|| ThreadSelectionUpdate {
        provider_id: effective_provider.clone(),
        model: effective_model_value.clone(),
        reasoning_effort: effective_effort.clone(),
    });
    let local_team = team_steer
        .as_ref()
        .map(|steer| steer.previous.admission.clone())
        .or(initial_team)
        .map(|admission| {
            Arc::new(LocalTeamTurn {
                admission,
                redirecting: AtomicBool::new(false),
            })
        });
    if let Some(team) = &local_team {
        let mut turns = state.active.turns.lock().unwrap();
        let turn = turns.get_mut(&session_id).expect("admitted thread lease");
        turn.local_team = Some(team.clone());
    }
    let update = match write_thread_status(
        &state.auth,
        &user.id,
        &id,
        "running",
        None,
        Some(activity),
        restart.map_or_else(
            || {
                if let Some(steer) = &team_steer {
                    ThreadStatusGuard::TeamSteerStart {
                        handoff: steer.clone(),
                        session: session_id.clone(),
                        turn: cancellation.clone(),
                    }
                } else {
                    start_guard.unwrap_or_else(|| ThreadStatusGuard::Start(handoff.clone()))
                }
            },
            |restart| ThreadStatusGuard::Recovery {
                handoff: handoff.clone(),
                session_id: session_id.clone(),
                stopped: restart.stopped.clone(),
                turn: Some(cancellation.clone()),
            },
        ),
        selection_update,
    )
    .await
    {
        Ok(Some(saved)) => saved,
        Ok(None) if team_steer.is_some() => {
            return steering_conflict("The running team assignment changed");
        }
        Ok(None) => return response(404, json!({"error":"Thread not found"})),
        Err(()) => return auth::internal_error(),
    };
    state.events.clear_failure(&session_id);
    let emit_status = || {
        if let Some(events) = &state.thread_events {
            events("thread.status", update.status);
        }
    };
    let emit_activity = || {
        if let (Some(events), Some(activity)) = (&state.user_events, update.message) {
            events(
                &user.id,
                "thread.activity",
                json!({"threadId":id,"activity":activity}),
            );
        }
    };
    // The manager receives status first on start/resume, and activity first on send.
    if action == ThreadAction::Send {
        emit_activity();
        emit_status();
    } else {
        emit_status();
        emit_activity();
    }
    let acp = prepared.steering.is_some();
    let store = if acp {
        store.with_immediate_stream_writes()
    } else {
        store
    };
    let (sender, mut receiver) = mpsc::channel(state.limits.channel_capacity);
    tokio::spawn(async move { while receiver.recv().await.is_some() {} });
    let serial = Arc::new(tokio::sync::Mutex::new(()));
    let flags = StreamFlags::default();
    let ws_session_events = state
        .session_events
        .clone()
        .map(|sink| (sink, context.user_id.clone(), session_id.clone()));
    let sink = event_sink(
        sender.clone(),
        cancellation.clone(),
        state.limits.clone(),
        store.clone(),
        serial.clone(),
        flags.clone(),
        ws_session_events.clone(),
    );
    let batch = acp.then(|| ScopedBatchSink {
        sink_ptr: Arc::as_ptr(&sink) as *const () as usize,
        batch: event_batch_sink(
            sender.clone(),
            cancellation.clone(),
            state.limits.clone(),
            store.clone(),
            serial.clone(),
            flags.clone(),
            ws_session_events,
        ),
    });
    let manager = state.manager.clone();
    let auth_state = state.auth.clone();
    let thread_events = state.thread_events.clone();
    let thread_completion = state.thread_completion.clone();
    let team_wake = state.team_wake.clone();
    let user_events = state.user_events.clone();
    let thread_id = id.clone();
    let active = state.active.clone();
    let drain_routes = state.clone();
    tokio::spawn(async move {
        let _lease = lease;
        let turn = SessionTurn {
            config: prepared.config,
            provider: &*prepared.provider,
            tools: &*prepared.tools,
            store: &store,
            context: &context,
            user_content: message,
            synthetic: None,
            sink,
        };

        let run = async {
            let mut admitted = match admitted_upload {
                Some(admitted) => admitted,
                None => {
                    manager
                        .prepare(&turn.config, turn.store, turn.context)
                        .await?
                }
            };
            // Attach trusted core instructions for this turn only. Preserve the
            // original user message, upload event, and team handoff permissions.
            if let Some(skills) = &drain_routes.turn_skills
                && let Some(loaded) = crate::runtime::chat_turn::bounded(
                    skills.load_worker(&auth_state, turn.context, &thread_id, &turn.user_content),
                    &cancellation,
                    admitted.deadline(),
                )
                .await
                .ok()
                .flatten()
            {
                admitted.add_system_context(
                    loaded.block,
                    Some(loaded.card),
                    &turn.user_content,
                    turn.config.max_history_bytes,
                );
            }
            manager.run_prepared(turn, admitted, None).await
        };
        let result = match batch {
            Some(batch) => ACTIVE_BATCH_SINK.scope(batch, run).await,
            None => run.await,
        };
        let _serial = serial.lock().await;
        flags.closed.store(true, Ordering::Release);
        if matches!(&result, Err(SessionTurnError::Turn(TurnError::Cancelled)))
            && active.closed.load(Ordering::Acquire)
        {
            return;
        }
        let (event, status, error) = match &result {
            _ if flags.stream_failed.load(Ordering::Acquire) => (
                json!({"type":"error","message":"Chat stream could not be persisted"}),
                "error",
                Some("Chat stream could not be persisted"),
            ),
            Ok(outcome) => (
                json!({"type":"done","session_id":session_id,"prompt_count":null,"remaining_prompts":null,"rounds":outcome.rounds}),
                "completed",
                None,
            ),
            Err(SessionTurnError::Turn(TurnError::Cancelled)) => (
                json!({"type":"done","session_id":session_id,"cancelled":true,"prompt_count":null,"remaining_prompts":null}),
                "interrupted",
                None,
            ),
            Err(error) => (
                public_error_event(error),
                "error",
                Some(public_error(error)),
            ),
        };

        let _ = store.append_stream_terminal(event).await;
        let assistant_activity = match &result {
            Ok(outcome) if status == "completed" && !outcome.content.trim().is_empty() => Some((
                "message",
                crate::services::thread_provider_events::js_slice_500(outcome.content.trim()),
                json!({"role":"assistant","content":outcome.content}),
            )),
            _ => None,
        };
        // A stop fences both the final status and the activities that precede it.

        if let Ok(Some(update)) = write_thread_status(
            &auth_state,
            &context.user_id,
            &thread_id,
            status,
            error,
            assistant_activity,
            local_team.map_or(ThreadStatusGuard::Finish, ThreadStatusGuard::TeamFinish),
            None,
        )
        .await
        {
            if let (Some(events), Some(activity)) = (&user_events, update.message) {
                events(
                    &context.user_id,
                    "thread.activity",
                    json!({
                        "threadId": thread_id,
                        "event": {
                            "type": "message",
                            "sessionId": session_id,
                            "role": "assistant",
                            "content": activity["payload"]["content"],
                        },
                        "activity": activity,
                    }),
                );
            }
            if let (Some(events), Some(activity)) = (&user_events, update.terminal_activity) {
                let event = match error {
                    Some(error) => {
                        json!({"type":"session.error", "sessionId":session_id, "error":error})
                    }
                    None => json!({"type":"turn.completed", "sessionId":session_id}),
                };
                events(
                    &context.user_id,
                    "thread.activity",
                    json!({
                        "threadId": thread_id,
                        "event": event,
                        "activity": activity,
                    }),
                );
            }
            if let Some(events) = thread_events {
                events("thread.status", update.status);
            }
            if let (Some(deliver), Some(notification)) = (thread_completion, update.notification) {
                deliver(&context.user_id, notification);
            }
            drain_routes.drain_all_queued_threads_soon();
        }
        team_wake.notify_one();
        drop(sender);
    });
    if action == ThreadAction::Steer {
        return response(200, json!({"ok":true,"steered":true,"status":"running"}));
    }
    response(200, json!({"ok":true,"threadId":id,"status":"running"}))
}

fn notifiable_turn_error(error: &SessionTurnError) -> bool {
    matches!(error, SessionTurnError::Turn(cause)
        if !matches!(cause, TurnError::Cancelled | TurnError::RoundLimit
            | TurnError::Persistence(_) | TurnError::EventConsumer))
}

fn public_error_event(error: &SessionTurnError) -> Value {
    let message = public_error(error);
    if let SessionTurnError::Turn(TurnError::ProviderHttp { status, .. }) = error {
        json!({"type":"error","message":message,"status":status})
    } else {
        json!({"type":"error","message":message})
    }
}

fn public_error(error: &SessionTurnError) -> &'static str {
    match error {
        SessionTurnError::SessionBusy => "A turn is already active",
        SessionTurnError::Capacity => "Chat capacity unavailable",
        SessionTurnError::Turn(TurnError::TimedOut) => "Chat turn timed out",
        SessionTurnError::Turn(TurnError::RoundLimit | TurnError::ToolCallLimit) => {
            "Chat turn reached its execution limit"
        }
        SessionTurnError::Turn(TurnError::HistoryLimit) => "Chat history limit reached",
        SessionTurnError::Turn(TurnError::ProviderContextLimit) => {
            crate::tools::request_context::CONTEXT_ADMISSION_ERROR
        }
        SessionTurnError::Turn(TurnError::SettingRejected(message)) => message,
        // Provider details can contain credentials. Expose only a fixed message
        // for the same non-retryable limit from ACP and compatible HTTP APIs.
        SessionTurnError::Turn(
            TurnError::ProviderHttp {
                status: 429,
                message,
            }
            | TurnError::Provider(message),
        ) if message == crate::providers::openai_stream::FREE_USAGE_LIMIT
            || message
                .to_ascii_lowercase()
                .contains("free usage limit reached")
            || message.contains("FreeUsageLimitError") =>
        {
            crate::providers::openai_stream::FREE_USAGE_LIMIT
        }
        SessionTurnError::Turn(TurnError::Provider(message))
            if message
                .to_ascii_lowercase()
                .contains("your workspace is out of credits") =>
        {
            "The provider workspace is out of credits."
        }
        SessionTurnError::Turn(TurnError::ProviderHttp { status, .. }) => {
            credential_failure_message(*status).unwrap_or(match status {
                429 => "The provider rate limit was reached.",
                500..=599 => "The provider returned a server error.",
                _ => "The provider rejected the request.",
            })
        }
        SessionTurnError::Turn(TurnError::ProviderStreamRetryExhausted) => {
            "The provider kept failing after 5 retries."
        }
        SessionTurnError::Turn(TurnError::Provider(message)) => {
            // ACP and streaming clients can include secrets in the diagnostic.
            let detail = message.to_ascii_lowercase();
            if crate::providers::acp_provider::is_local_delivery_error(message) {
                use crate::providers::acp_provider::{
                    ACP_DELIVERY_FULL, ACP_DELIVERY_IO, ACP_DELIVERY_STALLED,
                };
                match message.as_str() {
                    ACP_DELIVERY_FULL => {
                        "Chat storage fell behind and the pending update buffer filled."
                    }
                    ACP_DELIVERY_STALLED => {
                        "The gateway could not save chat updates for 60 seconds."
                    }
                    ACP_DELIVERY_IO => "The gateway could not buffer pending chat updates on disk.",
                    _ => "The gateway could not keep up with provider events.",
                }
            } else if detail.contains("connection closed")
                || detail.contains("stream disconnected")
                || detail.contains("broken pipe")
                || detail.contains("connection reset")
            {
                "The provider disconnected before the reply finished."
            } else if detail.contains("timed out")
                || detail.contains("timeout")
                || detail.contains("did not start in time")
            {
                "The provider request timed out."
            } else if detail.starts_with("acp spawn failed") || detail.starts_with("spawn(") {
                "The gateway could not start the provider."
            } else if detail.starts_with("acp transport error") {
                "Communication with the provider failed."
            } else if detail.contains("stopped retrying after") {
                "The provider request failed after repeated attempts."
            } else {
                "The provider failed to complete the reply."
            }
        }
        SessionTurnError::Storage(_) | SessionTurnError::Turn(TurnError::Persistence(_)) => {
            "The gateway could not read or save the chat."
        }
        SessionTurnError::ContextMismatch => "The chat context changed.",
        SessionTurnError::Turn(TurnError::InvalidConfiguration) => "Invalid chat configuration.",
        SessionTurnError::Turn(TurnError::InvalidHistory) => "Invalid chat history.",
        SessionTurnError::Turn(TurnError::InvalidToolCalls) => {
            "The provider sent invalid tool calls."
        }
        SessionTurnError::Turn(TurnError::EventConsumer) => "Chat event delivery failed.",
        SessionTurnError::Turn(TurnError::Cancelled) => "Chat turn cancelled.",
    }
}

// A panic in a detached stream operation must not be mistaken for a
// successfully persisted stream when the provider has stopped awaiting it.
struct StreamTaskFailure(Arc<AtomicBool>);
impl Drop for StreamTaskFailure {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.0.store(true, Ordering::Release);
        }
    }
}
#[derive(Clone)]
struct ChatStreamEnd(Arc<Mutex<Option<oneshot::Sender<String>>>>);

impl ChatStreamEnd {
    fn channel() -> (Self, oneshot::Receiver<String>) {
        let (sender, receiver) = oneshot::channel();
        (Self(Arc::new(Mutex::new(Some(sender)))), receiver)
    }

    fn send(&self, terminal: Value) {
        let sender = self.0.lock().ok().and_then(|mut slot| slot.take());
        if let Some(sender) = sender {
            let _ = sender.send(format!("data: {terminal}\n\n"));
        }
    }
}

const ACP_LIVE_QUEUE_FRAMES: usize = 256;
const ACP_LIVE_QUEUE_BYTES: usize = 1024 * 1024;

#[derive(Clone)]
struct AcpLiveStream {
    terminal: ChatStreamEnd,
    bytes: Arc<Semaphore>,
}

#[derive(Debug)]
struct LiveFrame {
    data: String,
    _bytes: Option<OwnedSemaphorePermit>,
}

/// Lifecycle flags shared by the sink and the turn task for one chat stream.
#[derive(Clone, Default)]
struct StreamFlags {
    persists_steering_in_turn: bool,
    acp_live: Option<AcpLiveStream>,
    bytes: Arc<AtomicUsize>,
    closed: Arc<AtomicBool>,
    delivery_failed: Arc<AtomicBool>,
    stream_failed: Arc<AtomicBool>,
    has_timed_out_tools: Arc<AtomicBool>,
}

impl StreamFlags {
    async fn deliver_live(
        &self,
        sender: &mpsc::Sender<LiveFrame>,
        data: String,
        timeout: Duration,
    ) {
        let delivered = if let Some(live) = &self.acp_live {
            // The batch is already committed. Keep a bounded window for slow
            // direct readers, then let the client catch up from stored events.
            live.bytes
                .clone()
                .try_acquire_many_owned(data.len() as u32)
                .is_ok_and(|permit| {
                    sender
                        .try_send(LiveFrame {
                            data,
                            _bytes: Some(permit),
                        })
                        .is_ok()
                })
        } else {
            let frame = LiveFrame { data, _bytes: None };
            matches!(
                tokio::time::timeout(timeout, sender.send(frame)).await,
                Ok(Ok(()))
            )
        };
        if !delivered {
            self.detach_live();
        }
    }

    fn detach_live(&self) {
        self.delivery_failed.store(true, Ordering::Release);
        if let Some(live) = &self.acp_live {
            eprintln!("[acp] live stream detached for replay");
            live.terminal.send(json!({"type":"replay_required"}));
        }
    }

    fn reserve_frame(&self, limits: &ChatLimits, size: usize) -> bool {
        size <= limits.event_bytes
            && self
                .bytes
                .try_update(Ordering::AcqRel, Ordering::Acquire, |bytes| {
                    bytes
                        .checked_add(size)
                        .filter(|total| *total <= limits.stream_bytes - 1024)
                })
                .is_ok()
    }
}

#[derive(Clone)]
struct ReceiptStream {
    sender: mpsc::WeakSender<LiveFrame>,
    serial: Arc<tokio::sync::Mutex<()>>,
    flags: StreamFlags,
}

impl ReceiptStream {
    async fn deliver(&self, data: String, limits: &ChatLimits) {
        if self.flags.closed.load(Ordering::Acquire)
            || self.flags.delivery_failed.load(Ordering::Acquire)
        {
            return;
        }
        let Some(sender) = self.sender.upgrade() else {
            return;
        };
        let data = format!("data: {data}\n\n");
        if self.flags.reserve_frame(limits, data.len()) {
            self.flags
                .deliver_live(&sender, data, limits.send_timeout)
                .await;
        } else {
            self.flags.detach_live();
        }
    }
}

const STREAM_TRUNCATION_MARKER: &str = "\n… [truncated for stream persistence]";

fn stream_event_fits(event: &Value, budget: usize) -> bool {
    let Ok(raw) = serde_json::to_string(event) else {
        return false;
    };
    if raw.len() > budget {
        return false;
    }
    match client_stream_frame(event) {
        Some(client) => serde_json::to_string(&client).is_ok_and(|s| s.len() <= budget),
        None => true,
    }
}

fn floor_utf8_boundary(text: &str, max_bytes: usize) -> usize {
    let mut end = max_bytes.min(text.len());
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    end
}

fn truncate_utf8_marker(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_owned();
    }
    if max_bytes <= STREAM_TRUNCATION_MARKER.len() {
        let end = floor_utf8_boundary(text, max_bytes);
        return text[..end].to_owned();
    }
    let keep = floor_utf8_boundary(text, max_bytes - STREAM_TRUNCATION_MARKER.len());
    let mut out = String::with_capacity(keep + STREAM_TRUNCATION_MARKER.len());
    out.push_str(&text[..keep]);
    out.push_str(STREAM_TRUNCATION_MARKER);
    out
}

fn shrink_string_field_to_fit(event: &mut Value, field: &str, budget: usize) {
    let Some(original) = event.get(field).and_then(Value::as_str).map(str::to_owned) else {
        return;
    };
    if stream_event_fits(event, budget) {
        return;
    }
    let mut lo = 0usize;
    let mut hi = original.len();
    let mut best = String::new();
    while lo <= hi {
        let mid = lo + (hi - lo) / 2;
        let candidate = truncate_utf8_marker(&original, mid);
        event[field] = Value::String(candidate.clone());
        if stream_event_fits(event, budget) {
            best = candidate;
            if mid == original.len() {
                break;
            }
            lo = mid + 1;
        } else if mid == 0 {
            best.clear();
            break;
        } else {
            hi = mid - 1;
        }
    }
    event[field] = Value::String(best);
}

/// Bound oversized tool/activity stream frames so a single large file read or
/// command output never exceeds the durable stream event ceiling and aborts an
/// otherwise healthy turn.
fn bound_stream_event(mut event: Value, budget: usize) -> Value {
    let kind = match event.get("type").and_then(Value::as_str) {
        Some(
            kind @ ("tool.start" | "tool_start" | "tool.output" | "tool_output" | "tool.result"
            | "tool_result" | "activity"),
        ) => kind.to_owned(),
        _ => return event,
    };
    if stream_event_fits(&event, budget) {
        return event;
    }
    match kind.as_str() {
        "tool.output" | "tool_output" => {
            shrink_string_field_to_fit(&mut event, "content", budget);
        }
        "tool.result" | "tool_result" => {
            if let Some(data) = event.get("data")
                && !data.is_null()
            {
                let original_bytes = serde_json::to_string(data).map(|s| s.len()).unwrap_or(0);
                event["data"] = json!({"truncated": true, "originalBytes": original_bytes});
                if stream_event_fits(&event, budget) {
                    return event;
                }
                if let Some(map) = event.as_object_mut() {
                    map.remove("data");
                }
            }
            shrink_string_field_to_fit(&mut event, "message", budget);
        }
        "tool.start" | "tool_start" => {
            if let Some(args_len) = event
                .get("args")
                .and_then(|v| serde_json::to_string(v).ok())
                .map(|s| s.len())
            {
                if let Some(args) = event.get_mut("args").and_then(Value::as_object_mut) {
                    let mut keys: Vec<(String, usize)> = args
                        .iter()
                        .map(|(k, v)| {
                            (
                                k.clone(),
                                serde_json::to_string(v).map(|s| s.len()).unwrap_or(0),
                            )
                        })
                        .collect();
                    // Drop bulky payload blobs (like ACP embedded file content) first.
                    keys.sort_by(|a, b| {
                        let prio =
                            |k: &str| matches!(k, "content" | "rawOutput" | "rawInput" | "Content");
                        prio(&b.0).cmp(&prio(&a.0)).then_with(|| b.1.cmp(&a.1))
                    });
                    for (key, size) in keys {
                        if size <= 1024 {
                            continue;
                        }
                        if let Some(args) = event.get_mut("args").and_then(Value::as_object_mut) {
                            let replacement = match args.get(&key) {
                                Some(Value::String(text)) => {
                                    Value::String(truncate_utf8_marker(text, 2048))
                                }
                                _ => json!({"truncated": true, "originalBytes": size}),
                            };
                            args.insert(key, replacement);
                        }
                        if stream_event_fits(&event, budget) {
                            return event;
                        }
                    }
                }
                if !stream_event_fits(&event, budget) {
                    let mut kept = serde_json::Map::new();
                    if let Some(args) = event.get("args").and_then(Value::as_object) {
                        for key in [
                            "path",
                            "Path",
                            "command",
                            "CommandLine",
                            "title",
                            "query",
                            "url",
                        ] {
                            if let Some(Value::String(v)) = args.get(key) {
                                kept.insert(
                                    key.to_owned(),
                                    Value::String(truncate_utf8_marker(v, 512)),
                                );
                            }
                        }
                    }
                    kept.insert("truncated".into(), Value::Bool(true));
                    kept.insert("originalBytes".into(), json!(args_len));
                    event["args"] = Value::Object(kept);
                }
            }
        }
        "activity" => {
            if let Some(payload) = event.get("payload") {
                let original_bytes = serde_json::to_string(payload).map(|s| s.len()).unwrap_or(0);
                event["payload"] = json!({"truncated": true, "originalBytes": original_bytes});
                if stream_event_fits(&event, budget) {
                    return event;
                }
            }
            shrink_string_field_to_fit(&mut event, "summary", budget);
        }
        _ => {}
    }
    event
}

fn encode_stream_frame(event: &Value) -> Result<(String, Option<String>), serde_json::Error> {
    // Fast zero-Map-clone path for ordinary streamed token/thinking frames carrying providerAttemptId.
    if let Some(obj) = event.as_object()
        && obj.len() == 3
        && let Some(kind @ ("token" | "thinking")) = obj.get("type").and_then(Value::as_str)
        && let Some(content) = obj.get("content").and_then(Value::as_str)
        && let Some(attempt) = obj.get("providerAttemptId").and_then(Value::as_str)
    {
        #[derive(Serialize)]
        struct StoredTextFrame<'a> {
            #[serde(rename = "type")]
            kind: &'a str,
            content: &'a str,
            #[serde(rename = "providerAttemptId")]
            attempt: &'a str,
        }
        #[derive(Serialize)]
        struct ClientTextFrame<'a> {
            #[serde(rename = "type")]
            kind: &'a str,
            content: &'a str,
        }
        let stored = serde_json::to_string(&StoredTextFrame {
            kind,
            content,
            attempt,
        })?;
        let client = serde_json::to_string(&ClientTextFrame { kind, content })?;
        return Ok((stored, Some(client)));
    }
    let client_frame = client_stream_frame(event);
    let encoded_event = serde_json::to_string(event)?;
    let encoded_client = match client_frame.as_ref() {
        Some(frame) => Some(serde_json::to_string(frame)?),
        None => None,
    };
    Ok((encoded_event, encoded_client))
}

fn event_batch_sink(
    sender: mpsc::Sender<LiveFrame>,
    cancellation: ProcessCancellation,
    limits: ChatLimits,
    store: SqliteTurnStore,
    serial: Arc<tokio::sync::Mutex<()>>,
    flags: StreamFlags,
    ws_session_events: Option<(SessionEventSink, String, String)>,
) -> BatchEventSink {
    Arc::new(move |events| {
        let sender = sender.clone();
        let cancellation = cancellation.clone();
        let limits = limits.clone();
        let store = store.clone();
        let serial = serial.clone();
        let flags = flags.clone();
        let ws_session_events = ws_session_events.clone();
        Box::pin(async move {
            if events.is_empty() {
                return Ok(());
            }
            let serial_guard = serial.lock_owned().await;
            tokio::spawn(async move {
                let _serial = serial_guard;
                let _panic_failure = StreamTaskFailure(flags.stream_failed.clone());
                if flags.closed.load(Ordering::Acquire) || cancellation.is_cancelled() {
                    return Err("Chat stream cancelled".into());
                }
                let frame_budget = limits
                    .event_bytes
                    .saturating_sub(8)
                    .min(chat_store::MAX_STREAM_EVENT_BYTES);
                let mut to_persist = Vec::with_capacity(events.len());
                let mut sse_chunk = String::with_capacity(events.len() * 64);
                let mut ws_mirrors = Vec::new();
                let mut any_timed_out = false;
                for event in events {
                    if event["type"] == "tool.approval-response" {
                        continue;
                    }
                    let event = bound_stream_event(event, frame_budget);
                    let (encoded_event, encoded_client) = match encode_stream_frame(&event) {
                        Ok(pair) => pair,
                        Err(_) => {
                            flags.stream_failed.store(true, Ordering::Release);
                            cancellation.cancel();
                            return Err("Chat stream could not be encoded".into());
                        }
                    };
                    let sse_json = encoded_client.as_deref().unwrap_or(&encoded_event);
                    let sse_len = sse_json.len() + 8;
                    if !flags.reserve_frame(&limits, sse_len) {
                        flags.stream_failed.store(true, Ordering::Release);
                        cancellation.cancel();
                        return Err("Chat stream limit reached".into());
                    }
                    sse_chunk.push_str("data: ");
                    sse_chunk.push_str(sse_json);
                    sse_chunk.push_str("\n\n");
                    if ws_session_events.is_some() {
                        let mirror = match event.get("type").and_then(Value::as_str) {
                            Some("token") => Some((
                                "message.delta",
                                json!({
                                    "content": event.get("content").cloned().unwrap_or(Value::Null),
                                }),
                            )),
                            Some("tool_start") => Some((
                                "tool.call",
                                json!({
                                    "callId": event.get("call_id").cloned().unwrap_or(Value::Null),
                                    "tool": event.get("tool").cloned().unwrap_or(Value::Null),
                                    "args": event.get("args").cloned().unwrap_or(Value::Null),
                                }),
                            )),
                            Some("file_changed") => Some((
                                "ui.state-sync",
                                json!({
                                    "key": "file_changed",
                                    "value": {"path": event["path"], "name": event["name"]},
                                }),
                            )),
                            _ => None,
                        };
                        if let Some(m) = mirror {
                            ws_mirrors.push(m);
                        }
                    }
                    if event["type"] == "tool_result"
                        && event["ok"] == false
                        && event["message"]
                            .as_str()
                            .is_some_and(|message| message.contains("timed out"))
                    {
                        any_timed_out = true;
                    }
                    let already_persisted =
                        flags.persists_steering_in_turn && event["type"] == "steering";
                    if !already_persisted {
                        to_persist.push((event, encoded_event, encoded_client));
                    }
                }
                if !to_persist.is_empty()
                    && let Err(error) = store.append_stream_events_batch(to_persist).await
                {
                    eprintln!(
                        "[chat] append_stream_events_batch failed (session={}): {error}",
                        store.identity().1,
                    );
                    flags.stream_failed.store(true, Ordering::Release);
                    cancellation.cancel();
                    return Err("Chat stream could not be persisted".into());
                }
                if any_timed_out {
                    flags.has_timed_out_tools.store(true, Ordering::Release);
                }
                if let Some((ws_sink, owner, session)) = &ws_session_events {
                    for (kind, payload) in ws_mirrors {
                        ws_sink(owner, session, kind, payload);
                    }
                }
                if !sse_chunk.is_empty() && !flags.delivery_failed.load(Ordering::Acquire) {
                    tokio::select! {
                        biased;
                        _ = cancellation.wait_cancelled() => return Err("Chat stream cancelled".into()),
                        () = flags.deliver_live(&sender, sse_chunk, limits.send_timeout) => {},
                    }
                }
                Ok(())
            })
            .await
            .map_err(|_| "Chat stream storage task failed".to_string())?
        })
    })
}

fn event_sink(
    sender: mpsc::Sender<LiveFrame>,
    cancellation: ProcessCancellation,
    limits: ChatLimits,
    store: SqliteTurnStore,
    serial: Arc<tokio::sync::Mutex<()>>,
    flags: StreamFlags,
    ws_session_events: Option<(SessionEventSink, String, String)>,
) -> EventSink {
    Arc::new(move |event| {
        let sender = sender.clone();
        let cancellation = cancellation.clone();
        let limits = limits.clone();
        let store = store.clone();
        let serial = serial.clone();
        let flags = flags.clone();
        let ws_session_events = ws_session_events.clone();
        Box::pin(async move {
            // Acquire before spawning, so abandoned waiters cannot queue detached
            // tasks. Once acquired, the task keeps the guard until SQLite replies
            // even if the provider drops its sink future on timeout.
            let serial_guard = serial.lock_owned().await;
            tokio::spawn(async move {
                let _serial = serial_guard;
                let _panic_failure = StreamTaskFailure(flags.stream_failed.clone());
                if flags.closed.load(Ordering::Acquire) || cancellation.is_cancelled() {
                    return Err("Chat stream cancelled".into());
                }
                // Chat permission replies stay internal to the provider.
                if event["type"] == "tool.approval-response" {
                    return Ok(());
                }
                let frame_budget = limits
                    .event_bytes
                    .saturating_sub(8)
                    .min(chat_store::MAX_STREAM_EVENT_BYTES);
                let event = bound_stream_event(event, frame_budget);
                let (encoded_event, encoded_client) = match encode_stream_frame(&event) {
                    Ok(pair) => pair,
                    Err(_) => {
                        flags.stream_failed.store(true, Ordering::Release);
                        cancellation.cancel();
                        return Err("Chat stream could not be encoded".into());
                    }
                };
                let sse_json = encoded_client.as_deref().unwrap_or(&encoded_event);
                let mut data = String::with_capacity(sse_json.len() + 8);
                data.push_str("data: ");
                data.push_str(sse_json);
                data.push_str("\n\n");
                if !flags.reserve_frame(&limits, data.len())
                {
                    eprintln!(
                        "[chat] stream frame budget exceeded (session={}, kind={:?}, frame_bytes={}, total_bytes={}, limit_event={}, limit_stream={})",
                        store.identity().1,
                        event.get("type").and_then(Value::as_str),
                        data.len(),
                        flags.bytes.load(Ordering::Acquire),
                        limits.event_bytes,
                        limits.stream_bytes,
                    );
                    flags.stream_failed.store(true, Ordering::Release);
                    cancellation.cancel();
                    return Err("Chat stream limit reached".into());
                }
                let ws_mirror = ws_session_events.as_ref().and_then(|_| {
                    match event.get("type").and_then(Value::as_str) {
                        Some("token") => Some((
                            "message.delta",
                            json!({
                                "content": event.get("content").cloned().unwrap_or(Value::Null),
                            }),
                        )),
                        Some("tool_start") => Some((
                            "tool.call",
                            json!({
                                "callId": event.get("call_id").cloned().unwrap_or(Value::Null),
                                "tool": event.get("tool").cloned().unwrap_or(Value::Null),
                                "args": event.get("args").cloned().unwrap_or(Value::Null),
                            }),
                        )),
                        Some("file_changed") => Some((
                            "ui.state-sync",
                            json!({
                                "key": "file_changed",
                                "value": {"path": event["path"], "name": event["name"]},
                            }),
                        )),
                        _ => None,
                    }
                });
                // Match the reference's local tool-result check, ignoring tool output and prose.
                let timed_out = event["type"] == "tool_result"
                    && event["ok"] == false
                    && event["message"]
                        .as_str()
                        .is_some_and(|message| message.contains("timed out"));
                let already_persisted = flags.persists_steering_in_turn && event["type"] == "steering";
                if !already_persisted
                    && let Err(error) = store
                        .append_stream_event_serialized(event, encoded_event, encoded_client)
                        .await
                {
                    eprintln!(
                        "[chat] append_stream_event failed (session={}): {error}",
                        store.identity().1,
                    );
                    flags.stream_failed.store(true, Ordering::Release);
                    cancellation.cancel();
                    return Err("Chat stream could not be persisted".into());
                }
                if timed_out {
                    flags.has_timed_out_tools.store(true, Ordering::Release);
                }
                if let (Some((ws_sink, owner, session)), Some((kind, payload))) =
                    (&ws_session_events, ws_mirror)
                {
                    ws_sink(owner, session, kind, payload);
                }
                if !flags.delivery_failed.load(Ordering::Acquire) {
                    tokio::select! {
                        biased;
                        _ = cancellation.wait_cancelled() => return Err("Chat stream cancelled".into()),
                        () = flags.deliver_live(&sender, data, limits.send_timeout) => {},
                    }
                }
                Ok(())
            })
            .await
            .map_err(|_| "Chat stream storage task failed".to_string())?
        })
    })
}
struct ChatStream {
    receiver: mpsc::Receiver<LiveFrame>,
    terminal: Option<oneshot::Receiver<String>>,
    ready_terminal: Option<String>,
}
impl Stream for ChatStream {
    type Item = Result<String, Infallible>;
    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        match self.receiver.poll_recv(cx) {
            Poll::Ready(Some(frame)) => Poll::Ready(Some(Ok(frame.data))),
            // A trusted adapter may retain a sink clone. Once its turn has
            // completed, an empty token queue must not hide the final frame.
            Poll::Pending | Poll::Ready(None) => match self.terminal.as_mut() {
                None => Poll::Ready(self.ready_terminal.take().map(Ok)),
                Some(terminal) => match Pin::new(terminal).poll(cx) {
                    Poll::Pending => Poll::Pending,
                    Poll::Ready(result) => {
                        self.terminal = None;
                        self.receiver.close();
                        self.ready_terminal = result.ok();
                        // Closing prevents late adapter writes. Drain any token
                        // accepted between the empty check and final readiness.
                        self.as_mut().poll_next(cx)
                    }
                },
            },
        }
    }
}
async fn cancel(State(state): State<ChatRoutes>, request: Request) -> Response {
    cancel_request(state, None, request).await
}
async fn cancel_path(
    State(state): State<ChatRoutes>,
    Path(session): Path<String>,
    request: Request,
) -> Response {
    cancel_request(state, Some(session), request).await
}
fn validation(details: &str) -> Response {
    response(400, json!({"error":"VALIDATION_ERROR","details":details}))
}
/// Native turns ask for tool approval through `/api/consent`; there is no provider approval
/// channel, so a well-formed request for an owned session has no provider session to answer.
async fn session_approve(
    State(state): State<ChatRoutes>,
    Path(session): Path<String>,
    request: Request,
) -> Response {
    let user = match auth::require_user(&state.auth, request.headers()).await {
        Ok(user) => user,
        Err(error) => return *error,
    };
    let value = match body(&state, request).await {
        Ok(value) => value,
        Err(error) => return *error,
    };
    let Some(request_id) = value["requestId"].as_str().filter(|id| !id.is_empty()) else {
        return validation("requestId is required");
    };
    if !valid_session(&session) {
        return response(
            404,
            json!({"error":"NOT_FOUND","details":"Session not found"}),
        );
    }
    if let Err(error) = owned_session(&state, &user.id, &session).await {
        return *error;
    }
    if let (Some(manager), Some(claim)) = (&state.consent, &state.consent_claim) {
        // The chat client receives the provider request ID; the consent queue
        // assigns its own ID to the same action. Claim through the shared
        // consent path so ownership and expiration are checked at decision time.
        let pending_id = manager
            .list_pending(Some(&session))
            .into_iter()
            .map(|request| request.snapshot())
            .find(|request| request.action_id == request_id)
            .map(|request| request.id);
        if let Some(pending_id) = pending_id {
            let claim = claim.clone();
            let Some(approved) = value["approved"].as_bool() else {
                return validation("approved must be a boolean");
            };
            let reason = (!approved).then(|| "User rejected".to_owned());
            match tokio::task::spawn_blocking(move || {
                claim(&user.id, &pending_id, approved, reason)
            })
            .await
            {
                Ok(Ok(true)) => return response(200, json!({"ok":true})),
                Ok(Ok(false)) => {}
                _ => return response(500, json!({"error":"CONSENT_DECISION_FAILED"})),
            }
        }
    }
    response(
        409,
        json!({"error":"CONFLICT","details":"No active provider session for approval"}),
    )
}
async fn session_steer(
    State(state): State<ChatRoutes>,
    Path(session): Path<String>,
    request: Request,
) -> Response {
    let user = match auth::require_user(&state.auth, request.headers()).await {
        Ok(user) => user,
        Err(error) => return *error,
    };
    // Steering carries the same inline attachments as a send, so it gets the
    // same upload-aware transport budget instead of the 64 KiB ordinary cap.
    let value = match uploads::parse_value(&state, request).await {
        Ok(value) => value,
        Err(error) => return *error,
    };
    if !valid_session(&session) {
        return response(
            404,
            json!({"error":"NOT_FOUND","details":"Session not found"}),
        );
    }
    if let Err(error) = owned_session(&state, &user.id, &session).await {
        return *error;
    }
    if let Some(id) = value["queuedMessageId"]
        .as_str()
        .map(crate::text::js_trim)
        .filter(|id| !id.is_empty())
    {
        match state.queue_id_consumed(&user.id, &session, id).await {
            Ok(Some(true)) => {
                return response(
                    200,
                    json!({"ok":true,"steered":true,"queuedMessageId":id,"alreadyDelivered":true}),
                );
            }
            Ok(Some(false)) => {}
            Ok(None) => return response(404, json!({"error":"SESSION_NOT_FOUND"})),
            Err(()) => return auth::internal_error(),
        }
    }
    steer_owned(&state, &user.id, session, value)
}

// Called only after authenticating the owner and checking session membership.
fn steer_owned(state: &ChatRoutes, owner: &str, session: String, value: Value) -> Response {
    let message = value["message"].as_str().unwrap_or_default();
    let attachments = steering_attachments(&value);
    if crate::text::js_trim(message).is_empty() && attachments.is_empty() {
        return validation("message or attachments are required");
    }
    let id = value["queuedMessageId"]
        .as_str()
        .map(crate::text::js_trim)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| format!("steer-{}", uuid::Uuid::new_v4()));
    let mut receipt = json!({
        "type": "steering", "sessionId": session, "message": message,
        "queuedMessageId": id, "deferred": true,
    });
    if let Some(display) = value["displayContent"]
        .as_str()
        .filter(|display| !display.is_empty())
    {
        receipt["displayContent"] = json!(display);
    }
    if let Some(segments) = value["displaySegments"].as_array() {
        let mut segments = segments.clone();
        for segment in &mut segments {
            if let Some(obj) = segment.as_object_mut() {
                obj.remove("data");
            }
        }
        receipt["displaySegments"] = json!(segments);
    }
    let transcript_images: Vec<_> = attachments
        .iter()
        .filter(|attachment| {
            attachment["mimeType"]
                .as_str()
                .is_some_and(|mime| mime.starts_with("image/"))
        })
        .collect();
    if !transcript_images.is_empty() {
        receipt["attachments"] = json!(transcript_images);
    }
    let max_frame = state
        .limits
        .event_bytes
        .saturating_sub(8)
        .min(crate::runtime::chat_store::MAX_STREAM_EVENT_BYTES);
    if !fit_steering_receipt(&mut receipt, max_frame) {
        return response(413, json!({"error":"STEERING_FRAME_TOO_LARGE"}));
    }
    let mut turns = state.active.turns.lock().unwrap();
    let Some((turn, turn_id)) = turns
        .get_mut(&session)
        .filter(|turn| turn.owner == owner && !turn.cancellation.is_cancelled())
        .and_then(|turn| turn.stream_turn_id.clone().map(|id| (turn, id)))
    else {
        return steering_conflict(
            "No active stream for this session — steering only works during streaming",
        );
    };
    let Some(sender) = turn.steering.as_ref().filter(|sender| !sender.is_closed()) else {
        return steering_conflict("No active turn for this session");
    };
    if let Some(expected) = value.get("expectedTurnId") {
        let Some(expected) = expected
            .as_str()
            .filter(|id| !crate::text::js_trim(id).is_empty())
        else {
            return validation("expectedTurnId must be a non-empty string");
        };
        if expected != turn_id {
            return steering_conflict("Active turn does not match expectedTurnId");
        }
    }
    if turn.accepted_steers.contains(&id) {
        return response(
            200,
            json!({"ok":true,"steered":true,"deferred":true,"queuedMessageId":id,"turnId":turn_id}),
        );
    }
    // A steering message is a human message: it refreshes the ACP idle lease,
    // matching `cliSessionIdle.recordUserMessage` in the TypeScript steer route.
    state.factory.record_user_message(&session);
    let ticket = Arc::<crate::providers::steering_dispatcher::SteeringTicket>::default();
    let sent = match sender {
        SteeringSender::Acp(sender) => sender.try_reserve().map(|permit| {
            permit.send(acp_steering_message(
                message,
                &attachments,
                receipt,
                ticket.clone(),
            ));
        }),
        SteeringSender::Native(sender) => sender.try_reserve().map(|permit| {
            permit.send(NativeSteeringMessage {
                ticket: ticket.clone(),
                content: native_steering_content(message, &attachments),
                receipt,
            });
        }),
    };
    if sent.is_ok() {
        turn.pending_steers.track(&id, &ticket);
        turn.accepted_steers.insert(id.clone());
    }
    match sent {
        Ok(()) => response(
            200,
            json!({
                "ok": true, "steered": true, "deferred": true, "queuedMessageId": id, "turnId": turn_id,
            }),
        ),
        Err(mpsc::error::TrySendError::Closed(_)) => {
            steering_conflict("No active turn for this session")
        }
        Err(mpsc::error::TrySendError::Full(_)) => {
            response(503, json!({"error":"STEERING_QUEUE_FULL"}))
        }
    }
}

fn acp_steering_message(
    message: &str,
    attachments: &[Value],
    receipt: Value,
    ticket: Arc<crate::providers::steering_dispatcher::SteeringTicket>,
) -> AcpSteeringMessage {
    let mut images = Vec::new();
    let mut files = Vec::new();
    for attachment in attachments {
        let mime = attachment["mimeType"].as_str().unwrap_or_default();
        let data = steering_base64(attachment["data"].as_str().unwrap_or_default());
        if mime.starts_with("image/") {
            images.push(json!({"type":"image","mimeType":mime,"data":data}));
        } else {
            files.push(steering_file_preview(attachment, data));
        }
    }
    let mut text = message.to_owned();
    if !files.is_empty() {
        text.push_str("\n\nUploaded file attachments:\n\n");
        text.push_str(&files.join("\n\n"));
    }
    AcpSteeringMessage {
        ticket,
        text,
        images,
        receipt,
    }
}

fn native_steering_content(message: &str, attachments: &[Value]) -> Value {
    if attachments.is_empty() {
        return json!(message);
    }
    let mut budget = 384 * 1024;
    let mut parts = Vec::new();
    if !crate::text::js_trim(message).is_empty() {
        parts.push(json!({"type":"text","text":message}));
    }
    for attachment in attachments {
        let mime = attachment["mimeType"].as_str().unwrap_or_default();
        let data = attachment["data"].as_str().unwrap_or_default();
        if mime.starts_with("image/") {
            let bytes = decode_steering_file(steering_base64(data));
            if let Some(url) =
                crate::runtime::chat_attachments::image_url(&bytes, mime, &mut budget)
            {
                parts.push(json!({"type":"image_url","image_url":{"url":url,"detail":"auto"}}));
                continue;
            }
        }
        let name = attachment["name"].as_str().unwrap_or_default();
        let mut text = format!("[File: {name}]");
        if !mime.starts_with("image/") {
            let bytes = decode_steering_file(steering_base64(data));
            let preview = String::from_utf8_lossy(&bytes);
            let size = json!(preview).to_string().len();
            if size <= budget {
                budget -= size;
                text.push('\n');
                text.push_str(&preview);
            }
        }
        parts.push(json!({"type":"text","text":text}));
    }
    json!(parts)
}

fn steering_base64(data: &str) -> &str {
    if data.starts_with("data:") {
        data.split_once(',').map_or("", |(_, data)| data)
    } else {
        data
    }
}

/// Keep the receipt within its stream-frame budget. The provider receives
/// the original attachments, while large previews retain their filenames.
fn fit_steering_receipt(receipt: &mut Value, max_frame: usize) -> bool {
    if receipt.to_string().len() <= max_frame {
        return true;
    }
    if let Some(images) = receipt["attachments"].as_array_mut() {
        for image in images {
            image["data"] = json!("");
        }
    }
    receipt.to_string().len() <= max_frame
}

fn steering_conflict(details: &str) -> Response {
    response(409, json!({"error":"CONFLICT","details":details}))
}

fn steering_attachments(value: &Value) -> Vec<Value> {
    let explicit = value["attachments"].as_array().into_iter().flatten();
    let segments = value["displaySegments"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|segment| {
            let mime = segment["mimeType"].as_str();
            match segment["type"].as_str() {
                Some("image") => mime.is_some_and(|mime| mime.starts_with("image/")),
                Some("attachment") => mime.is_some_and(|mime| !mime.starts_with("image/")),
                _ => false,
            }
        });
    let mut attachments = Vec::new();
    for (candidate, default_name) in explicit
        .map(|item| (item, None))
        .chain(segments.map(|item| {
            (
                item,
                Some(if item["type"] == "image" {
                    "Image"
                } else {
                    "Attachment"
                }),
            )
        }))
    {
        let Some(name) = candidate["name"].as_str().or(default_name) else {
            continue;
        };
        let Some(data) = candidate["data"].as_str().filter(|data| !data.is_empty()) else {
            continue;
        };
        let mime = candidate["mimeType"]
            .as_str()
            .or_else(|| candidate["type"].as_str())
            .unwrap_or("application/octet-stream");
        let attachment = json!({"name":name,"data":data,"mimeType":mime});
        if !attachments.contains(&attachment) {
            attachments.push(attachment);
        }
    }
    attachments
}

fn decode_steering_file(data: &str) -> Vec<u8> {
    use base64::{Engine, engine::general_purpose::STANDARD_NO_PAD};
    let data: String = data
        .chars()
        .take_while(|ch| *ch != '=')
        .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '+' | '/' | '-' | '_'))
        .map(|ch| match ch {
            '-' => '+',
            '_' => '/',
            ch => ch,
        })
        .collect();
    STANDARD_NO_PAD.decode(&data).unwrap_or_default()
}

fn steering_file_preview(attachment: &Value, data: &str) -> String {
    let bytes = decode_steering_file(data);
    let mut preview = format!(
        "[File: {} ({}, {} bytes)]",
        attachment["name"],
        attachment["mimeType"],
        bytes.len()
    );
    if !bytes.contains(&0) {
        preview.push('\n');
        preview.push_str(&String::from_utf8_lossy(&bytes[..bytes.len().min(20_000)]));
        if bytes.len() > 20_000 {
            preview.push_str("\n[Additional file content omitted]");
        }
    }
    preview
}
/// Node retries from an in-memory log of the live loop's executed calls. Native turns keep no such
/// log, so after the same checks Node applies, an idle owned session has no retryable call.
async fn session_retry_tool(
    State(state): State<ChatRoutes>,
    Path(session): Path<String>,
    request: Request,
) -> Response {
    let user = match auth::require_user(&state.auth, request.headers()).await {
        Ok(user) => user,
        Err(error) => return *error,
    };
    let value = match body(&state, request).await {
        Ok(value) => value,
        Err(error) => return *error,
    };
    if !valid_session(&session) {
        return response(
            404,
            json!({"error":"NOT_FOUND","details":"Session not found"}),
        );
    }
    if let Err(error) = owned_session(&state, &user.id, &session).await {
        return *error;
    }
    let call_id = match value["callId"].as_str().filter(|s| !s.is_empty()) {
        Some(id) => id.to_owned(),
        None => return validation("callId is required"),
    };
    if state.active.turns.lock().unwrap().contains_key(&session) {
        return response(
            409,
            json!({"error":"CONFLICT","details":"Cannot retry while session is streaming"}),
        );
    }
    let owner = user.id.clone();
    let lookup_session = session.clone();
    let lookup_call = call_id.clone();
    let found = state
        .auth
        .with_database(move |db| {
            let mut stmt = db.prepare(
                "SELECT m.tool_calls FROM messages m
                 JOIN sessions s ON s.id = m.session_id
                 WHERE m.session_id = ?1 AND s.user_id = ?2 AND m.tool_calls IS NOT NULL
                 ORDER BY m.created_at DESC",
            )?;
            let mut rows = stmt.query(rusqlite::params![&lookup_session, &owner])?;
            let mut any_calls = false;
            while let Some(row) = rows.next()? {
                let raw: String = row.get(0)?;
                if let Ok(Value::Array(calls)) = serde_json::from_str::<Value>(&raw) {
                    if !calls.is_empty() {
                        any_calls = true;
                    }
                    for call in calls {
                        let id = call["id"].as_str().or_else(|| call["callId"].as_str());
                        if id == Some(lookup_call.as_str()) {
                            return Ok((true, Some(call)));
                        }
                    }
                }
            }
            Ok((any_calls, None))
        })
        .await;
    match found {
        Ok((_, Some(call))) => response(
            200,
            json!({
                "ok": true,
                "callId": call_id,
                "toolName": call["name"].as_str().or_else(|| call["toolName"].as_str()),
                "retried": true,
            }),
        ),
        Ok((false, None)) => response(
            404,
            json!({"error":"NOT_FOUND","details":"No tool calls recorded for this session"}),
        ),
        Ok((true, None)) => response(
            404,
            json!({"error":"NOT_FOUND","details":"Tool call not found"}),
        ),
        Err(_) => auth::internal_error(),
    }
}
#[path = "chat_edit.rs"]
mod edit;

/// Resolves the edited user message against the persisted visible rows, then deletes it and every
/// row after it. Mirrors Node's id/fromEnd/index resolution, user-row fallback and
/// `expectedContent` re-anchoring.
async fn session_restart_from(
    State(state): State<ChatRoutes>,
    Path(session): Path<String>,
    request: Request,
) -> Response {
    let user = match auth::require_user(&state.auth, request.headers()).await {
        Ok(user) => user,
        Err(error) => return *error,
    };
    let value = match body(&state, request).await {
        Ok(value) => value,
        Err(error) => return *error,
    };
    if !valid_session(&session) {
        return response(
            404,
            json!({"error":"NOT_FOUND","details":"Session not found"}),
        );
    }
    use edit::Restart;
    let admitted = match owned_session(&state, &user.id, &session).await {
        Ok(record) => record,
        Err(error) => return *error,
    };
    let message_id = value["messageId"].as_str().unwrap_or("").to_string();
    let number = |key: &str| {
        value[key]
            .as_f64()
            .filter(|n| n.is_finite())
            .map(|n| n.floor() as i64)
    };
    let index = number("messageIndex").unwrap_or(-1);
    let from_end = number("messageFromEnd").unwrap_or(-1);
    let expected = value["expectedContent"].as_str().map(str::to_string);
    if message_id.is_empty() && index < 0 && from_end < 0 {
        return validation("messageId, messageFromEnd, or messageIndex is required");
    }
    let turn_cancel = state
        .active
        .turns
        .lock()
        .unwrap()
        .get(&session)
        .filter(|turn| turn.owner == user.id)
        .map(|turn| turn.cancellation.clone());
    if let Some(cancel) = turn_cancel {
        cancel.cancel();
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        while state.active.turns.lock().unwrap().contains_key(&session) {
            if tokio::time::Instant::now() >= deadline {
                return response(
                    409,
                    json!({"error":"CONFLICT","details":"Cannot restart while session is streaming"}),
                );
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    }
    let Some(edit_lease) = state.reserve_idle_session(&session) else {
        return response(
            409,
            json!({"error":"CONFLICT","details":"Cannot restart while session is streaming"}),
        );
    };
    let selection = edit::Selection {
        message_id,
        from_end,
        index,
        expected,
    };
    // The edit and provider retirement must finish even if the request disconnects.
    tokio::spawn(async move {
        let _edit_lease = edit_lease;
        let outcome = state
            .auth
            .with_database(move |db| Ok(edit::truncate(db, &admitted, selection)?))
            .await;
        match outcome {
            Ok(Restart::Unavailable) => response(404, json!({"error":"SESSION_NOT_FOUND"})),
            Ok(Restart::NotFound) => response(
                404,
                json!({"error":"NOT_FOUND","details":"Message not found"}),
            ),
            Ok(Restart::NotUser) => validation("Only user messages can be edited/restarted"),
            Ok(Restart::Changed) => response(
                409,
                json!({"error":"CONFLICT","details":"The message changed or is no longer present; refresh the chat before editing it"}),
            ),
            Ok(Restart::Done) => {
                state.factory.retire_provider_session(&session).await;
                match crate::runtime::chat_projection::project_messages(
                    state.auth.clone(),
                    user.id.clone(),
                    session.clone(),
                    None,
                    None,
                )
                .await
                {
                    Ok(mut projected) => {
                        projected["ok"] = json!(true);
                        projected["sessionId"] = json!(session);
                        projected["streaming"] = json!(false);
                        response(200, projected)
                    }
                    Err(_) => auth::internal_error(),
                }
            }
            Err(_) => auth::internal_error(),
        }
    })
    .await
    .unwrap_or_else(|_| auth::internal_error())
}
async fn cancel_request(
    state: ChatRoutes,
    path_session: Option<String>,
    request: Request,
) -> Response {
    let user = match auth::require_user(&state.auth, request.headers()).await {
        Ok(user) => user,
        Err(error) => return *error,
    };
    let value = match body(&state, request).await {
        Ok(value) => value,
        Err(error) => return *error,
    };
    let (session, send_now) = match path_session {
        Some(session) => match send_now_target(&value) {
            Ok(target) => (session, target),
            Err(error) => return *error,
        },
        None => match serde_json::from_value::<CancelBody>(value) {
            Ok(body) => (body.session_id, None),
            Err(_) => return response(400, json!({"error":"INVALID_CANCEL_REQUEST"})),
        },
    };
    if !valid_session(&session) {
        return response(400, json!({"error":"INVALID_CANCEL_REQUEST"}));
    }
    if crate::runtime::temporary_chat::is_temporary(&session) {
        return match temporary::lookup(&state.temporary, &user.id, &session).await {
            Ok(chat) if send_now.is_none() => {
                temporary::private(200, json!({"ok":true,"cancelled":chat.cancel()}))
            }
            Ok(_) => response(400, json!({"error":"TEMPORARY_CHAT_OPTION_UNSUPPORTED"})),
            Err(error) => *error,
        };
    }
    if let Err(error) = owned_session(&state, &user.id, &session).await {
        return *error;
    }
    // A stop-and-send first moves the selected entry to the head of the queue. The turn's end then
    // drains the queue, so that entry runs next.
    let expected = if let Some(id) = &send_now {
        match state.select_queued_now(&user.id, &session, id).await {
            Ok(binding) => Some(Some(binding)),
            Err(error) => return *error,
        }
    } else {
        None
    };
    match state
        .stop_owned_chat(&user.id, &session, send_now.as_deref(), expected)
        .await
    {
        Ok(cancelled) => response(200, json!({"ok":true,"cancelled":cancelled})),
        Err(error) => *error,
    }
}

/// What a path cancel may carry. Node reads only `queuedMessageId`: when it is present it must be a
/// non-empty string, and it names the entry to send next. Any other body is an ordinary cancel.
fn send_now_target(value: &Value) -> Result<Option<String>, Box<Response>> {
    let Some(id) = value
        .as_object()
        .and_then(|object| object.get("queuedMessageId"))
    else {
        return Ok(None);
    };
    match id.as_str() {
        Some(id) if !id.trim().is_empty() => Ok(Some(id.to_owned())),
        _ => Err(Box::new(validation(
            "queuedMessageId must be a non-empty string",
        ))),
    }
}
impl ChatRoutes {
    pub(crate) async fn owned_active_sessions(
        &self,
        owner: String,
    ) -> Result<Vec<String>, Box<dyn std::error::Error + Send + Sync>> {
        self.auth
            .with_database(move |db| {
                let sessions = SessionService::new(db).list(SessionFilter {
                    status: Some("active"),
                    user_id: Some(&owner),
                    ..Default::default()
                })?;
                Ok(sessions.into_iter().map(|session| session.id).collect())
            })
            .await
    }

    /// Enqueue the snapshot while holding the same lock as streaming transitions,
    /// so a delayed snapshot cannot overwrite a more recent state on the socket.
    pub(crate) fn with_streaming_snapshot(
        &self,
        owner: &str,
        mut sessions: Vec<String>,
        enqueue: impl FnOnce(Vec<String>),
    ) {
        let turns = self.active.turns.lock().unwrap();
        sessions.retain(|session| {
            turns
                .get(session)
                .is_some_and(|turn| turn.stream_turn_id.is_some() && turn.owner == owner)
        });
        enqueue(sessions);
    }
}

/// List live turns only while their sessions remain active and owned by the caller.
async fn streaming_sessions(
    State(state): State<ChatRoutes>,
    headers: axum::http::HeaderMap,
) -> Response {
    if !state.auth.origin_allowed(&headers) {
        return response(403, json!({"error":"ORIGIN_FORBIDDEN"}));
    }
    let Some(user) = state.auth.resolve_user(&headers) else {
        return auth::denied();
    };
    let ids: Vec<String> = state
        .active
        .turns
        .lock()
        .unwrap()
        .iter()
        .filter(|(_, turn)| turn.owner == user.id)
        .map(|(id, _)| id.clone())
        .collect();
    match state.owned_active_sessions(user.id).await {
        Ok(mut sessions) => {
            sessions.retain(|id| ids.contains(id));
            private_history_response(json!({"sessionIds": sessions}))
        }
        Err(_) => auth::internal_error(),
    }
}

/// Lightweight overview polling: whether a native turn is active for an owned session.
async fn runtime(
    State(state): State<ChatRoutes>,
    Path(session): Path<String>,
    request: Request,
) -> Response {
    let user = match auth::require_user(&state.auth, request.headers()).await {
        Ok(user) => user,
        Err(error) => return *error,
    };
    if !valid_session(&session) {
        return response(400, json!({"error":"INVALID_SESSION"}));
    }
    if crate::runtime::temporary_chat::is_temporary(&session) {
        let chat = match temporary::lookup(&state.temporary, &user.id, &session).await {
            Ok(chat) => chat,
            Err(error) => return *error,
        };
        return match chat.snapshot(0, None) {
            Some(snapshot) => temporary::private(200, snapshot),
            None => temporary::missing(),
        };
    }
    match state.snapshot_for_owner(&user.id, &session, false).await {
        Ok(snapshot) => private_history_response(snapshot),
        Err(error) => *error,
    }
}
async fn session_loop(
    State(state): State<ChatRoutes>,
    Path(session): Path<String>,
    request: Request,
) -> Response {
    let user = match auth::require_user(&state.auth, request.headers()).await {
        Ok(user) => user,
        Err(error) => return *error,
    };
    if !valid_session(&session) {
        return response(400, json!({"error":"INVALID_SESSION"}));
    }
    let owner = user.id.clone();
    let found = state
        .auth
        .with_database(move |db| {
            Ok(SessionService::new(db)
                .get(&session, Some(&owner))?
                .map(|session| {
                    json!({
                        "loop": crate::services::chat_loops::owner_loop_view(&session),
                        "history": crate::services::chat_loops::owner_loop_history(&session),
                    })
                }))
        })
        .await;
    match found {
        Ok(None) => response(404, json!({"error":"NOT_FOUND"})),
        Ok(Some(current)) => private_history_response(current),
        Err(_) => auth::internal_error(),
    }
}
/// Change the saved loop and notify the chat owner.
async fn session_loop_control(
    State(state): State<ChatRoutes>,
    Path(session): Path<String>,
    request: Request,
) -> Response {
    let user = match auth::require_user(&state.auth, request.headers()).await {
        Ok(user) => user,
        Err(error) => return *error,
    };
    if !valid_session(&session) {
        return response(400, json!({"error":"INVALID_SESSION"}));
    }
    let body = match body(&state, request).await {
        Ok(body) => body,
        Err(error) => return *error,
    };
    let action = match body.get("action").and_then(Value::as_str) {
        Some(action @ ("pause" | "resume" | "stop")) => Some(action.to_owned()),
        _ => None,
    };
    let loop_id = body
        .get("loopId")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let action = action.filter(|_| body.get("loopId").is_none() || loop_id.is_some());
    let owner = user.id.clone();
    let runtime = state.loop_runtime();
    // Ownership is answered before validation, as in Node.
    let resume_requested = action.as_deref() == Some("resume");
    let session_for_db = session.clone();
    let controlled = state
        .auth
        .with_database(move |db| {
            if SessionService::new(db)
                .get(&session_for_db, Some(&owner))?
                .is_none()
            {
                return Ok(None);
            }
            Ok(Some(action.map(|action| {
                crate::services::chat_loops::ChatLoopService::new(db, runtime).control_saved(
                    &session_for_db,
                    &action,
                    Some(&owner),
                    loop_id.as_deref(),
                )?;
                SessionService::new(db)
                    .get(&session_for_db, Some(&owner))
                    .map_err(|error| error.to_string())?
                    .map(|session| crate::services::chat_loops::owner_loop_view(&session))
                    .ok_or_else(|| "Active chat not found".to_owned())
            })))
        })
        .await;
    match controlled {
        Ok(None) => response(404, json!({"error":"NOT_FOUND"})),
        Ok(Some(None)) => response(400, json!({"error":"VALIDATION_ERROR"})),
        Ok(Some(Some(Ok(current)))) => {
            if resume_requested {
                state.wake_loop(&session);
            }
            response(200, json!({"loop": current}))
        }
        Ok(Some(Some(Err(details)))) => {
            response(409, json!({"error":"LOOP_CONFLICT","details":details}))
        }
        Err(_) => auth::internal_error(),
    }
}
/// Branch a session, freezing any response progress persisted by its live turn.
async fn session_fork(
    State(state): State<ChatRoutes>,
    Path(session): Path<String>,
    request: Request,
) -> Response {
    let user = match auth::require_user(&state.auth, request.headers()).await {
        Ok(user) => user,
        Err(error) => return *error,
    };
    if !valid_session(&session) {
        return response(400, json!({"error":"INVALID_SESSION"}));
    }
    let mut kinds = url::form_urlencoded::parse(request.uri().query().unwrap_or("").as_bytes())
        .filter_map(|(key, value)| (key == "kind").then_some(value));
    use crate::services::sessions::ForkKind;
    let kind = match (kinds.next().as_deref(), kinds.next()) {
        (None, _) => Some(ForkKind::Question),
        (Some("manual"), None) => Some(ForkKind::Manual),
        (Some("side"), None) => Some(ForkKind::Side),
        _ => None,
    };
    let owner = user.id.clone();
    let activity = state.project_activity.clone();
    let active = state.active.clone();
    let consent = state.consent.clone();
    let forked = state
        .auth
        .with_database(move |db| {
            let sessions = SessionService::new(db);
            let Some(kind) = kind else {
                return Ok(if sessions.get(&session, Some(&owner))?.is_some() {
                    Err("Unknown fork kind")
                } else {
                    Ok(None)
                });
            };
            // This database worker also writes the model checkpoints and stream frames.
            // Capture and copy together, with no turn writes interleaving between them.
            let turn_id = active
                .turns
                .lock()
                .unwrap()
                .get(&session)
                .filter(|turn| turn.owner == owner)
                .and_then(|turn| turn.stream_turn_id.clone());
            let live = if let Some(turn_id) = turn_id {
                crate::runtime::chat_projection::live_fork_snapshot(
                    db,
                    &session,
                    &owner,
                    &turn_id,
                    consent.as_ref(),
                )?
            } else {
                None
            };
            let branch = sessions.fork_with_kind(&session, &owner, kind, live.as_ref())?;
            if let Some(branch) = &branch {
                let initialize = || -> Result<(), auth::Error> {
                    let settings = SessionStateService::new(db);
                    let keys = [
                        "chat.provider",
                        "chat.cliModels",
                        "chat.reasoningEffort",
                        "chat.providerRuntimeMode",
                    ]
                    .map(str::to_owned);
                    settings.set(&branch.id, &settings.get(&session, Some(&keys))?)?;
                    super::sessions::new_audit(db, &branch.created_at, &branch.id, "fork")?;
                    if let Some(project) = &branch.project_id {
                        crate::services::projects::ProjectService::new(db)
                            .touch_and_publish(project, activity.as_ref())?;
                    }
                    Ok(())
                };
                if let Err(error) = initialize() {
                    eprintln!(
                        "Failed to initialize fork settings or audit for {}: {error}",
                        branch.id
                    );
                }
            }
            Ok(Ok(branch))
        })
        .await;
    match forked {
        Ok(Ok(Some(branch))) => {
            if let Some(hub) = state
                .ws_hub
                .as_ref()
                .and_then(|slot| slot.lock().ok().and_then(|slot| slot.clone()))
            {
                hub.broadcast_user_event(
                    &user.id,
                    json!({
                        "type":"chat.created",
                        "sessionId":"",
                        "timestamp":branch.created_at,
                        "payload":{"projectId":branch.project_id,"session":branch},
                    }),
                );
            }
            response(201, json!(branch))
        }
        Ok(Ok(None)) => response(
            404,
            json!({"error":"NOT_FOUND","details":"Session not found"}),
        ),
        Ok(Err(details)) => response(400, json!({"error":"VALIDATION_ERROR","details":details})),
        Err(_) => auth::internal_error(),
    }
}
async fn session_loop_checks(
    State(state): State<ChatRoutes>,
    Path(session): Path<String>,
    request: Request,
) -> Response {
    let user = match auth::require_user(&state.auth, request.headers()).await {
        Ok(user) => user,
        Err(error) => return *error,
    };
    if !valid_session(&session) {
        return response(400, json!({"error":"INVALID_SESSION"}));
    }
    let value = match body(&state, request).await {
        Ok(value) => value,
        Err(error) => return *error,
    };
    let owner = user.id;
    let lookup = state
        .auth
        .with_database({
            let session = session.clone();
            let owner = owner.clone();
            move |db| Ok(SessionService::new(db).get(&session, Some(&owner))?)
        })
        .await;
    let mut existing = match lookup {
        Ok(Some(existing)) => existing,
        Ok(None) => return response(404, json!({"error":"NOT_FOUND"})),
        Err(_) => return auth::internal_error(),
    };
    let Some(checks) = value["checks"].as_array() else {
        return response(400, json!({"error":"VALIDATION_ERROR"}));
    };
    if checks.len() > 20 || checks.iter().any(|c| !c["command"].is_string()) {
        return response(400, json!({"error":"VALIDATION_ERROR"}));
    }
    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let metadata = match crate::services::chat_loops::configure_user_checks(&existing, checks, &now)
    {
        Ok(metadata) => metadata,
        Err(details) => return loop_checks_conflict(&details),
    };
    let metadata = match crate::services::chat_loops::guard_workspace(&metadata) {
        Ok(Some(root)) => match capture_check_guard(&state, &owner, &session, root, metadata).await
        {
            Ok(metadata) => metadata,
            Err(details) => return loop_checks_conflict(&details),
        },
        Ok(None) => metadata,
        Err(details) => return loop_checks_conflict(&details),
    };
    let user_events = state.user_events.clone();
    let updated = state
        .auth
        .with_database(move |db| {
            let changed = db.execute(
                "UPDATE sessions SET metadata = ?1 WHERE id = ?2 AND user_id = ?3 \
             AND status = 'active' AND metadata IS ?4 AND project_id IS ?5 AND project_path IS ?6",
                rusqlite::params![
                    &metadata,
                    &session,
                    &owner,
                    &existing.metadata,
                    &existing.project_id,
                    &existing.project_path
                ],
            )?;
            if changed != 1 {
                return Ok(loop_checks_conflict(
                    "Loop changed before it could be saved",
                ));
            }
            existing.metadata = Some(metadata);
            if let Some(sink) = user_events {
                sink(&owner, "chat.updated", json!({"session": &existing}));
            }
            Ok(response(
                200,
                json!({"loop": crate::services::chat_loops::owner_loop_view(&existing)}),
            ))
        })
        .await;
    updated.unwrap_or_else(|_| auth::internal_error())
}

fn loop_checks_conflict(details: &str) -> Response {
    response(409, json!({"error":"LOOP_CONFLICT","details":details}))
}

#[cfg(target_os = "linux")]
async fn capture_check_guard(
    state: &ChatRoutes,
    owner: &str,
    session: &str,
    root: String,
    metadata: String,
) -> Result<String, String> {
    let unavailable = "Checks need a gateway-local project directory";
    let store = state.loop_guards.clone().ok_or(unavailable)?;
    let authority = crate::runtime::preview_authority::LocalPreviewScope::new(
        state.auth.clone(),
        store.filesystem(),
    );
    let requested = PathBuf::from(root);
    let workspace = authority
        .pin(owner.to_owned(), session.to_owned(), requested.clone())
        .await
        .map_err(|_| unavailable)?;
    // Let bounded capture finish if the request disconnects. The dropped request
    // cannot commit a snapshot reference or close the shared Git process pool.
    let session_id = session.to_owned();
    let capture_root = workspace.path.clone();
    let directory = workspace.directory.clone();
    let guard =
        tokio::spawn(async move { store.capture(capture_root, directory, session_id).await })
            .await
            .map_err(|_| "Could not save the protected-file snapshot")?
            .map_err(|error| error.to_string())?;
    let current = authority
        .pin(owner.to_owned(), session.to_owned(), requested)
        .await
        .map_err(|_| unavailable)?;
    if !workspace.matches(&current).map_err(|_| unavailable)? {
        return Err(unavailable.into());
    }
    crate::services::chat_loops::attach_guard(&metadata, &guard)
}

#[cfg(not(target_os = "linux"))]
async fn capture_check_guard(
    _: &ChatRoutes,
    _: &str,
    _: &str,
    _: String,
    _: String,
) -> Result<String, String> {
    Err("Checks need a gateway-local project directory".into())
}

async fn session_plan(
    State(state): State<ChatRoutes>,
    Path(session): Path<String>,
    request: Request,
) -> Response {
    let user = match auth::require_user(&state.auth, request.headers()).await {
        Ok(user) => user,
        Err(error) => return *error,
    };
    if !valid_session(&session) {
        return response(400, json!({"error":"INVALID_SESSION"}));
    }
    let path = request.uri().path().to_owned();
    let action = if path.ends_with("/reject") {
        "reject"
    } else if path.ends_with("/execute") {
        "execute"
    } else {
        "get"
    };
    let owner = user.id.clone();
    let result = state
        .auth
        .with_database(move |db| {
            let svc = SessionService::new(db);
            let Some(existing) = svc.get(&session, Some(&owner))? else {
                return Ok(None);
            };
            let mut metadata: Value = existing
                .metadata
                .as_deref()
                .and_then(|s| serde_json::from_str(s).ok())
                .unwrap_or_else(|| json!({}));
            let pending = metadata
                .get("pendingPlan")
                .filter(|v| !v.is_null())
                .cloned();
            let Some(mut plan) = pending else {
                return Ok(Some(None));
            };
            if action == "get" {
                return Ok(Some(Some(json!({"plan": plan}))));
            }
            let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
            if let Some(obj) = metadata.as_object_mut() {
                obj.remove("pendingPlan");
            }
            if let Some(plan_obj) = plan.as_object_mut() {
                plan_obj.insert(
                    "status".into(),
                    json!(if action == "execute" {
                        "executing"
                    } else {
                        "rejected"
                    }),
                );
                plan_obj.insert("updatedAt".into(), json!(&now));
            }
            let serialized = serde_json::to_string(&metadata)?;
            db.execute(
                "UPDATE sessions SET metadata = ?1 WHERE id = ?2 AND user_id = ?3",
                rusqlite::params![&serialized, &session, &owner],
            )?;
            Ok(Some(Some(json!({"ok": true, "plan": plan}))))
        })
        .await;
    match result {
        Ok(Some(Some(payload))) if action == "get" => private_history_response(payload),
        Ok(Some(Some(payload))) => response(200, payload),
        Ok(Some(None)) => response(
            404,
            json!({"error":"NOT_FOUND","details":"No pending plan for this session"}),
        ),
        Ok(None) => response(
            404,
            json!({"error":"NOT_FOUND","details":"Session not found"}),
        ),
        Err(_) => auth::internal_error(),
    }
}
/// Lazily loaded identity/context snapshot of one visible message. Rows follow the messages
/// endpoint order; empty assistant placeholders are not visible. The Node gateway also
/// recomputes size metrics for old snapshots; the stored JSON is returned as persisted here.
async fn message_context_flow(
    State(state): State<ChatRoutes>,
    Path((session, index)): Path<(String, String)>,
    request: Request,
) -> Response {
    let user = match auth::require_user(&state.auth, request.headers()).await {
        Ok(user) => user,
        Err(error) => return *error,
    };
    if !valid_session(&session) {
        return response(400, json!({"error":"INVALID_SESSION"}));
    }
    if let Err(error) = owned_session(&state, &user.id, &session).await {
        return *error;
    }
    let digits = index.trim_start().trim_start_matches('+');
    let (negative, digits) = match digits.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, digits),
    };
    let digits: String = digits.chars().take_while(char::is_ascii_digit).collect();
    let parsed = digits.parse::<usize>().ok();
    let Some(index) = parsed.filter(|n| !negative || *n == 0) else {
        return response(
            400,
            json!({"error":"VALIDATION_ERROR","details":"messageIndex must be a non-negative integer"}),
        );
    };
    let flow = state
        .auth
        .with_database(move |db| {
            let mut statement = db.prepare(
                "SELECT context_flow, role, content, tool_calls FROM messages WHERE session_id = ?1 ORDER BY created_at, id",
            )?;
            let rows = statement.query_map([&session], |row| {
                Ok((
                    row.get::<_, Option<String>>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, Option<String>>(3)?,
                ))
            })?;
            let mut visible = 0usize;
            for row in rows {
                let (flow, role, content, calls) = row?;
                let empty = |v: &Option<String>| v.as_deref().is_none_or(str::is_empty);
                if role == "assistant" && empty(&content) && empty(&calls) {
                    continue;
                }
                if visible == index {
                    return Ok(Some(flow));
                }
                visible += 1;
            }
            Ok(None)
        })
        .await;
    match flow {
        Ok(Some(flow)) => {
            let parsed = flow
                .and_then(|text| serde_json::from_str::<Value>(&text).ok())
                .filter(|v| v["rounds"].is_array());
            private_history_response(json!({"contextFlow":parsed}))
        }
        Ok(None) => response(
            404,
            json!({"error":"NOT_FOUND","details":"Message not found"}),
        ),
        Err(_) => auth::internal_error(),
    }
}
/// Full persisted body of one sub-agent, loaded when its card is expanded.
async fn session_sub_agent(
    State(state): State<ChatRoutes>,
    Path((session, sub_agent)): Path<(String, String)>,
    request: Request,
) -> Response {
    let user = match auth::require_user(&state.auth, request.headers()).await {
        Ok(user) => user,
        Err(error) => return *error,
    };
    if !valid_session(&session) {
        return response(400, json!({"error":"INVALID_SESSION"}));
    }
    if let Err(error) = owned_session(&state, &user.id, &session).await {
        return *error;
    }
    let found = state
        .auth
        .with_database(move |db| {
            use rusqlite::OptionalExtension;
            db.query_row(
                "SELECT sub_agent_id, session_id, message_id, performative, rounds, duration_ms, created_at, content, segments, tool_calls FROM sub_agent_history WHERE sub_agent_id = ?1 AND session_id = ?2",
                [&sub_agent, &session],
                |row| {
                    let json_column = |i: usize| -> rusqlite::Result<Value> {
                        Ok(row
                            .get::<_, Option<String>>(i)?
                            .and_then(|text| serde_json::from_str(&text).ok())
                            .unwrap_or(Value::Null))
                    };
                    Ok(json!({
                        "subAgentId": row.get::<_, String>(0)?,
                        "sessionId": row.get::<_, Option<String>>(1)?,
                        "messageId": row.get::<_, Option<String>>(2)?,
                        "performative": row.get::<_, Option<String>>(3)?,
                        "rounds": row.get::<_, Option<i64>>(4)?,
                        "durationMs": row.get::<_, Option<i64>>(5)?,
                        "createdAt": row.get::<_, rusqlite::types::Value>(6)?.into_json(),
                        "content": json_column(7)?,
                        "segments": json_column(8)?,
                        "toolCalls": json_column(9)?,
                    }))
                },
            )
            .optional()
            .map_err(Into::into)
        })
        .await;
    match found {
        Ok(Some(sub_agent)) => private_history_response(json!({"subAgent":sub_agent})),
        Ok(None) => response(
            404,
            json!({"error":"NOT_FOUND","details":"Sub-agent not found"}),
        ),
        Err(_) => auth::internal_error(),
    }
}
trait IntoJson {
    fn into_json(self) -> Value;
}
impl IntoJson for rusqlite::types::Value {
    fn into_json(self) -> Value {
        match self {
            Self::Integer(n) => json!(n),
            Self::Real(n) => json!(n),
            Self::Text(s) => json!(s),
            _ => Value::Null,
        }
    }
}
/// Pre-warming is an optimisation only. This gateway starts provider sessions
/// per turn, so it never warms one and says so, which clients treat as a no-op.
async fn prewarm(State(state): State<ChatRoutes>, request: Request) -> Response {
    let user = match auth::require_user(&state.auth, request.headers()).await {
        Ok(user) => user,
        Err(error) => return *error,
    };
    let payload = match body(&state, request).await {
        Ok(payload) => payload,
        Err(error) => return *error,
    };
    let session = match payload["sessionId"].as_str() {
        Some(id) if !id.is_empty() => id.to_owned(),
        _ => {
            return response(
                400,
                json!({"error":"VALIDATION_ERROR","details":"sessionId is required"}),
            );
        }
    };
    let provider = payload["provider"].as_str().unwrap_or_default();
    if provider.is_empty() || provider == "jait" {
        return response(
            200,
            json!({"status":"skipped","reason":"not-a-cli-provider"}),
        );
    }
    if !valid_session(&session) {
        return response(400, json!({"error":"INVALID_SESSION"}));
    }
    let owner = user.id.clone();
    let found = state
        .auth
        .with_database(move |db| {
            Ok(SessionService::new(db)
                .get(&session, Some(&owner))?
                .is_some())
        })
        .await;
    match found {
        Ok(true) => response(
            200,
            json!({"status":"skipped","reason":"prewarm-unavailable"}),
        ),
        Ok(false) => response(
            404,
            json!({"error":"NOT_FOUND","details":"Session not found"}),
        ),
        Err(_) => auth::internal_error(),
    }
}
async fn session_change(
    State(state): State<ChatRoutes>,
    Path((session_id, change_id)): Path<(String, String)>,
    headers: axum::http::HeaderMap,
) -> Response {
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(error) => return *error,
    };
    let owner = user.id;
    let found = state
        .auth
        .with_database(move |db| {
            let owned = db
                .query_row(
                    "SELECT user_id FROM sessions WHERE id = ?1",
                    [&session_id],
                    |row| row.get::<_, String>(0),
                )
                .ok()
                .is_some_and(|session_owner| session_owner == owner);
            if !owned {
                return Ok(None);
            }
            Ok(crate::services::audit::AuditWriter::new(db)
                .get_recorded_change(&session_id, &change_id)?)
        })
        .await;
    match found {
        Ok(Some(change)) => private_history_response(json!({"change": change})),
        Ok(None) => response(
            404,
            json!({"error":"NOT_FOUND","details":"Change record not found"}),
        ),
        Err(_) => auth::internal_error(),
    }
}

async fn messages(
    State(state): State<ChatRoutes>,
    Path(session): Path<String>,
    request: Request,
) -> Response {
    if !state.auth.origin_allowed(request.headers()) {
        return response(403, json!({"error":"ORIGIN_FORBIDDEN"}));
    }
    let Some(user) = state.auth.resolve_user(request.headers()) else {
        return auth::denied();
    };
    if !valid_session(&session) {
        let owner = user.id.clone();
        return match state
            .auth
            .with_read_database(move |db| Ok(UserService::new(db).exists(&owner)?))
            .await
        {
            Ok(true) => response(400, json!({"error":"INVALID_SESSION"})),
            Ok(false) => auth::denied(),
            Err(error) => auth::database_failure(&error),
        };
    }
    let mut window = MessageWindow::default();
    let mut prompt_index = false;
    let mut metrics_view = false;
    let mut invalid_query = false;
    for (key, value) in url::form_urlencoded::parse(request.uri().query().unwrap_or("").as_bytes())
    {
        match key.as_ref() {
            "limit" if window.limit.is_none() => match value.parse::<usize>() {
                Ok(value) if (1..=100).contains(&value) => window.limit = Some(value),
                _ => {
                    invalid_query = true;
                    break;
                }
            },
            "before"
                if window.before.is_none()
                    && !value.is_empty()
                    && value.len() <= 20
                    && value.bytes().all(|byte| byte.is_ascii_digit())
                    && value.parse::<usize>().is_ok() =>
            {
                window.before = Some(value.into_owned());
            }
            "start"
                if window.start.is_none() && value.bytes().all(|byte| byte.is_ascii_digit()) =>
            {
                match value.parse::<usize>() {
                    Ok(value) => window.start = Some(value),
                    Err(_) => {
                        invalid_query = true;
                        break;
                    }
                }
            }
            "view" if !prompt_index && !metrics_view && value == "prompt-index" => {
                prompt_index = true
            }
            "view" if !prompt_index && !metrics_view && value == "metrics" => metrics_view = true,
            _ => {
                invalid_query = true;
                break;
            }
        }
    }
    if crate::runtime::temporary_chat::is_temporary(&session) {
        let chat = match temporary::lookup(&state.temporary, &user.id, &session).await {
            Ok(chat) => chat,
            Err(error) => return *error,
        };
        if invalid_query || prompt_index || metrics_view || window.start.is_some() {
            return response(400, json!({"error":"INVALID_QUERY"}));
        }
        let before = window
            .before
            .as_deref()
            .and_then(|value| value.parse().ok());
        return match chat.snapshot(window.limit.unwrap_or(50), before) {
            Some(snapshot) => private_history_response(snapshot),
            None => temporary::missing(),
        };
    }
    if invalid_query || prompt_index || metrics_view {
        // Preserve authorization-before-validation behavior.
        let session_id = session.clone();
        let reader_id = user.id.clone();
        match state
            .auth
            .with_read_database(move |db| {
                use rusqlite::OptionalExtension;
                if !UserService::new(db).exists(&reader_id)? {
                    return Ok(Err(()));
                }
                let owner = db
                    .prepare_cached(
                        "SELECT s.user_id FROM sessions s WHERE s.id=?1 AND s.status='active' AND (s.user_id=?2 OR (s.shared_with_project=1 AND EXISTS (SELECT 1 FROM projects p WHERE p.id=s.project_id AND p.status='active' AND (p.user_id=?2 OR EXISTS (SELECT 1 FROM project_members m WHERE m.project_id=p.id AND m.user_id=?2)))))",
                    )?
                    .query_row(rusqlite::params![session_id, reader_id], |row| {
                        row.get::<_, Option<String>>(0)
                    })
                    .optional()?
                    .flatten();
                Ok(Ok(owner))
            })
            .await
        {
            Ok(Err(())) => return auth::denied(),
            Ok(Ok(None)) => return response(404, json!({"error":"SESSION_NOT_FOUND"})),
            Ok(Ok(Some(_))) => {}
            Err(error) => return auth::database_failure(&error),
        }
        if invalid_query {
            return response(400, json!({"error":"INVALID_QUERY"}));
        }
        if metrics_view {
            return match crate::runtime::chat_projection::project_session_metrics(
                state.auth.clone(),
                user.id,
                session,
            )
            .await
            {
                Ok(Some(value)) => private_history_response(value),
                Ok(None) => response(404, json!({"error":"SESSION_NOT_FOUND"})),
                Err(_) => auth::internal_error(),
            };
        }
        return match crate::runtime::chat_projection::project_prompt_index(
            state.auth.clone(),
            user.id,
            session,
        )
        .await
        {
            Ok(Some(value)) => private_history_response(value),
            Ok(None) => response(404, json!({"error":"SESSION_NOT_FOUND"})),
            Err(_) => auth::internal_error(),
        };
    }
    const SUMMARY_MEDIA_TYPE: &str = "application/vnd.jait.chat-history-summary+json";
    window.summarize_tools = request
        .headers()
        .get_all(header::ACCEPT)
        .iter()
        .filter_map(|header| header.to_str().ok())
        .flat_map(|value| value.split(','))
        .any(|value| {
            value
                .split(';')
                .next()
                .is_some_and(|media_type| media_type.trim() == SUMMARY_MEDIA_TYPE)
        });
    // Single-hop read-pool snapshot guarded by the active-turn revision counter.
    let snapshot = state.active.snapshot(&session);
    for _ in 0..3 {
        let (revision, streaming_owner) = {
            let turns = state.active.turns.lock().unwrap();
            (
                snapshot.revision.as_ref().unwrap().load(Ordering::Relaxed),
                turns.get(&session).map(|turn| turn.owner.clone()),
            )
        };
        let loaded = crate::runtime::chat_projection::project_message_window_for_http(
            state.auth.clone(),
            user.id.clone(),
            session.clone(),
            window.clone(),
            true,
            state.consent.clone(),
            streaming_owner,
        )
        .await;
        match loaded {
            Ok(crate::runtime::chat_projection::HttpWindowResult::Unauthorized) => {
                return auth::denied();
            }
            Ok(crate::runtime::chat_projection::HttpWindowResult::NotFound) => {
                return response(404, json!({"error":"SESSION_NOT_FOUND"}));
            }
            Ok(crate::runtime::chat_projection::HttpWindowResult::ReadyBytes { bytes }) => {
                let _turns = state.active.turns.lock().unwrap();
                if snapshot.revision.as_ref().unwrap().load(Ordering::Relaxed) != revision {
                    continue;
                }
                return private_history_bytes_response(bytes);
            }
            Ok(crate::runtime::chat_projection::HttpWindowResult::Ready { owner, mut value }) => {
                let turns = state.active.turns.lock().unwrap();
                if snapshot.revision.as_ref().unwrap().load(Ordering::Relaxed) != revision {
                    continue;
                }
                value["streaming"] =
                    json!(turns.get(&session).is_some_and(|turn| turn.owner == owner));
                return private_history_response(value);
            }
            Err(_) => return auth::internal_error(),
        }
    }
    response(503, json!({"error":"CHAT_SNAPSHOT_BUSY"}))
}

fn private_history_response(body: Value) -> Response {
    (
        [(header::CACHE_CONTROL, "private, no-store")],
        axum::Json(body),
    )
        .into_response()
}

fn private_history_bytes_response(bytes: Vec<u8>) -> Response {
    (
        [
            (header::CONTENT_TYPE, "application/json"),
            (header::CACHE_CONTROL, "private, no-store"),
        ],
        bytes,
    )
        .into_response()
}

async fn message_tool_call(
    Path((session_id, row_id)): Path<(String, String)>,
    State(state): State<ChatRoutes>,
    request: Request,
) -> Response {
    let user = match auth::require_user(&state.auth, request.headers()).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    let mut ids = url::form_urlencoded::parse(request.uri().query().unwrap_or("").as_bytes())
        .filter_map(|(key, value)| (key == "callId").then_some(value));
    let Some(call_id) = ids
        .next()
        .filter(|id| !id.is_empty() && ids.next().is_none())
    else {
        return response(404, json!({"error": "NOT_FOUND"}));
    };
    let call_id = call_id.into_owned();
    let result = state
        .auth
        .with_database(move |db| {
            use rusqlite::OptionalExtension;
            let raw: Option<String> = db
                .query_row(
                    "SELECT m.tool_calls FROM messages m JOIN sessions s ON s.id=m.session_id
             WHERE m.id=?1 AND m.session_id=?2 AND m.role='assistant'
               AND s.user_id=?3 AND s.status<>'deleted'",
                    rusqlite::params![row_id, session_id, user.id],
                    |row| row.get::<_, Option<String>>(0),
                )
                .optional()?
                .flatten();
            let value = raw
                .and_then(|raw| serde_json::from_str::<Vec<Value>>(&raw).ok())
                .and_then(|calls| {
                    calls
                        .into_iter()
                        .find(|call| call["callId"].as_str() == Some(call_id.as_str()))
                });
            Ok(value)
        })
        .await;
    match result {
        Ok(Some(call)) => private_history_response(json!({"toolCall": call})),
        Ok(None) => response(404, json!({"error": "NOT_FOUND"})),
        Err(_) => auth::internal_error(),
    }
}

// A successful projection and its lease state must cover the same interval.
// Three attempts bound work when this session itself is changing continuously.
async fn consistent_snapshot<F, Fut, E>(
    active: &Arc<ActiveState>,
    owner: &str,
    session: &str,
    mut project: F,
) -> Result<Option<Value>, E>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<Value, E>>,
{
    let snapshot = active.snapshot(session);
    for _ in 0..3 {
        let revision = snapshot.revision.as_ref().unwrap().load(Ordering::Relaxed);
        let mut value = project().await?;
        let turns = active.turns.lock().unwrap();
        if snapshot.revision.as_ref().unwrap().load(Ordering::Relaxed) != revision {
            continue;
        }
        if !value.is_null() {
            value["streaming"] = json!(turns.get(session).is_some_and(|turn| turn.owner == owner));
        }
        return Ok(Some(value));
    }
    Ok(None)
}
#[cfg(test)]
#[path = "chat_tests.rs"]
mod tests;
