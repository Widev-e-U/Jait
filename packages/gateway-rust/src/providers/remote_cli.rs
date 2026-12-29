//! Remote CLI execution adapter. The control-plane peer owns node authentication,
//! bounded requests, wire framing and subscription multiplexing; this adapter owns
//! provider sessions and streamed turn completion. No network is opened implicitly.
use super::{codex_event_mapper::map_codex_notification, provider_auth::DEVICE_PROVIDER_AUTH};
use crate::ws::WsHub;
use crate::{
    identifiers::uuidv7,
    text::js_trim,
    time::{Clock, default_clock, iso},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap},
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::oneshot;

pub(crate) const START_SESSION_TIMEOUT: Duration = Duration::from_secs(90);
pub(crate) const STOP_SESSION_TIMEOUT: Duration = Duration::from_secs(15);
const TURN_COMPLETION_TIMEOUT: Duration = Duration::from_secs(30 * 60);
const TURN_REQUEST_TIMEOUT: Duration = Duration::from_secs(30 * 60 + 30);

pub type OperationFuture<'a> = Pin<Box<dyn Future<Output = Result<Value, String>> + Send + 'a>>;
pub type RemoteEventHandler = Arc<dyn Fn(&str, Value) + Send + Sync>;
pub type Unsubscribe = Box<dyn FnOnce() + Send + Sync>;

/// Implementations must preserve authenticated-node routing, the node's `agent`
/// capability grant for execution operations, and enforce any supplied timeout,
/// including cancellation of an abandoned request future.
pub trait RemoteProviderTransport: Send + Sync {
    fn providers(&self, node_id: &str) -> Option<Vec<String>>;
    fn operation<'a>(
        &'a self,
        node_id: &'a str,
        operation: &'a str,
        params: Value,
        timeout: Option<Duration>,
    ) -> OperationFuture<'a>;
    /// One listener per adapter, multiplexed with other users of the same peer.
    fn subscribe(&self, handler: RemoteEventHandler) -> Unsubscribe;
}

pub struct HubRemoteProviderTransport {
    hub: Arc<WsHub>,
    owner: String,
    node_id: String,
    snapshot: Value,
    dispatch_check: Arc<Mutex<crate::ws::ProviderDispatchCheck>>,
    turn_authority: Option<crate::ws::ProviderDispatchCheck>,
}

impl HubRemoteProviderTransport {
    pub(crate) fn with_turn_authority(mut self, check: crate::ws::ProviderDispatchCheck) -> Self {
        self.turn_authority = Some(check);
        self
    }

    pub fn new(
        hub: Arc<WsHub>,
        directory: Arc<dyn crate::routes::providers::ProviderDirectory>,
        owner: String,
        node_id: String,
        account_id: String,
        snapshot: Value,
    ) -> Self {
        let check = Self::account_check(
            directory.clone(),
            owner.clone(),
            account_id.clone(),
            snapshot.clone(),
        );
        Self {
            hub,
            owner,
            node_id,
            snapshot,
            dispatch_check: Arc::new(Mutex::new(check)),
            turn_authority: None,
        }
    }

    fn account_check(
        directory: Arc<dyn crate::routes::providers::ProviderDirectory>,
        owner: String,
        account_id: String,
        snapshot: Value,
    ) -> crate::ws::ProviderDispatchCheck {
        Arc::new(move || {
            let directory = directory.clone();
            let owner = owner.clone();
            let account_id = account_id.clone();
            let snapshot = snapshot.clone();
            Box::pin(async move {
                let Some(fresh) = directory.get_account(&account_id, &owner).await else {
                    return false;
                };
                ["id", "userId", "nodeId", "providerType"]
                    .iter()
                    .all(|key| fresh.get(*key) == snapshot.get(*key))
            })
        })
    }
}

impl RemoteProviderTransport for HubRemoteProviderTransport {
    fn providers(&self, node_id: &str) -> Option<Vec<String>> {
        (node_id == self.node_id).then(|| {
            vec![
                self.snapshot["providerType"]
                    .as_str()
                    .unwrap_or("codex")
                    .to_owned(),
            ]
        })
    }

    fn operation<'a>(
        &'a self,
        node_id: &'a str,
        operation: &'a str,
        params: Value,
        timeout: Option<Duration>,
    ) -> OperationFuture<'a> {
        let hub = self.hub.clone();
        let owner = self.owner.clone();
        let node = self.node_id.clone();
        let expected_node = node.clone();
        let dispatch_check = self.dispatch_check.clone();
        let turn_authority = self.turn_authority.clone();
        let op = operation.to_owned();
        Box::pin(async move {
            if node_id != expected_node {
                return Err("Remote node mismatch".into());
            }
            let session_id = params
                .get("sessionId")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let mut body = params;
            if let Some(object) = body.as_object_mut() {
                object.remove("op");
            }
            let check = dispatch_check
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clone();
            // A rename can invalidate the title turn while the temporary
            // session still needs cleanup on the original authorized socket.
            let turn_check: crate::ws::ProviderDispatchCheck = match turn_authority {
                Some(authority) => {
                    let check = check.clone();
                    Arc::new(move || {
                        let (authority, check) = (authority.clone(), check.clone());
                        Box::pin(async move { authority().await && check().await })
                    })
                }
                None => check.clone(),
            };
            let failed = |error: crate::ws::FilesystemRequestError| {
                format!("Remote provider request failed: {error:?}")
            };
            let request = async {
                match op.as_str() {
                    "start-session" => {
                        let on_socket = hub
                            .request_bound_provider_start(
                                &owner,
                                &node,
                                &session_id,
                                body,
                                turn_check,
                            )
                            .await
                            .map_err(failed)?;
                        *dispatch_check
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner()) =
                            WsHub::check_provider_socket(check, on_socket);
                        Ok(json!({"ok": true}))
                    }
                    "send-turn" => hub
                        .request_bound_provider_turn(&owner, &node, &session_id, body, turn_check)
                        .await
                        .map_err(failed),
                    "stop-session" => hub
                        .request_bound_provider_stop(&owner, &node, &session_id, check)
                        .await
                        .map_err(failed),
                    other => Err(format!("Unsupported remote provider operation: {other}")),
                }
            };
            match timeout {
                Some(timeout) => tokio::time::timeout(timeout, request)
                    .await
                    .map_err(|_| "Remote operation timed out".to_string())?,
                None => request.await,
            }
        })
    }

    fn subscribe(&self, handler: RemoteEventHandler) -> Unsubscribe {
        let guard = self.hub.register_provider_event_listener(
            &self.owner,
            &self.node_id,
            Arc::new(move |session, event| handler(session, event.clone())),
        );
        Box::new(move || drop(guard))
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StartSessionOptions {
    pub thread_id: String,
    pub working_directory: String,
    pub mode: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<HashMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcp_servers: Option<Vec<Value>>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteSession {
    pub id: String,
    pub provider_id: String,
    pub thread_id: String,
    pub status: String,
    pub runtime_mode: String,
    pub started_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider_thread_id: Option<String>,
}

struct State {
    sessions: HashMap<String, RemoteSession>,
    listeners: BTreeMap<u64, Arc<dyn Fn(Value) + Send + Sync>>,
    completions: HashMap<u64, (String, oneshot::Sender<()>)>,
    next_id: u64,
    subscription: Option<Unsubscribe>,
}
impl State {
    fn next_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }
}

struct TemporarySessionCleanup {
    provider: RemoteCliProvider,
    session_id: String,
    unsubscribe: Option<Unsubscribe>,
    runtime: tokio::runtime::Handle,
}
impl TemporarySessionCleanup {
    fn new(
        provider: &RemoteCliProvider,
        session_id: String,
        handler: impl Fn(Value) + Send + Sync + 'static,
    ) -> Self {
        let subscribed_session = session_id.clone();
        let unsubscribe = provider.on_event(Arc::new(move |event| {
            if event["sessionId"].as_str() == Some(subscribed_session.as_str()) {
                handler(event);
            }
        }));
        Self {
            provider: provider.clone(),
            session_id,
            unsubscribe: Some(unsubscribe),
            runtime: tokio::runtime::Handle::current(),
        }
    }

    async fn stop(mut self) -> Result<(), String> {
        self.spawn_stop().await.map_err(|error| error.to_string())?
    }

    fn spawn_stop(&mut self) -> tokio::task::JoinHandle<Result<(), String>> {
        if let Some(unsubscribe) = self.unsubscribe.take() {
            unsubscribe();
        }
        let provider = self.provider.clone();
        let id = self.session_id.clone();
        self.runtime
            .spawn(async move { provider.stop_session(&id).await })
    }
}
#[derive(Default)]
struct GenerationTurnText {
    tokens: String,
    messages: String,
    completion: String,
    error: Option<String>,
}
impl GenerationTurnText {
    fn collect(&mut self, event: &Value) {
        match event["type"].as_str() {
            Some("token") => self
                .tokens
                .push_str(event["content"].as_str().unwrap_or("")),
            Some("text.delta" | "content.delta" | "message.delta" | "turn.delta" | "text") => {
                let delta = event["delta"].as_str().or_else(|| event["text"].as_str());
                self.tokens.push_str(delta.unwrap_or(""));
            }
            Some("message") if event["role"] == "assistant" => {
                self.messages
                    .push_str(event["content"].as_str().unwrap_or(""));
            }
            Some("turn.completed" | "session.completed") if self.completion.is_empty() => {
                self.completion = event["content"]
                    .as_str()
                    .or_else(|| event["text"].as_str())
                    .unwrap_or("")
                    .into();
            }
            Some("session.error") => {
                self.error.get_or_insert_with(|| {
                    nonempty(event.get("error"))
                        .unwrap_or("Remote generation session failed")
                        .into()
                });
            }
            _ => {}
        }
    }

    fn text(&self) -> &str {
        if !self.tokens.is_empty() {
            &self.tokens
        } else if !self.messages.is_empty() {
            &self.messages
        } else {
            &self.completion
        }
    }
}
#[derive(Clone)]
pub struct RemoteCliProvider {
    pub id: String,
    pub provider_type: String,
    node_id: String,
    transport: Arc<dyn RemoteProviderTransport>,
    state: Arc<Mutex<State>>,
    info: Arc<Mutex<Value>>,
    clock: Clock,
}
/// Registry view of a remote provider scoped to its authenticated owner.
pub struct OwnedRemoteProvider {
    provider: RemoteCliProvider,
    owner: String,
}
impl OwnedRemoteProvider {
    pub fn new(provider: RemoteCliProvider, owner: String) -> Result<Self, String> {
        if owner.trim().is_empty() {
            return Err("Remote provider owner is required".into());
        }
        Ok(Self { provider, owner })
    }
}
impl super::registry::ProviderAdapter for OwnedRemoteProvider {
    fn id(&self) -> &str {
        &self.provider.id
    }
    fn owner_user_id(&self) -> Option<&str> {
        Some(&self.owner)
    }
    fn execution_node_id(&self) -> Option<&str> {
        Some(&self.provider.node_id)
    }
    fn info(&self) -> Value {
        self.provider.info()
    }
    fn check_availability(&self) -> futures_util::future::BoxFuture<'static, Result<(), String>> {
        let provider = self.provider.clone();
        Box::pin(async move {
            if provider.check_availability() {
                Ok(())
            } else {
                Err(provider.info()["unavailableReason"]
                    .as_str()
                    .unwrap_or("unknown reason")
                    .to_string())
            }
        })
    }
    fn preflight_list_models(
        &self,
    ) -> Option<futures_util::future::BoxFuture<'static, Result<(), String>>> {
        let provider = self.provider.clone();
        Some(Box::pin(
            async move { provider.list_models().await.map(|_| ()) },
        ))
    }
    fn title_turn(
        &self,
        prompt: String,
        cwd: String,
        model: Option<String>,
    ) -> Option<futures_util::future::BoxFuture<'static, Result<String, String>>> {
        let provider = self.provider.clone();
        Some(Box::pin(async move {
            provider.title_turn(&prompt, &cwd, model).await
        }))
    }
}

impl RemoteCliProvider {
    pub async fn title_turn(
        &self,
        prompt: &str,
        cwd: &str,
        model: Option<String>,
    ) -> Result<String, String> {
        if cwd.trim().is_empty() {
            return Err("Title session working directory is required".into());
        }
        let session = self
            .start_session(StartSessionOptions {
                thread_id: format!("title-{}", uuidv7()),
                working_directory: cwd.to_string(),
                mode: "supervised".into(),
                model,
                reasoning_effort: None,
                env: None,
                mcp_servers: Some(Vec::new()),
            })
            .await?;
        let output = Arc::new(Mutex::new(GenerationTurnText::default()));
        let captured = Arc::clone(&output);
        let cleanup = TemporarySessionCleanup::new(self, session.id, move |event| {
            captured.lock().unwrap().collect(&event);
        });
        let body = format!(
            "{}\n\n{}",
            crate::services::thread_title::THREAD_TITLE_PROMPT,
            prompt
        );
        let turn = tokio::time::timeout(
            crate::services::thread_title::TITLE_TURN_TIMEOUT,
            self.send_turn(&cleanup.session_id, &body, None),
        )
        .await;
        let stopped = cleanup.stop().await;
        turn.map_err(|_| "Title turn timed out".to_string())??;
        if let Err(error) = stopped {
            return Err(format!("Failed to stop title session: {error}"));
        }
        let mut output = output.lock().unwrap();
        if let Some(error) = output.error.take() {
            return Err(error);
        }
        let text = output.text();
        if text.trim().is_empty() {
            return Err("Title turn produced no text".into());
        }
        Ok(text.to_owned())
    }
    pub(crate) async fn generation_turn(
        &self,
        options: StartSessionOptions,
        prompt: &str,
        timeout: Duration,
    ) -> Result<String, String> {
        let session = self.start_session(options).await?;
        let output = Arc::new(Mutex::new(GenerationTurnText::default()));
        let captured = Arc::clone(&output);
        let cleanup = TemporarySessionCleanup::new(self, session.id, move |event| {
            captured.lock().unwrap().collect(&event);
        });
        let turn =
            tokio::time::timeout(timeout, self.send_turn(&cleanup.session_id, prompt, None)).await;
        let stopped = cleanup.stop().await;
        let mut output = output.lock().unwrap();
        if let Some(error) = output.error.take() {
            return Err(error);
        }
        turn.map_err(|_| "Generation turn timed out".to_string())??;
        stopped.map_err(|error| format!("Failed to stop generation session: {error}"))?;
        let text = output.text();
        if text.trim().is_empty() {
            return Err("Generation turn produced no text".into());
        }
        Ok(text.to_owned())
    }
    pub fn new(
        transport: Arc<dyn RemoteProviderTransport>,
        node_id: String,
        id: String,
        provider_type: Option<String>,
    ) -> Self {
        let provider_type = provider_type.unwrap_or_else(|| id.clone());
        let info = json!({"id":id,"providerType":provider_type,"name":format!("Remote {id}"),"description":format!("{id} running on remote device {node_id}"),"available":true,"modes":["full-access","supervised"],"auth":DEVICE_PROVIDER_AUTH});
        Self {
            id,
            provider_type,
            node_id,
            transport,
            info: Arc::new(Mutex::new(info)),
            state: Arc::new(Mutex::new(State {
                sessions: HashMap::new(),
                listeners: BTreeMap::new(),
                completions: HashMap::new(),
                next_id: 0,
                subscription: None,
            })),
            clock: default_clock(),
        }
    }
    pub fn with_clock(mut self, clock: Clock) -> Self {
        self.clock = clock;
        self
    }
    pub fn info(&self) -> Value {
        self.info.lock().unwrap().clone()
    }
    pub fn session(&self, id: &str) -> Option<RemoteSession> {
        self.state.lock().unwrap().sessions.get(id).cloned()
    }
    pub fn check_availability(&self) -> bool {
        let mut info = self.info.lock().unwrap();
        let Some(providers) = self.transport.providers(&self.node_id) else {
            info["available"] = json!(false);
            info["unavailableReason"] = json!(format!("Device {} is not connected", self.node_id));
            return false;
        };
        let available = providers.contains(&self.provider_type);
        info["available"] = json!(available);
        if !available {
            info["unavailableReason"] = json!(format!(
                "Provider {} not available on device {}",
                self.provider_type, self.node_id
            ));
        }
        available
    }
    fn auth_params(&self) -> Value {
        json!({"providerId":self.id,"providerType":self.provider_type})
    }
    pub async fn auth_status(&self) -> Result<Value, String> {
        self.transport
            .operation(
                &self.node_id,
                "auth-status",
                self.auth_params(),
                Some(Duration::from_secs(60)),
            )
            .await
    }
    pub async fn start_login(&self) -> Result<Value, String> {
        self.transport
            .operation(
                &self.node_id,
                "start-login",
                self.auth_params(),
                Some(Duration::from_secs(90)),
            )
            .await
    }
    pub async fn logout(&self) -> Result<Value, String> {
        self.transport
            .operation(
                &self.node_id,
                "logout",
                self.auth_params(),
                Some(Duration::from_secs(90)),
            )
            .await
    }
    /// The reference's fire-and-forget login input is awaited here so callers can
    /// retain transport errors rather than create unobserved task failures.
    pub async fn send_login_input(&self, input: &str) -> Result<Value, String> {
        let mut params = self.auth_params();
        params["input"] = json!(input);
        self.transport
            .operation(
                &self.node_id,
                "login-input",
                params,
                Some(Duration::from_secs(60)),
            )
            .await
    }
    pub async fn list_models(&self) -> Result<Value, String> {
        let result = self
            .transport
            .operation(
                &self.node_id,
                "list-models",
                self.auth_params(),
                Some(Duration::from_secs(90)),
            )
            .await?;
        if self.provider_type == "codex" {
            Ok(normalize_codex_models(&result))
        } else {
            Ok(if result.is_array() { result } else { json!([]) })
        }
    }
    pub fn on_event(&self, handler: Arc<dyn Fn(Value) + Send + Sync>) -> Unsubscribe {
        let mut state = self.state.lock().unwrap();
        let id = state.next_id();
        state.listeners.insert(id, handler);
        let weak = Arc::downgrade(&self.state);
        Box::new(move || {
            if let Some(state) = weak.upgrade() {
                state.lock().unwrap().listeners.remove(&id);
            }
        })
    }
    fn ensure_subscription(&self) {
        {
            let mut state = self.state.lock().unwrap();
            if state.subscription.is_some() {
                return;
            }
            // Reserve registration before calling the peer, which may deliver
            // buffered notifications synchronously. Never call peer code while
            // holding the session lock.
            state.subscription = Some(Box::new(|| {}));
        }
        let weak = Arc::downgrade(&self.state);
        let unsubscribe = self.transport.subscribe(Arc::new(move |session, event| {
            if let Some(state) = weak.upgrade() {
                handle_remote_event(&state, session, event);
            }
        }));
        let unused = {
            let mut state = self.state.lock().unwrap();
            if state.sessions.is_empty() {
                Some(unsubscribe)
            } else {
                state.subscription = Some(unsubscribe);
                None
            }
        };
        if let Some(unsubscribe) = unused {
            unsubscribe();
        }
    }
    pub async fn start_session(
        &self,
        options: StartSessionOptions,
    ) -> Result<RemoteSession, String> {
        let id = uuidv7();
        let session = RemoteSession {
            id: id.clone(),
            provider_id: self.id.clone(),
            thread_id: options.thread_id.clone(),
            status: "starting".into(),
            runtime_mode: options.mode.clone(),
            started_at: iso((self.clock)())?,
            completed_at: None,
            error: None,
            provider_thread_id: None,
        };
        self.state
            .lock()
            .unwrap()
            .sessions
            .insert(id.clone(), session.clone());
        let mut cleanup = StartCleanup {
            state: Arc::downgrade(&self.state),
            session: Some(id.clone()),
        };
        self.ensure_subscription();
        let mut params = serde_json::to_value(options).map_err(|e| e.to_string())?;
        params.as_object_mut().unwrap().remove("threadId");
        params["sessionId"] = json!(id);
        params["providerId"] = json!(self.id);
        params["providerType"] = json!(self.provider_type);
        match self
            .transport
            .operation(
                &self.node_id,
                "start-session",
                params,
                Some(START_SESSION_TIMEOUT),
            )
            .await
        {
            Ok(result) => {
                let mut session = session;
                session.status = "running".into();
                // Reference emits session.started before storing the remote ID.
                if let Some(stored) = self.state.lock().unwrap().sessions.get_mut(&id) {
                    *stored = session.clone();
                }
                emit(
                    &self.state,
                    json!({"type":"session.started","sessionId":id}),
                );
                session.provider_thread_id = result
                    .get("providerThreadId")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                if let Some(stored) = self.state.lock().unwrap().sessions.get_mut(&id) {
                    *stored = session.clone();
                }
                cleanup.session = None;
                Ok(session)
            }
            Err(error) => {
                remove_session(&self.state, &id);
                emit(
                    &self.state,
                    json!({"type":"session.error","sessionId":id,"error":error}),
                );
                Err(error)
            }
        }
    }
    pub async fn send_turn(
        &self,
        session_id: &str,
        message: &str,
        attachments: Option<Vec<Value>>,
    ) -> Result<(), String> {
        let session = self
            .session(session_id)
            .ok_or_else(|| format!("Session {session_id} not found"))?;
        let (send, receive) = oneshot::channel();
        let key = {
            let mut state = self.state.lock().unwrap();
            let key = state.next_id();
            state.completions.insert(key, (session_id.into(), send));
            key
        };
        let _cleanup = CompletionCleanup {
            state: Arc::downgrade(&self.state),
            key,
        };
        let mut params = json!({"sessionId":session_id,"message":message,"providerThreadId":session.provider_thread_id.unwrap_or_else(||session_id.to_owned())});
        if let Some(attachments) = attachments.filter(|a| !a.is_empty()) {
            params["attachments"] = json!(attachments);
        }
        // A provider can stream its final event before the transport acknowledges
        // the request. Start both deadlines now and drop both futures on cancellation.
        let completion = tokio::time::timeout(TURN_COMPLETION_TIMEOUT, receive);
        let request = async {
            let result = self
                .transport
                .operation(
                    &self.node_id,
                    "send-turn",
                    params,
                    Some(TURN_REQUEST_TIMEOUT),
                )
                .await?;
            if result.get("completed").is_some_and(truthy) {
                emit_if_pending(
                    &self.state,
                    json!({"type":"turn.completed","sessionId":session_id}),
                    Some(key),
                );
            }
            Ok::<_, String>(())
        };
        let wait_for_event = async {
            if completion.await.is_err() {
                emit_if_pending(
                    &self.state,
                    json!({
                        "type":"session.error",
                        "sessionId":session_id,
                        "error":format!("Remote {} turn timed out waiting for completion", self.id)
                    }),
                    Some(key),
                );
            }
            Ok(())
        };
        tokio::try_join!(request, wait_for_event)?;
        Ok(())
    }
    pub async fn stop_session(&self, id: &str) -> Result<(), String> {
        let result = self
            .transport
            .operation(
                &self.node_id,
                "stop-session",
                json!({"sessionId":id}),
                Some(STOP_SESSION_TIMEOUT),
            )
            .await?;
        if result.get("stopped") == Some(&Value::Bool(false)) {
            return Err(format!(
                "Remote session {id} is no longer tracked on device {}",
                self.node_id
            ));
        }
        remove_session(&self.state, id);
        Ok(())
    }
    pub async fn interrupt_turn(&self, id: &str) -> Result<(), String> {
        self.stop_session(id).await
    }
    /// Remote approvals are deliberately unsupported by the reference adapter.
    /// This does not grant approval; the execution peer retains its consent path.
    pub async fn respond_to_approval(&self, _session: &str, _request: &str, _approved: bool) {}
}
struct StartCleanup {
    state: std::sync::Weak<Mutex<State>>,
    session: Option<String>,
}
impl Drop for StartCleanup {
    fn drop(&mut self) {
        if let Some(id) = &self.session
            && let Some(state) = self.state.upgrade()
        {
            remove_session(&state, id);
        }
    }
}
struct CompletionCleanup {
    state: std::sync::Weak<Mutex<State>>,
    key: u64,
}
impl Drop for CompletionCleanup {
    fn drop(&mut self) {
        if let Some(state) = self.state.upgrade() {
            state.lock().unwrap().completions.remove(&self.key);
        }
    }
}
impl Drop for State {
    fn drop(&mut self) {
        if let Some(unsubscribe) = self.subscription.take() {
            unsubscribe();
        }
    }
}

fn emit(state: &Arc<Mutex<State>>, event: Value) {
    emit_if_pending(state, event, None);
}

fn emit_if_pending(state: &Arc<Mutex<State>>, event: Value, turn: Option<u64>) {
    let (listeners, completed) = {
        let mut state = state.lock().unwrap();
        // Claim the waiter under the same lock as streamed completions. A late
        // response must never settle a subsequent turn on the same session.
        if turn.is_some_and(|key| !state.completions.contains_key(&key)) {
            return;
        }
        let completed = if matches!(
            event["type"].as_str(),
            Some("turn.completed" | "session.completed" | "session.error")
        ) {
            let session = event["sessionId"].as_str().unwrap_or("");
            let keys = state
                .completions
                .iter()
                .filter(|(_, (id, _))| id == session)
                .map(|(k, _)| *k)
                .collect::<Vec<_>>();
            keys.into_iter()
                .filter_map(|key| state.completions.remove(&key).map(|(_, sender)| sender))
                .collect::<Vec<_>>()
        } else {
            vec![]
        };
        (
            state.listeners.values().cloned().collect::<Vec<_>>(),
            completed,
        )
    };
    for listener in listeners {
        listener(event.clone());
    }
    for done in completed {
        let _ = done.send(());
    }
}
fn remove_session(state: &Arc<Mutex<State>>, id: &str) {
    let unsubscribe = {
        let mut state = state.lock().unwrap();
        state.sessions.remove(id);
        if state.sessions.is_empty() {
            state.subscription.take()
        } else {
            None
        }
    };
    if let Some(unsubscribe) = unsubscribe {
        unsubscribe();
    }
}
fn nonempty(value: Option<&Value>) -> Option<&str> {
    value
        .and_then(Value::as_str)
        .filter(|s| !js_trim(s).is_empty())
}
fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(v) => *v,
        Value::Number(v) => v.as_f64().is_some_and(|n| n != 0.0),
        Value::String(v) => !v.is_empty(),
        _ => true,
    }
}
fn handle_remote_event(state: &Arc<Mutex<State>>, id: &str, event: Value) {
    if !state.lock().unwrap().sessions.contains_key(id) {
        return;
    }
    for_each_remote_event(id, event, |normalized, terminal| {
        emit(state, normalized);
        if terminal {
            remove_session(state, id);
        }
    });
}

/// Decode both desktop runner envelopes and provider notifications. The second
/// callback argument follows the adapter's subscription cleanup contract.
pub(crate) fn for_each_remote_event(
    id: &str,
    mut event: Value,
    mut receive: impl FnMut(Value, bool),
) {
    // Iterative unwrapping prevents a nested provider.line from exhausting the
    // native stack; input/output byte limits remain the transport's responsibility.
    loop {
        let kind = nonempty(event.get("type"));
        if kind == Some("provider.line") {
            let Some(line) = nonempty(event.get("line")) else {
                return;
            };
            let Ok(decoded) = serde_json::from_str(line) else {
                return;
            };
            event = decoded;
            continue;
        }
        let normalized = match kind {
            Some("provider.turn-started") => Some(json!({"type":"turn.started","sessionId":id})),
            Some("provider.turn-completed") => {
                Some(json!({"type":"turn.completed","sessionId":id}))
            }
            Some("provider.error") => Some(
                json!({"type":"session.error","sessionId":id,"error":nonempty(event.get("message")).unwrap_or("Remote provider turn failed")}),
            ),
            Some("provider.stopped") => Some(json!({"type":"session.completed","sessionId":id})),
            _ => None,
        };
        if let Some(event) = normalized {
            let terminal = matches!(
                event["type"].as_str(),
                Some("session.completed" | "session.error")
            );
            receive(event, terminal);
            return;
        }
        if event.get("type").is_some_and(Value::is_string)
            && event
                .get("sessionId")
                .and_then(Value::as_str)
                .is_none_or(|session| session == id)
        {
            event["sessionId"] = json!(id);
            let terminal = matches!(
                event["type"].as_str(),
                Some("session.completed" | "session.error")
            );
            receive(event, terminal);
            return;
        }
        let Some(method) = event.get("method").and_then(Value::as_str) else {
            return;
        };
        let params = event.get("params").cloned().unwrap_or_else(|| json!({}));
        for mapped in map_codex_notification(method, &params, id) {
            let event = serde_json::to_value(mapped).expect("provider event serializes");
            let terminal = event["type"] == "session.completed";
            receive(event, terminal);
        }
        return;
    }
}

pub fn normalize_codex_models(result: &Value) -> Value {
    let Some(models) = result
        .as_array()
        .or_else(|| result.get("data").and_then(Value::as_array))
    else {
        return json!([]);
    };
    json!(
        models
            .iter()
            .filter_map(|model| {
                if !model.is_object() || model.get("hidden") == Some(&Value::Bool(true)) {
                    return None;
                }
                let id = nonempty(model.get("id")).or_else(|| nonempty(model.get("model")))?;
                let name = nonempty(model.get("displayName"))
                    .or_else(|| nonempty(model.get("name")))
                    .unwrap_or(id);
                let mut out = json!({"id":id,"name":name});
                if let Some(description) = nonempty(model.get("description")) {
                    out["description"] = json!(description);
                }
                if let Some(default) = model.get("isDefault").and_then(Value::as_bool) {
                    out["isDefault"] = json!(default);
                }
                if let Some(efforts) = model
                    .get("supportedReasoningEfforts")
                    .and_then(Value::as_array)
                {
                    let efforts = efforts
                        .iter()
                        .filter_map(|effort| {
                            let name = nonempty(effort.get("reasoningEffort"))?;
                            let mut out = json!({"reasoningEffort":name});
                            if let Some(description) = nonempty(effort.get("description")) {
                                out["description"] = json!(description);
                            }
                            Some(out)
                        })
                        .collect::<Vec<_>>();
                    out["reasoningEffortSupported"] = json!(!efforts.is_empty());
                    if !efforts.is_empty() {
                        out["supportedReasoningEfforts"] = json!(efforts);
                    }
                }
                Some(out)
            })
            .collect::<Vec<_>>()
    )
}

#[cfg(test)]
mod registry_preflight_tests {
    use super::*;
    use crate::providers::registry::ProviderRegistry;
    struct Transport;
    impl RemoteProviderTransport for Transport {
        fn providers(&self, _: &str) -> Option<Vec<String>> {
            Some(vec!["codex".into()])
        }
        fn operation<'a>(
            &'a self,
            _: &'a str,
            operation: &'a str,
            _: Value,
            _: Option<Duration>,
        ) -> OperationFuture<'a> {
            Box::pin(async move {
                assert_eq!(operation, "list-models");
                Err("remote model discovery failed".into())
            })
        }
        fn subscribe(&self, _: RemoteEventHandler) -> Unsubscribe {
            Box::new(|| {})
        }
    }
    #[tokio::test]
    async fn remote_preflight_checks_owner_and_remote_models() {
        let provider =
            RemoteCliProvider::new(Arc::new(Transport), "node".into(), "codex".into(), None);
        assert!(OwnedRemoteProvider::new(provider.clone(), " ".into()).is_err());
        let registry = ProviderRegistry::default();
        registry.register(Arc::new(
            OwnedRemoteProvider::new(provider, "alice".into()).unwrap(),
        ));
        assert_eq!(
            registry.scheduled_preflight("codex", "bob").await["ok"],
            false
        );
        let result = registry.scheduled_preflight("codex", "alice").await;
        assert!(
            result["message"]
                .as_str()
                .unwrap()
                .contains("remote model discovery failed")
        );
    }
}

// Draft for insertion into src/providers/remote_cli.rs after FREEZE lifts.
#[cfg(test)]
mod title_tests {
    use super::*;

    struct TitleTransport {
        calls: Mutex<Vec<(String, Value)>>,
        handler: Mutex<Option<RemoteEventHandler>>,
        text: &'static str,
        send_error: bool,
        stop_error: bool,
    }

    impl TitleTransport {
        fn new(text: &'static str, send_error: bool, stop_error: bool) -> Self {
            Self {
                calls: Mutex::new(Vec::new()),
                handler: Mutex::new(None),
                text,
                send_error,
                stop_error,
            }
        }

        fn operations(&self) -> Vec<String> {
            self.calls
                .lock()
                .unwrap()
                .iter()
                .map(|(operation, _)| operation.clone())
                .collect()
        }
    }

    impl RemoteProviderTransport for TitleTransport {
        fn providers(&self, _: &str) -> Option<Vec<String>> {
            Some(vec!["codex".into()])
        }

        fn operation<'a>(
            &'a self,
            _: &'a str,
            operation: &'a str,
            params: Value,
            _: Option<Duration>,
        ) -> OperationFuture<'a> {
            self.calls
                .lock()
                .unwrap()
                .push((operation.to_string(), params.clone()));
            let operation = operation.to_string();
            let handler = self.handler.lock().unwrap().clone();
            let text = self.text;
            let send_error = self.send_error;
            let stop_error = self.stop_error;
            Box::pin(async move {
                match operation.as_str() {
                    "start-session" => Ok(json!({"providerThreadId":"provider-title-1"})),
                    "send-turn" => {
                        if send_error {
                            return Err("remote send failed".into());
                        }
                        if let Some(handler) = handler {
                            let session = params
                                .get("sessionId")
                                .and_then(Value::as_str)
                                .unwrap_or_default()
                                .to_string();
                            handler(
                                &session,
                                json!({"type":"text.delta","sessionId":session,"delta":text}),
                            );
                            handler(
                                &session,
                                json!({"type":"turn.completed","sessionId":session}),
                            );
                        }
                        Ok(json!({"completed": false}))
                    }
                    "stop-session" => {
                        if stop_error {
                            return Err("remote stop failed".into());
                        }
                        Ok(json!({"stopped": true}))
                    }
                    other => Err(format!("unexpected operation {other}")),
                }
            })
        }

        fn subscribe(&self, handler: RemoteEventHandler) -> Unsubscribe {
            *self.handler.lock().unwrap() = Some(handler);
            Box::new(|| {})
        }
    }

    #[tokio::test]
    async fn title_turn_starts_supervised_session_collects_text_and_stops() {
        let transport = Arc::new(TitleTransport::new("Compose title", false, false));
        let provider =
            RemoteCliProvider::new(transport.clone(), "node".into(), "codex".into(), None);
        let title = provider
            .title_turn("Original prompt", "/repo", Some("gpt-5".into()))
            .await
            .unwrap();
        assert_eq!(title, "Compose title");
        let calls = transport.calls.lock().unwrap();
        let operations: Vec<&str> = calls.iter().map(|(op, _)| op.as_str()).collect();
        assert_eq!(operations, ["start-session", "send-turn", "stop-session"]);
        let start = &calls[0].1;
        let session_id = start["sessionId"].as_str().unwrap();
        assert_eq!(start["workingDirectory"], "/repo");
        assert_eq!(start["mode"], "supervised");
        assert_eq!(start["model"], "gpt-5");
        assert!(start["sessionId"].as_str().is_some_and(|id| !id.is_empty()));
        assert_eq!(calls[1].1["sessionId"], session_id);
        assert_eq!(calls[1].1["providerThreadId"], "provider-title-1");
        let message = calls[1].1["message"].as_str().unwrap();
        assert!(message.starts_with(crate::services::thread_title::THREAD_TITLE_PROMPT));
        assert!(message.ends_with("Original prompt"));
        assert_eq!(calls[2].1["sessionId"], session_id);
    }

    #[tokio::test]
    async fn title_turn_stops_session_when_send_fails() {
        let transport = Arc::new(TitleTransport::new("unused", true, false));
        let provider =
            RemoteCliProvider::new(transport.clone(), "node".into(), "codex".into(), None);
        let error = provider
            .title_turn("Original prompt", "/repo", None)
            .await
            .unwrap_err();
        assert_eq!(error, "remote send failed");
        assert_eq!(
            transport.operations(),
            ["start-session", "send-turn", "stop-session"]
        );
    }

    #[tokio::test]
    async fn title_turn_surfaces_stop_failure_after_successful_turn() {
        let transport = Arc::new(TitleTransport::new("Compose title", false, true));
        let provider =
            RemoteCliProvider::new(transport.clone(), "node".into(), "codex".into(), None);
        let error = provider
            .title_turn("Original prompt", "/repo", None)
            .await
            .unwrap_err();
        assert_eq!(error, "Failed to stop title session: remote stop failed");
        assert_eq!(
            transport.operations(),
            ["start-session", "send-turn", "stop-session"]
        );
    }
}
