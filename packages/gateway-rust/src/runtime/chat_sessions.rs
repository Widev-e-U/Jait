//! Application-owned admission for the candidate native chat path. Construct one
//! manager per runtime and share clones; no HTTP route or production activation.
use super::{
    chat_events::SkillCard,
    chat_store::SqliteTurnStore,
    chat_turn::{
        GeneratedCheckpoint, NativeSteeringMessage, ReplayCheckpoint, ReplayPrefix, TurnConfig,
        TurnCoordinator, TurnError, TurnEvent, TurnHistory, TurnOutcome, TurnPersistence,
        TurnProvider, TurnTools, json_encoded_len, validate_turn_history,
        validate_turn_history_with_bytes,
    },
};
use crate::{
    execution::process_runner::ProcessCancellation, providers::openai_stream::EventSink,
    security::consent_executor::ToolExecutionContext,
};
use futures_util::future::BoxFuture;
use std::{
    collections::HashSet,
    num::NonZeroU16,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};
use tokio::{
    sync::{OwnedSemaphorePermit, Semaphore},
    time::Instant,
};

/// Admission keys identify the durable history, not a replaceable provider session.
/// All writers for a history must use the same manager and canonical key.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum TurnStoreKey {
    Chat(String),
    Thread(String),
}

/// An authenticated, owned handle to one durable history. Implementations must
/// revalidate authority on every storage operation and choose the same key for
/// all handles that write the same history. Never derive identity from model input.
/// The owned handle must preserve identity and share the same underlying history.
pub trait SessionTurnStore: TurnPersistence + Send + Sync + 'static {
    fn identity(&self) -> (&str, &str);
    fn admission_key(&self) -> TurnStoreKey;
    fn owned_handle(&self) -> Arc<dyn SessionTurnStore>;
    fn load(&self) -> BoxFuture<'_, Result<Vec<TurnEvent>, String>>;

    fn load_for_turn(
        &self,
        _max_history_bytes: usize,
    ) -> BoxFuture<'_, Result<TurnHistory<TurnEvent>, String>> {
        Box::pin(async move { Ok(TurnHistory::new(self.load().await?)) })
    }
}

impl SessionTurnStore for SqliteTurnStore {
    fn identity(&self) -> (&str, &str) {
        SqliteTurnStore::identity(self)
    }
    fn admission_key(&self) -> TurnStoreKey {
        TurnStoreKey::Chat(SqliteTurnStore::identity(self).1.to_owned())
    }
    fn owned_handle(&self) -> Arc<dyn SessionTurnStore> {
        Arc::new(self.clone())
    }
    fn load(&self) -> BoxFuture<'_, Result<Vec<TurnEvent>, String>> {
        Box::pin(SqliteTurnStore::load(self))
    }

    fn load_for_turn(
        &self,
        max_history_bytes: usize,
    ) -> BoxFuture<'_, Result<TurnHistory<TurnEvent>, String>> {
        Box::pin(self.load_history(Some(max_history_bytes)))
    }
}

pub struct SessionTurn<'a> {
    pub config: TurnConfig,
    pub provider: &'a dyn TurnProvider,
    pub tools: &'a dyn TurnTools,
    pub store: &'a dyn SessionTurnStore,
    pub context: &'a ToolExecutionContext,
    pub user_content: String,
    /// `Some(..)` marks an internal continuation (`chat.ts:4558`): `user_content` reaches the
    /// model as a user message, but the chat shows only the optional notice line.
    pub synthetic: Option<SyntheticUser>,
    pub sink: EventSink,
}
#[derive(Clone, Debug, Default)]
pub struct SyntheticUser {
    /// One-line notice persisted for the user, if the caller supplies one.
    pub notice: Option<String>,
}
#[derive(Debug, PartialEq, Eq)]
pub enum SessionTurnError {
    ContextMismatch,
    SessionBusy,
    Capacity,
    Storage(String),
    Turn(TurnError),
}
struct Admission {
    sessions: Mutex<HashSet<TurnStoreKey>>,
    permits: Arc<Semaphore>,
    drained: tokio::sync::Notify,
}
#[derive(Clone)]
pub struct SessionTurnManager(Arc<Admission>);
impl SessionTurnManager {
    pub fn new(max_in_flight: NonZeroU16) -> Self {
        Self(Arc::new(Admission {
            sessions: Mutex::new(HashSet::new()),
            permits: Arc::new(Semaphore::new(usize::from(max_in_flight.get()))),
            drained: tokio::sync::Notify::new(),
        }))
    }
    /// Wait for all admitted work, including detached storage tasks, to finish.
    /// The caller must first prevent new admissions; otherwise an empty snapshot
    /// cannot establish that the manager will remain drained.
    pub async fn wait_drained(&self) {
        loop {
            let notified = self.0.drained.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.0.sessions.lock().unwrap().is_empty() {
                return;
            }
            notified.await;
        }
    }
    /// Acquire the durable-history lease and load history before a caller starts
    /// streaming. Dropped storage jobs retain the lease until they finish.
    pub(crate) async fn prepare(
        &self,
        config: &TurnConfig,
        source: &dyn SessionTurnStore,
        context: &ToolExecutionContext,
    ) -> Result<PreparedSessionTurn, SessionTurnError> {
        let handle = source.owned_handle();
        let (owner, session) = handle.identity();
        if owner != context.user_id || session != context.session_id {
            return Err(SessionTurnError::ContextMismatch);
        }
        config.validate().map_err(SessionTurnError::Turn)?;
        let lease = Arc::new(self.acquire_key(handle.admission_key())?);
        let store = LeasedStore {
            store: handle,
            lease,
            serial: Arc::new(tokio::sync::Mutex::new(())),
            failed: Arc::new(AtomicBool::new(false)),
        };
        let deadline = config.timeout.map(|timeout| Instant::now() + timeout);
        let stored_history = super::chat_turn::bounded(
            store.load(config.max_history_bytes),
            &context.cancellation,
            deadline,
        )
        .await
        .map_err(SessionTurnError::Turn)?
        .map_err(SessionTurnError::Storage)?;
        Self::finish_prepare(store, stored_history, config.max_history_bytes, deadline)
    }

    /// Acquire the durable-history lease using history already loaded in a combined preflight read.
    pub(crate) fn prepare_with_loaded_history(
        &self,
        config: &TurnConfig,
        source: &dyn SessionTurnStore,
        context: &ToolExecutionContext,
        stored_history: TurnHistory<TurnEvent>,
    ) -> Result<PreparedSessionTurn, SessionTurnError> {
        let handle = source.owned_handle();
        let (owner, session) = handle.identity();
        if owner != context.user_id || session != context.session_id {
            return Err(SessionTurnError::ContextMismatch);
        }
        config.validate().map_err(SessionTurnError::Turn)?;
        if context.cancellation.is_cancelled() {
            return Err(SessionTurnError::Turn(TurnError::Cancelled));
        }
        let lease = Arc::new(self.acquire_key(handle.admission_key())?);
        let store = LeasedStore {
            store: handle,
            lease,
            serial: Arc::new(tokio::sync::Mutex::new(())),
            failed: Arc::new(AtomicBool::new(false)),
        };
        let deadline = config.timeout.map(|timeout| Instant::now() + timeout);
        Self::finish_prepare(store, stored_history, config.max_history_bytes, deadline)
    }

    fn finish_prepare(
        store: LeasedStore,
        stored_history: TurnHistory<TurnEvent>,
        max_history_bytes: usize,
        deadline: Option<Instant>,
    ) -> Result<PreparedSessionTurn, SessionTurnError> {
        let mut prefix = stored_history.prefix;
        let todos = stored_history
            .messages
            .iter()
            .rev()
            .find_map(|event| match event {
                TurnEvent::Tool { name, result, .. } if name == "todo" && result.ok => {
                    result.data.as_ref()?.get("items")?.as_array().cloned()
                }
                _ => None,
            })
            .unwrap_or_else(|| std::mem::take(&mut prefix.todos));
        let imported_checkpoint = stored_history
            .messages
            .iter()
            .filter_map(|event| match event {
                TurnEvent::HistoryCheckpoint {
                    content,
                    first_retained_id,
                } => Some((content, first_retained_id)),
                _ => None,
            })
            .enumerate()
            .find_map(|(system_index, (content, id))| {
                id.as_ref()
                    .map(|id| super::chat_turn::HistoryCheckpointSource {
                        system_index,
                        first_retained_id: id.clone(),
                        original_units: content.encode_utf16().count(),
                    })
            });
        let history_messages: Vec<_> = stored_history
            .messages
            .iter()
            .map(TurnEvent::to_message)
            .collect();
        let (ids, history_bytes) =
            validate_turn_history_with_bytes(&history_messages, max_history_bytes)
                .map_err(SessionTurnError::Turn)?;
        if !ids.is_disjoint(&prefix.tool_ids) {
            return Err(SessionTurnError::Turn(TurnError::InvalidHistory));
        }
        Ok(PreparedSessionTurn {
            store,
            prefix,
            history_messages,
            history_bytes,
            prompts: stored_history.prompts,
            tool_sources: stored_history.tool_sources,
            checkpoint: stored_history.checkpoint,
            imported_checkpoint,
            summarized_imported_prompts: stored_history.summarized_imported_prompts,
            todos,
            deadline,
            system_context: None,
            upload_event: None,
        })
    }

    /// The lease covers storage load, generation, tools and every durable write.
    pub async fn run(&self, request: SessionTurn<'_>) -> Result<TurnOutcome, SessionTurnError> {
        let prepared = self
            .prepare(&request.config, request.store, request.context)
            .await?;
        self.run_prepared(request, prepared, None).await
    }

    pub(crate) async fn run_prepared(
        &self,
        request: SessionTurn<'_>,
        prepared: PreparedSessionTurn,
        steering: Option<tokio::sync::mpsc::Receiver<NativeSteeringMessage>>,
    ) -> Result<TurnOutcome, SessionTurnError> {
        let PreparedSessionTurn {
            store,
            prefix,
            mut history_messages,
            history_bytes: _,
            prompts,
            tool_sources,
            checkpoint,
            imported_checkpoint,
            summarized_imported_prompts,
            todos,
            deadline,
            system_context,
            upload_event,
        } = prepared;
        let (owner, session) = store.store.identity();
        if owner != request.context.user_id
            || session != request.context.session_id
            || store.store.admission_key() != request.store.admission_key()
        {
            return Err(SessionTurnError::ContextMismatch);
        }
        request.config.validate().map_err(SessionTurnError::Turn)?;
        let (system_context, skill_card) =
            system_context.map_or((None, None), |(context, card)| (Some(context), card));
        if let Some(sys) = system_context {
            history_messages.push(sys);
        }
        // Provider messages flatten notifications into the user role, and
        // uploaded parts can contain arbitrary document text. Use only the
        // original input before either transformation.
        let presentation = super::chat_instructions::Presentation::for_request(
            &request.user_content,
            request.synthetic.is_some(),
        );
        let user = match request.synthetic {
            Some(SyntheticUser { notice }) => TurnEvent::SyntheticUser {
                content: request.user_content,
                notice: notice.filter(|notice| !notice.trim().is_empty()),
            },
            None => upload_event.unwrap_or(TurnEvent::User {
                content: request.user_content,
            }),
        };
        let result = async {
            if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
                return Err(SessionTurnError::Turn(TurnError::TimedOut));
            }
            TurnCoordinator {
                config: request.config,
                provider: request.provider,
                tools: request.tools,
                persistence: &store,
            }
            .run_with_skill_card(
                TurnHistory {
                    prefix,
                    messages: history_messages,
                    prompts,
                    tool_sources,
                    checkpoint,
                    imported_checkpoint,
                    summarized_imported_prompts,
                },
                user,
                request.context,
                request.sink,
                super::chat_turn::TurnInputs {
                    presentation,
                    initial_deadline: deadline,
                    skill_card,
                    steering,
                    todos: &todos,
                },
            )
            .await
            .map_err(SessionTurnError::Turn)
        }
        .await;
        // A cancelled coordinator can drop a storage future after its SQL was
        // dispatched. Wait for that task's definitive result before finalizing.
        let _drained = store.serial.lock().await;
        if store.failed.load(Ordering::Acquire) {
            return Err(SessionTurnError::Storage(
                "Turn storage operation failed".into(),
            ));
        }
        result
    }

    #[cfg(test)]
    fn acquire(&self, session: &str) -> Result<SessionLease, SessionTurnError> {
        self.acquire_key(TurnStoreKey::Chat(session.to_owned()))
    }
    fn acquire_key(&self, session: TurnStoreKey) -> Result<SessionLease, SessionTurnError> {
        let mut sessions = self.0.sessions.lock().unwrap();
        if sessions.contains(&session) {
            return Err(SessionTurnError::SessionBusy);
        }
        let permit = self
            .0
            .permits
            .clone()
            .try_acquire_owned()
            .map_err(|_| SessionTurnError::Capacity)?;
        sessions.insert(session.clone());
        Ok(SessionLease {
            admission: self.0.clone(),
            session,
            _permit: permit,
        })
    }
}
pub(crate) struct PreparedSessionTurn {
    store: LeasedStore,
    prefix: ReplayPrefix,
    history_messages: Vec<serde_json::Value>,
    history_bytes: usize,
    prompts: Vec<(usize, String)>,
    tool_sources: crate::tools::request_context::ToolExcerptSources,
    checkpoint: Option<ReplayCheckpoint>,
    imported_checkpoint: Option<super::chat_turn::HistoryCheckpointSource>,
    summarized_imported_prompts: u64,
    todos: Vec<serde_json::Value>,
    deadline: Option<Instant>,
    system_context: Option<(serde_json::Value, Option<SkillCard>)>,
    pub(crate) upload_event: Option<TurnEvent>,
}

impl PreparedSessionTurn {
    pub(crate) fn deadline(&self) -> Option<Instant> {
        self.deadline
    }

    pub(crate) fn add_system_context(
        &mut self,
        block: String,
        card: Option<SkillCard>,
        content: &str,
        max_history_bytes: usize,
    ) {
        self.system_context = Some((
            serde_json::json!({"role": "system", "content": block}),
            card,
        ));
        if self
            .validate_user_content(content, max_history_bytes)
            .is_err()
        {
            self.system_context = None;
        }
    }

    /// Validate the exact history including the incoming message before response headers.
    pub(crate) fn validate_user_content(
        &self,
        content: &str,
        max_history_bytes: usize,
    ) -> Result<(), TurnError> {
        let user_msg = match &self.upload_event {
            Some(user) => user.to_message(),
            None => TurnEvent::User {
                content: content.to_owned(),
            }
            .to_message(),
        };
        // History was already validated in `prepare`. Compute exact encoded JSON array length
        // in O(1) without cloning or re-serializing all historical messages.
        let mut total = self.history_bytes;
        let mut count = self.history_messages.len();
        if let Some((sys, _)) = &self.system_context {
            let sys_len = json_encoded_len(sys).map_err(|_| TurnError::HistoryLimit)?;
            total = total.saturating_add(sys_len + usize::from(count > 0));
            count += 1;
        }
        let user_len = json_encoded_len(&user_msg).map_err(|_| TurnError::HistoryLimit)?;
        total = total.saturating_add(user_len + usize::from(count > 0));
        if total > max_history_bytes {
            return Err(TurnError::HistoryLimit);
        }
        // Only fall back to full structural validation if upload_event could have a non-user role.
        if self.upload_event.is_some() {
            let mut history = self.history_messages.clone();
            if let Some((sys, _)) = &self.system_context {
                history.push(sys.clone());
            }
            history.push(user_msg);
            return validate_turn_history(&history, max_history_bytes).map(|_| ());
        }
        Ok(())
    }
}

// Detached store tasks keep admission until the worker replies, even if the turn
// times out or its caller is dropped. A stuck database consumes bounded capacity.
struct LeasedStore {
    store: Arc<dyn SessionTurnStore>,
    lease: Arc<SessionLease>,
    serial: Arc<tokio::sync::Mutex<()>>,
    failed: Arc<AtomicBool>,
}
// Set on unwind as well as an ordinary storage failure. The guard is held
// until the detached task finishes, so the owner observes the flag after drain.
struct StorageTaskFailure(Arc<AtomicBool>);
impl Drop for StorageTaskFailure {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.0.store(true, Ordering::Release);
        }
    }
}
impl LeasedStore {
    async fn supervised<T: Send + 'static>(
        &self,
        operation: impl std::future::Future<Output = Result<T, String>> + Send + 'static,
    ) -> Result<T, String> {
        let guard = self.serial.clone().lock_owned().await;
        let lease = self.lease.clone();
        let failed = self.failed.clone();
        tokio::spawn(async move {
            let _guard = guard;
            let _lease = lease;
            let _panic = StorageTaskFailure(failed.clone());
            let result = operation.await;
            if result.is_err() {
                failed.store(true, Ordering::Release);
            }
            result
        })
        .await
        .map_err(|_| "Turn storage task failed".to_string())?
    }
    async fn load(&self, max_history_bytes: usize) -> Result<TurnHistory<TurnEvent>, String> {
        let store = self.store.clone();
        self.supervised(async move { store.load_for_turn(max_history_bytes).await })
            .await
    }
}
impl TurnPersistence for LeasedStore {
    fn check_capacity(
        &self,
        events: usize,
        bytes: usize,
        max_event_bytes: usize,
    ) -> BoxFuture<'_, Result<(), String>> {
        let store = self.store.clone();
        Box::pin(
            self.supervised(
                async move { store.check_capacity(events, bytes, max_event_bytes).await },
            ),
        )
    }
    fn check_authority(&self) -> BoxFuture<'_, Result<(), String>> {
        let store = self.store.clone();
        Box::pin(self.supervised(async move { store.check_authority().await }))
    }
    fn append(&self, event: TurnEvent) -> BoxFuture<'_, Result<(), String>> {
        let store = self.store.clone();
        Box::pin(self.supervised(async move { store.append(event).await }))
    }
    fn active_trace_message(&self) -> BoxFuture<'_, Option<Arc<str>>> {
        let store = self.store.clone();
        Box::pin(async move {
            self.supervised(async move { Ok(store.active_trace_message().await) })
                .await
                .ok()
                .flatten()
        })
    }
    fn save_history_checkpoint(
        &self,
        checkpoint: GeneratedCheckpoint,
        cancellation: ProcessCancellation,
    ) -> BoxFuture<'_, ()> {
        let store = self.store.clone();
        Box::pin(async move {
            let _ = self
                .supervised(async move {
                    store
                        .save_history_checkpoint(checkpoint, cancellation)
                        .await;
                    Ok(())
                })
                .await;
        })
    }
}
struct SessionLease {
    admission: Arc<Admission>,
    session: TurnStoreKey,
    _permit: OwnedSemaphorePermit,
}
impl Drop for SessionLease {
    fn drop(&mut self) {
        self.admission
            .sessions
            .lock()
            .unwrap()
            .remove(&self.session);
        self.admission.drained.notify_waiters();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        db,
        execution::process_runner::ProcessCancellation,
        providers::openai_stream::{ParsedStream, StreamFailure},
        routes::auth::AuthState,
        security::consent_executor::{ExecutionOrigin, RuntimeMode, ToolResult},
    };
    use futures_util::future::BoxFuture;
    use serde_json::Value;
    use std::{path::Path, time::Duration};
    struct WaitingProvider {
        started: tokio::sync::Notify,
    }
    impl TurnProvider for WaitingProvider {
        fn stream<'a>(
            &'a self,
            _: Value,
            _: &'a ProcessCancellation,
            _: EventSink,
        ) -> BoxFuture<'a, Result<ParsedStream, StreamFailure>> {
            Box::pin(async move {
                self.started.notify_one();
                std::future::pending().await
            })
        }
    }
    struct FinishProvider;
    impl TurnProvider for FinishProvider {
        fn stream<'a>(
            &'a self,
            _: Value,
            _: &'a ProcessCancellation,
            _: EventSink,
        ) -> BoxFuture<'a, Result<ParsedStream, StreamFailure>> {
            Box::pin(async {
                Ok(ParsedStream {
                    content_text: "done".into(),
                    finish_reason: Some("stop".into()),
                    ..ParsedStream::default()
                })
            })
        }
    }
    struct NoTools;
    impl TurnTools for NoTools {
        fn execute<'a>(
            &'a self,
            _: &'a str,
            _: &'a Value,
            _: &'a ToolExecutionContext,
        ) -> BoxFuture<'a, Result<ToolResult, String>> {
            panic!("unexpected tool")
        }
    }
    fn fixture() -> (AuthState, SqliteTurnStore, ToolExecutionContext) {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/gateway-rust/chat-sessions")
            .join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&root).unwrap();
        let database = db::open_database(&root.join("sessions.sqlite")).unwrap();
        db::migrate_database(&database).unwrap();
        database.execute("INSERT INTO sessions(id,user_id,created_at,last_active_at,status) VALUES('session','owner','2026-10-21','2026-10-21','active')",[]).unwrap();
        let auth = AuthState::new(database, "fixture".into()).unwrap();
        let store = SqliteTurnStore::new(auth.clone(), "owner".into(), "session".into()).unwrap();
        let context = ToolExecutionContext {
            user_id: "owner".into(),
            session_id: "session".into(),
            action_id: "turn".into(),
            project_root: root,
            origin: ExecutionOrigin::Agent,
            runtime_mode: RuntimeMode::Guarded,
            cancellation: ProcessCancellation::default(),
            on_output: None,
            on_nested_event: None,
        };
        (auth, store, context)
    }
    fn request<'a>(
        store: &'a SqliteTurnStore,
        context: &'a ToolExecutionContext,
        provider: &'a dyn TurnProvider,
    ) -> SessionTurn<'a> {
        SessionTurn {
            config: TurnConfig {
                spawn_host: None,
                initial_tool_names: None,
                model: "model".into(),
                tools: vec![],
                rounds: crate::runtime::chat_turn::TurnRounds::Bounded(2),
                max_tool_calls: 2,
                max_history_bytes: 16 * 1024,
                max_tool_result_bytes: 1024,
                timeout: Some(Duration::from_secs(10)),
            },
            provider,
            tools: &NoTools,
            store,
            context,
            user_content: "hello".into(),
            synthetic: None,
            sink: Arc::new(|_| Box::pin(async { Ok(()) })),
        }
    }
    #[tokio::test]
    async fn native_tool_excerpt_resolves_the_durable_active_and_replayed_attempt() {
        use crate::{
            providers::openai_stream::{OpenAiFunction, OpenAiToolCall},
            runtime::chat_turn::TurnTool,
            tools::{
                conversation::{ConversationScope, execute_mounted},
                request_context::{ToolExcerptReferences, fit_request_context_with_prior},
            },
        };
        use serde_json::json;
        use std::{borrow::Cow, sync::Mutex};

        struct CapturingModel {
            calls_tool: bool,
            requests: Mutex<Vec<Value>>,
        }
        impl TurnProvider for CapturingModel {
            fn uses_saved_history_checkpoints(&self) -> bool {
                true
            }
            fn input_token_budget(&self) -> usize {
                760
            }
            fn stream<'a>(
                &'a self,
                body: Value,
                _: &'a ProcessCancellation,
                _: EventSink,
            ) -> BoxFuture<'a, Result<ParsedStream, StreamFailure>> {
                let mut requests = self.requests.lock().unwrap();
                requests.push(body);
                if self.calls_tool && requests.len() == 1 {
                    return Box::pin(async {
                        Ok(ParsedStream {
                            finish_reason: Some("tool_calls".into()),
                            tool_calls: vec![OpenAiToolCall {
                                id: "original-call".into(),
                                kind: "function".into(),
                                function: OpenAiFunction {
                                    name: "fixture_read".into(),
                                    arguments: "{}".into(),
                                },
                            }],
                            ..ParsedStream::default()
                        })
                    });
                }
                Box::pin(async {
                    Ok(ParsedStream {
                        content_text: "done".into(),
                        finish_reason: Some("stop".into()),
                        ..ParsedStream::default()
                    })
                })
            }
        }
        struct EvidenceTool(String);
        impl TurnTools for EvidenceTool {
            fn execute<'a>(
                &'a self,
                name: &'a str,
                _: &'a Value,
                _: &'a ToolExecutionContext,
            ) -> BoxFuture<'a, Result<ToolResult, String>> {
                assert_eq!(name, "fixture.read");
                Box::pin(async { Ok(ToolResult::message(true, self.0.clone())) })
            }
        }

        let (auth, store, context) = fixture();
        let first = store.clone().with_turn();
        let manager = SessionTurnManager::new(NonZeroU16::new(1).unwrap());
        let provider = CapturingModel {
            calls_tool: true,
            requests: Mutex::default(),
        };
        let raw = EvidenceTool(format!("{}{}", "earlier detail ".repeat(440), "🔎 end"));
        let tool = |name: &str| TurnTool {
            compatibility_only: false,
            name: name.into(),
            description: String::new(),
            parameters: Cow::Owned(json!({"type":"object"})),
        };
        let mut turn = request(&first, &context, &provider);
        turn.config.max_history_bytes = 128 * 1024;
        turn.config.max_tool_result_bytes = 8 * 1024;
        turn.config.tools = vec![tool("fixture.read"), tool("chat.traces")];
        turn.tools = &raw;
        manager.run(turn).await.unwrap();

        let read_excerpt = |body: &Value| {
            let text = body["messages"]
                .as_array()
                .unwrap()
                .iter()
                .find(|message| message["tool_call_id"] == "original-call")
                .unwrap()["content"]
                .as_str()
                .unwrap();
            assert!(text.len() < raw.0.len());
            assert_eq!(text.matches("Read more with chat.traces ").count(), 1);
            let line = text
                .lines()
                .find(|line| {
                    line.starts_with("[Tool output shortened. Read more with chat.traces ")
                })
                .unwrap();
            serde_json::from_str::<Value>(
                line.strip_prefix("[Tool output shortened. Read more with chat.traces ")
                    .unwrap()
                    .strip_suffix(']')
                    .unwrap(),
            )
            .unwrap()
        };
        let active_body = provider.requests.lock().unwrap()[1].clone();
        let args = read_excerpt(&active_body);
        assert_eq!(args["chatId"], "session");
        assert_eq!(args["callId"], "original-call");
        assert!(
            args["messageId"]
                .as_str()
                .unwrap()
                .starts_with("rust-chat:session:")
        );

        let worker = auth.worker();
        let lookup = |owner: &str, scope: Option<&str>| {
            execute_mounted(
                &worker,
                "chat.traces".into(),
                args.clone(),
                owner.into(),
                match scope {
                    Some(chat) => ConversationScope::CurrentChat(chat.to_owned()),
                    None => ConversationScope::OwnerHistory { current_chat: None },
                },
            )
        };
        let recovered = lookup("owner", Some("session")).await.unwrap();
        assert_eq!(recovered.ok, true);
        assert_eq!(recovered.data.unwrap()["toolCall"]["message"], raw.0);
        let foreign = lookup("other-owner", None).await.unwrap();
        assert_eq!(foreign.ok, false);
        assert!(foreign.data.unwrap().get("toolCall").is_none());
        assert!(lookup("owner", Some("other-chat")).await.is_err());

        first
            .append_stream_terminal(json!({"type":"done"}))
            .await
            .unwrap();
        let replay = store.load_for_turn(128 * 1024).await.unwrap();
        let mut messages = active_body["messages"].as_array().unwrap().clone();
        assert!(fit_request_context_with_prior(
            &mut messages,
            &mut Vec::new(),
            0,
            None,
            235.0,
            Some(ToolExcerptReferences {
                chat: "session",
                sources: &replay.tool_sources
            }),
        ));
        assert_eq!(read_excerpt(&json!({"messages":messages})), args);

        let second = store.with_turn();
        let provider = CapturingModel {
            calls_tool: false,
            requests: Mutex::default(),
        };
        let mut next = request(&second, &context, &provider);
        next.user_content = "Continue the same work".into();
        next.config.max_history_bytes = 128 * 1024;
        next.config.tools = vec![tool("chat.traces")];
        manager.run(next).await.unwrap();
        assert_eq!(read_excerpt(&provider.requests.lock().unwrap()[0]), args);
        auth.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn prepared_turn_holds_admission_until_dropped_or_finished() {
        let (auth, store, context) = fixture();
        let manager = SessionTurnManager::new(NonZeroU16::new(1).unwrap());
        let provider = FinishProvider;
        let turn = request(&store, &context, &provider);
        let prepared = manager
            .prepare(&turn.config, &store, &context)
            .await
            .unwrap();
        assert!(matches!(
            manager.prepare(&turn.config, &store, &context).await,
            Err(SessionTurnError::SessionBusy)
        ));
        drop(prepared);
        let prepared = manager
            .prepare(&turn.config, &store, &context)
            .await
            .unwrap();
        manager.run_prepared(turn, prepared, None).await.unwrap();
        let prepared = manager
            .prepare(
                &request(&store, &context, &provider).config,
                &store,
                &context,
            )
            .await
            .unwrap();
        drop(prepared);
        auth.shutdown().await.unwrap();
    }
    #[tokio::test]
    async fn long_journal_admits_a_new_request_with_a_bounded_model_context() {
        let (auth, store, context) = fixture();
        for index in 0..24 {
            store
                .append(TurnEvent::User {
                    content: format!("{index} {}", "x".repeat(1024)),
                })
                .await
                .unwrap();
        }
        let manager = SessionTurnManager::new(NonZeroU16::new(1).unwrap());
        let turn = request(&store, &context, &FinishProvider);
        let prepared = manager
            .prepare(&turn.config, &store, &context)
            .await
            .unwrap();
        assert!(prepared.history_bytes < turn.config.max_history_bytes);
        assert_eq!(prepared.history_messages[0]["role"], "system");
        let last = prepared.history_messages.last().unwrap();
        assert!(last["content"].as_str().unwrap().starts_with("23 "));
        prepared
            .validate_user_content("hello", turn.config.max_history_bytes)
            .unwrap();
        manager.run_prepared(turn, prepared, None).await.unwrap();
        let all = store.load().await.unwrap();
        assert_eq!(all.len(), 26);
        assert!(matches!(&all[0], TurnEvent::User { content } if content.starts_with("0 ")));
        assert!(matches!(&all[25], TurnEvent::Assistant { content, .. } if content == "done"));
        auth.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn prepared_turn_rejects_oversized_history_and_releases_capacity() {
        let (auth, store, context) = fixture();
        store
            .append(TurnEvent::User {
                content: "x".repeat(2048),
            })
            .await
            .unwrap();
        let manager = SessionTurnManager::new(NonZeroU16::new(1).unwrap());
        let mut config = request(&store, &context, &FinishProvider).config;
        config.max_history_bytes = 1024;
        assert!(matches!(
            manager.prepare(&config, &store, &context).await,
            Err(SessionTurnError::Turn(TurnError::HistoryLimit))
        ));
        config.max_history_bytes = 4096;
        let prepared = manager.prepare(&config, &store, &context).await.unwrap();
        drop(prepared);
        auth.shutdown().await.unwrap();
    }
    #[tokio::test]
    async fn prepared_turn_checks_incoming_message_before_streaming() {
        let (auth, store, context) = fixture();
        let manager = SessionTurnManager::new(NonZeroU16::new(1).unwrap());
        let config = request(&store, &context, &FinishProvider).config;
        let prepared = manager.prepare(&config, &store, &context).await.unwrap();
        assert_eq!(
            prepared.validate_user_content(&"x".repeat(2048), 1024),
            Err(TurnError::HistoryLimit)
        );
        assert!(store.load().await.unwrap().is_empty());
        assert!(prepared.validate_user_content("hello", 1024).is_ok());
        drop(prepared);
        assert!(manager.prepare(&config, &store, &context).await.is_ok());
        auth.shutdown().await.unwrap();
    }
    #[tokio::test]
    async fn shared_manager_rejects_concurrent_same_session_and_releases_after_abort() {
        let (auth, store, context) = fixture();
        let manager = SessionTurnManager::new(NonZeroU16::new(2).unwrap());
        let provider = Arc::new(WaitingProvider {
            started: tokio::sync::Notify::new(),
        });
        let task = {
            let manager = manager.clone();
            let store = store.clone();
            let context = context.clone();
            let provider = provider.clone();
            tokio::spawn(async move { manager.run(request(&store, &context, &*provider)).await })
        };
        provider.started.notified().await;
        assert_eq!(
            manager
                .clone()
                .run(request(&store, &context, &FinishProvider))
                .await
                .unwrap_err(),
            SessionTurnError::SessionBusy
        );
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        assert_eq!(
            manager
                .run(request(&store, &context, &FinishProvider))
                .await
                .unwrap()
                .content,
            "done"
        );
        assert_eq!(store.load().await.unwrap().len(), 3);
        auth.shutdown().await.unwrap();
    }
    #[tokio::test]
    async fn mismatched_context_and_cancelled_turn_do_not_consume_capacity() {
        let (auth, store, context) = fixture();
        let manager = SessionTurnManager::new(NonZeroU16::new(1).unwrap());
        let mut bad = context.clone();
        bad.user_id = "other".into();
        assert_eq!(
            manager
                .run(request(&store, &bad, &FinishProvider))
                .await
                .unwrap_err(),
            SessionTurnError::ContextMismatch
        );
        let cancelled = context.clone();
        cancelled.cancellation.cancel();
        assert_eq!(
            manager
                .run(request(&store, &cancelled, &FinishProvider))
                .await
                .unwrap_err(),
            SessionTurnError::Turn(TurnError::Cancelled)
        );
        assert!(store.load().await.unwrap().is_empty());
        let mut fresh = context.clone();
        fresh.cancellation = ProcessCancellation::default();
        assert!(
            manager
                .run(request(&store, &fresh, &FinishProvider))
                .await
                .is_ok()
        );
        auth.shutdown().await.unwrap();
    }
    #[tokio::test]
    async fn abandoned_storage_result_is_observed_before_drain() {
        let (auth, store, _) = fixture();
        let manager = SessionTurnManager::new(NonZeroU16::new(1).unwrap());
        let leased = LeasedStore {
            store: Arc::new(store),
            lease: Arc::new(manager.acquire("session").unwrap()),
            serial: Arc::new(tokio::sync::Mutex::new(())),
            failed: Arc::new(AtomicBool::new(false)),
        };
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = tokio::sync::oneshot::channel();
        let mut operation = Box::pin(leased.supervised(async move {
            let _ = started_tx.send(());
            let _ = release_rx.await;
            Err::<(), _>("late failure".to_owned())
        }));
        tokio::select! {
            _ = started_rx => {},
            _ = &mut operation => panic!("operation finished before release"),
        }
        drop(operation);
        assert!(
            tokio::time::timeout(Duration::from_millis(20), leased.serial.lock())
                .await
                .is_err()
        );
        assert!(matches!(
            manager.acquire("session"),
            Err(SessionTurnError::SessionBusy)
        ));
        release_tx.send(()).unwrap();
        let _drained = leased.serial.lock().await;
        assert!(leased.failed.load(Ordering::Acquire));
        drop(_drained);
        drop(leased);
        assert!(manager.acquire("session").is_ok());
        auth.shutdown().await.unwrap();
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn timed_out_started_append_retains_session_and_capacity() {
        let (auth, store, _) = fixture();
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        auth.worker()
            .run_mut(move |db| {
                let mut started = Some(started_tx);
                db.progress_handler(
                    1,
                    Some(move || {
                        if let Some(started) = started.take() {
                            let _ = started.send(());
                            let _ = release_rx.recv();
                        }
                        false
                    }),
                )?;
                Ok(())
            })
            .await
            .unwrap();
        let manager = SessionTurnManager::new(NonZeroU16::new(1).unwrap());
        let leased = LeasedStore {
            store: Arc::new(store.clone()),
            lease: Arc::new(manager.acquire("session").unwrap()),
            serial: Arc::new(tokio::sync::Mutex::new(())),
            failed: Arc::new(AtomicBool::new(false)),
        };
        let task = tokio::spawn(async move {
            tokio::time::timeout(
                Duration::from_millis(100),
                leased.append(TurnEvent::User {
                    content: "late".into(),
                }),
            )
            .await
        });
        started_rx.await.unwrap();
        assert!(task.await.unwrap().is_err());
        assert!(matches!(
            manager.acquire("session"),
            Err(SessionTurnError::SessionBusy)
        ));
        assert!(matches!(
            manager.acquire("other"),
            Err(SessionTurnError::Capacity)
        ));
        release_tx.send(()).unwrap();
        // A subsequent worker request establishes that the started write completed.
        auth.worker()
            .run_mut(|db| {
                db.progress_handler(0, None::<fn() -> bool>)?;
                Ok(())
            })
            .await
            .unwrap();
        assert_eq!(store.load().await.unwrap().len(), 1);
        // The database reply can precede the supervisor releasing its lease.
        tokio::time::timeout(Duration::from_secs(5), manager.wait_drained())
            .await
            .expect("supervised write did not release its session");
        assert!(manager.acquire("session").is_ok());
        auth.shutdown().await.unwrap();
    }
    #[test]
    fn capacity_and_session_admission_are_bounded_and_release_on_drop() {
        let manager = SessionTurnManager::new(NonZeroU16::new(1).unwrap());
        let lease = manager.acquire("one").unwrap();
        assert!(matches!(
            manager.acquire("one"),
            Err(SessionTurnError::SessionBusy)
        ));
        assert!(matches!(
            manager.acquire("two"),
            Err(SessionTurnError::Capacity)
        ));
        drop(lease);
        assert!(manager.acquire("two").is_ok());
    }
    #[derive(Clone)]
    struct FocusedThreadStore {
        owner: String,
        session: String,
        thread: String,
        load_error: bool,
        authority_error: bool,
    }
    impl TurnPersistence for FocusedThreadStore {
        fn check_capacity(
            &self,
            _: usize,
            _: usize,
            _: usize,
        ) -> BoxFuture<'_, Result<(), String>> {
            Box::pin(async { Ok(()) })
        }
        fn append(&self, _: TurnEvent) -> BoxFuture<'_, Result<(), String>> {
            Box::pin(async { Ok(()) })
        }
        fn check_authority(&self) -> BoxFuture<'_, Result<(), String>> {
            Box::pin(async move {
                if self.authority_error {
                    Err("revoked".into())
                } else {
                    Ok(())
                }
            })
        }
    }
    impl SessionTurnStore for FocusedThreadStore {
        fn identity(&self) -> (&str, &str) {
            (&self.owner, &self.session)
        }
        fn admission_key(&self) -> TurnStoreKey {
            TurnStoreKey::Thread(self.thread.clone())
        }
        fn owned_handle(&self) -> Arc<dyn SessionTurnStore> {
            Arc::new(self.clone())
        }
        fn load(&self) -> BoxFuture<'_, Result<Vec<TurnEvent>, String>> {
            Box::pin(async move {
                if self.load_error {
                    Err("fixture load failed".into())
                } else {
                    Ok(vec![])
                }
            })
        }
    }

    #[tokio::test]
    async fn focused_store_domains_exclude_same_history_and_share_capacity() {
        let (auth, chat, context) = fixture();
        let manager = SessionTurnManager::new(NonZeroU16::new(2).unwrap());
        let thread = FocusedThreadStore {
            owner: "owner".into(),
            session: "session".into(),
            thread: "session".into(),
            load_error: false,
            authority_error: false,
        };
        let chat_lease = manager.acquire_key(chat.admission_key()).unwrap();
        let thread_lease = manager.acquire_key(thread.admission_key()).unwrap();
        let mut replacement = thread.clone();
        replacement.session = "replacement".into();
        assert!(matches!(
            manager.acquire_key(replacement.admission_key()),
            Err(SessionTurnError::SessionBusy)
        ));
        assert!(matches!(
            manager.acquire_key(TurnStoreKey::Thread("other".into())),
            Err(SessionTurnError::Capacity)
        ));
        drop(thread_lease);
        drop(chat_lease);
        let mut req = request(&chat, &context, &FinishProvider);
        req.store = &thread;
        assert!(manager.run(req).await.is_ok());
        auth.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn focused_store_context_and_load_failure_are_enforced() {
        let (auth, chat, context) = fixture();
        let manager = SessionTurnManager::new(NonZeroU16::new(1).unwrap());
        let mut thread = FocusedThreadStore {
            owner: "other".into(),
            session: "session".into(),
            thread: "thread".into(),
            load_error: true,
            authority_error: false,
        };
        let mut req = request(&chat, &context, &FinishProvider);
        req.store = &thread;
        assert!(matches!(
            manager.run(req).await,
            Err(SessionTurnError::ContextMismatch)
        ));
        thread.owner = "owner".into();
        let mut req = request(&chat, &context, &FinishProvider);
        req.store = &thread;
        assert!(matches!(
            manager.run(req).await,
            Err(SessionTurnError::Storage(_))
        ));
        assert!(manager.acquire_key(thread.admission_key()).is_ok());
        auth.shutdown().await.unwrap();
    }
    #[tokio::test]
    async fn focused_store_authority_override_is_supervised() {
        let manager = SessionTurnManager::new(NonZeroU16::new(1).unwrap());
        let thread = FocusedThreadStore {
            owner: "owner".into(),
            session: "session".into(),
            thread: "thread".into(),
            load_error: false,
            authority_error: true,
        };
        let leased = LeasedStore {
            store: Arc::new(thread),
            lease: Arc::new(
                manager
                    .acquire_key(TurnStoreKey::Thread("thread".into()))
                    .unwrap(),
            ),
            serial: Arc::new(tokio::sync::Mutex::new(())),
            failed: Arc::new(AtomicBool::new(false)),
        };
        assert_eq!(leased.check_authority().await.unwrap_err(), "revoked");
        assert!(leased.failed.load(Ordering::Acquire));
    }
}
