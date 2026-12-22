//! Remote CLI execution adapter. The control-plane peer owns node authentication,
//! bounded requests, wire framing and subscription multiplexing; this adapter owns
//! provider sessions and streamed turn completion. No network is opened implicitly.
use super::{codex_event_mapper::map_codex_notification, provider_auth::DEVICE_PROVIDER_AUTH};
use crate::ws::WsHub;
use crate::{
    identifiers::uuidv7,
    services::thread_title::{THREAD_TITLE_PROMPT, TITLE_TURN_TIMEOUT, TitleTurnText},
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
use tokio::sync::{oneshot, watch};

pub(crate) const START_SESSION_TIMEOUT: Duration = Duration::from_secs(90);
pub(crate) const STOP_SESSION_TIMEOUT: Duration = Duration::from_secs(15);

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
    dispatch_check: Mutex<crate::ws::ProviderDispatchCheck>,
    turn_authority: Option<crate::ws::ProviderDispatchCheck>,
}

impl HubRemoteProviderTransport {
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
            dispatch_check: Mutex::new(check),
            turn_authority: None,
        }
    }

    /// Check the caller's routing before launching or prompting the provider.
    /// A route change must still allow the account and socket to stop the session.
    pub(crate) fn with_turn_authority(mut self, check: crate::ws::ProviderDispatchCheck) -> Self {
        self.turn_authority = Some(check);
        self
    }

    fn turn_dispatch_check(
        &self,
        transport_check: crate::ws::ProviderDispatchCheck,
    ) -> crate::ws::ProviderDispatchCheck {
        let Some(authority) = self.turn_authority.clone() else {
            return transport_check;
        };
        Arc::new(move || {
            let (authority, transport_check) = (authority.clone(), transport_check.clone());
            Box::pin(async move { authority().await && transport_check().await })
        })
    }

    async fn start_bound_session(
        &self,
        session_id: String,
        body: Value,
        timeout: Duration,
        authorize: crate::ws::ProviderDispatchCheck,
    ) -> Result<Value, String> {
        let deadline = tokio::time::Instant::now() + timeout;
        let (accept, mut accepted) = watch::channel(false);
        let (ready, result) = oneshot::channel();
        let may_start: crate::ws::ProviderDispatchCheck = Arc::new({
            let (authorize, caller) = (
                self.turn_dispatch_check(authorize.clone()),
                accepted.clone(),
            );
            move || {
                let (authorize, caller) = (authorize.clone(), caller.clone());
                // The caller can still cancel a startup queued for delivery.
                Box::pin(async move { authorize().await && caller.has_changed().is_ok() })
            }
        });
        let (hub, owner, node) = (self.hub.clone(), self.owner.clone(), self.node_id.clone());
        // A dispatched start can register a session even if the caller times out.
        tokio::spawn(async move {
            let started = tokio::time::timeout_at(
                deadline,
                hub.request_bound_provider_start(&owner, &node, &session_id, body, may_start),
            )
            .await;
            let socket = match started {
                Ok(Ok(socket)) => socket,
                Ok(Err(error)) => {
                    let _ = ready.send(Err(format!("Remote provider request failed: {error:?}")));
                    return;
                }
                Err(_) => {
                    let _ = ready.send(Err("Remote operation timed out".to_string()));
                    return;
                }
            };
            let check = WsHub::check_provider_socket(authorize, socket);
            // Wait for the caller to take responsibility, including if it drops
            // after we send the acknowledgement but before it can read it.
            if ready.send(Ok(check.clone())).is_err()
                || accepted.wait_for(|attached| *attached).await.is_err()
            {
                let _ = hub
                    .request_bound_provider_stop(&owner, &node, &session_id, check)
                    .await;
            }
        });
        let check = result
            .await
            .map_err(|_| "Remote provider startup ended unexpectedly".to_string())??;
        *self
            .dispatch_check
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = check;
        let _ = accept.send(true);
        Ok(json!({"ok": true}))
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
        Box::pin(async move {
            let (hub, owner, node) = (&self.hub, &self.owner, &self.node_id);
            if node_id != node {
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
            let check = self
                .dispatch_check
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clone();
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
                                check.clone(),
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
                        .request_bound_provider_turn(&owner, &node, &session_id, body, check)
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
        let (completed, mut outcome) = oneshot::channel();
        let pending = Mutex::new(Some((TitleTurnText::with_remote_aliases(), completed)));
        let cleanup = TemporarySessionCleanup::new(self, session.id, move |event| {
            let mut pending = pending.lock().unwrap();
            if let Some((text, _)) = pending.as_mut()
                && let Some(result) = text.collect(&event)
            {
                let (_, completed) = pending.take().expect("title result is pending");
                let _ = completed.send(result);
            }
        });
        let body = format!("{THREAD_TITLE_PROMPT}\n\n{prompt}");
        let turn = tokio::time::timeout(TITLE_TURN_TIMEOUT, async {
            tokio::select! {
                biased;
                completed = &mut outcome => completed,
                sent = self.send_turn(&cleanup.session_id, &body, None) => {
                    if let Err(error) = sent {
                        // A terminal event delivered during the send settles the turn first.
                        return outcome.try_recv().unwrap_or(Err(error));
                    }
                    outcome.await
                }
            }
            .map_err(|_| "Title event listener closed".to_string())?
        })
        .await;
        let stopped = cleanup.stop().await;
        let text = turn.map_err(|_| "Title turn timed out".to_string())??;
        if let Err(error) = stopped {
            return Err(format!("Failed to stop title session: {error}"));
        }
        let text = js_trim(&text);
        if text.is_empty() {
            return Err("Title turn produced no text".into());
        }
        Ok(text.into())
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
        let result = self
            .transport
            .operation(&self.node_id, "send-turn", params, None)
            .await?;
        if result.get("completed").is_some_and(truthy) {
            let pending = self.state.lock().unwrap().completions.remove(&key);
            if pending.is_some() {
                emit(
                    &self.state,
                    json!({"type":"turn.completed","sessionId":session_id}),
                );
                return Ok(());
            }
        }
        let _ = receive.await;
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
    let (listeners, completed) = {
        let mut state = state.lock().unwrap();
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

    struct TemporaryTurnTransport {
        calls: Mutex<Vec<(String, Value)>>,
        handler: Mutex<Option<RemoteEventHandler>>,
        unsubscribed: Arc<tokio::sync::Notify>,
        events: Vec<Value>,
        send_error: bool,
        stall_send: bool,
        stop_error: bool,
    }

    impl TemporaryTurnTransport {
        fn new(text: &'static str, send_error: bool, stop_error: bool) -> Self {
            Self {
                calls: Mutex::new(Vec::new()),
                handler: Mutex::new(None),
                unsubscribed: Arc::new(tokio::sync::Notify::new()),
                events: vec![
                    json!({"type":"text.delta","delta":text}),
                    json!({"type":"turn.completed"}),
                ],
                send_error,
                stall_send: false,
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

    impl RemoteProviderTransport for TemporaryTurnTransport {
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
            let events = &self.events;
            let send_error = self.send_error;
            let stall_send = self.stall_send;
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
                            for event in events {
                                handler(&session, event.clone());
                            }
                        }
                        if stall_send {
                            return std::future::pending().await;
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
            let unsubscribed = Arc::clone(&self.unsubscribed);
            Box::new(move || unsubscribed.notify_one())
        }
    }

    fn generation_session_options() -> StartSessionOptions {
        StartSessionOptions {
            thread_id: "plan-generate-test".into(),
            working_directory: "/repo".into(),
            mode: "supervised".into(),
            model: Some("gpt-5".into()),
            reasoning_effort: None,
            env: None,
            mcp_servers: None,
        }
    }

    #[tokio::test]
    async fn generation_turn_prefers_tokens_and_keeps_message_and_legacy_fallbacks() {
        let cases = [
            (
                vec![
                    json!({"type":"token","sessionId":"other-session","content":"Unrelated"}),
                    json!({"method":"item/agentMessage/delta","params":{"delta":"Streamed "}}),
                    json!({"type":"tool.start"}),
                    json!({"type":"message","role":"assistant","content":"Message fallback"}),
                    json!({"type":"token","content":"reply"}),
                    json!({"type":"turn.completed","content":"Completion fallback"}),
                ],
                "Streamed reply",
            ),
            (
                vec![
                    json!({"type":"message","role":"user","content":"User echo"}),
                    json!({"type":"message","role":"assistant","content":"Assistant "}),
                    json!({"type":"message","role":"assistant","content":"reply"}),
                    json!({"type":"turn.completed","content":"Completion fallback"}),
                ],
                "Assistant reply",
            ),
            (
                vec![
                    json!({"type":"text.delta","delta":"Legacy "}),
                    json!({"type":"message.delta","text":"reply"}),
                    json!({"type":"turn.completed"}),
                ],
                "Legacy reply",
            ),
            (
                vec![json!({"type":"session.completed","text":"Completion reply"})],
                "Completion reply",
            ),
        ];
        for (events, expected) in cases {
            let mut transport = TemporaryTurnTransport::new("", false, false);
            transport.events = events;
            let transport = Arc::new(transport);
            let provider =
                RemoteCliProvider::new(transport.clone(), "node".into(), "codex".into(), None);
            let text = provider
                .generation_turn(
                    generation_session_options(),
                    "Prompt",
                    Duration::from_secs(5),
                )
                .await
                .unwrap();
            assert_eq!(text, expected);
            assert_eq!(
                transport.operations(),
                ["start-session", "send-turn", "stop-session"]
            );
            let calls = transport.calls.lock().unwrap();
            assert_eq!(calls[0].1["mode"], "supervised");
            assert_eq!(calls[0].1["model"], "gpt-5");
        }
    }

    #[tokio::test]
    async fn generation_turn_rejects_partial_text_after_a_provider_error() {
        let mut transport = TemporaryTurnTransport::new("", false, true);
        transport.events = vec![
            json!({"type":"token","content":"Partial reply"}),
            json!({"type":"session.error","error":"Paired generation failed"}),
        ];
        let transport = Arc::new(transport);
        let provider =
            RemoteCliProvider::new(transport.clone(), "node".into(), "codex".into(), None);
        let result = provider
            .generation_turn(
                generation_session_options(),
                "Prompt",
                Duration::from_secs(5),
            )
            .await;
        assert_eq!(result.unwrap_err(), "Paired generation failed");
        assert_eq!(
            transport.operations(),
            ["start-session", "send-turn", "stop-session"]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn generation_turn_stops_the_acknowledged_session_when_cancelled() {
        let mut transport = TemporaryTurnTransport::new("", false, false);
        transport.events.clear();
        transport.stall_send = true;
        let transport = Arc::new(transport);
        let provider =
            RemoteCliProvider::new(transport.clone(), "node".into(), "codex".into(), None);
        let result = tokio::time::timeout(
            Duration::from_secs(1),
            provider.generation_turn(
                generation_session_options(),
                "Prompt",
                Duration::from_secs(5),
            ),
        )
        .await;
        assert!(result.is_err());
        assert!(provider.state.lock().unwrap().listeners.is_empty());
        tokio::time::timeout(Duration::from_secs(1), transport.unsubscribed.notified())
            .await
            .expect("the stopped generation session should release its transport listener");
        assert_eq!(
            transport.operations(),
            ["start-session", "send-turn", "stop-session"]
        );
        let calls = transport.calls.lock().unwrap();
        let session_id = calls[0].1["sessionId"].as_str().unwrap();
        assert_eq!(calls[2].1["sessionId"], session_id);
        assert!(provider.session(session_id).is_none());
    }

    #[tokio::test]
    async fn title_turn_starts_supervised_session_collects_text_and_stops() {
        let transport = Arc::new(TemporaryTurnTransport::new("Compose title", false, false));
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
    async fn title_turn_collects_canonical_and_completion_text() {
        let cases = [
            (
                vec![
                    json!({"type":"token","sessionId":"other-session","content":"Unrelated"}),
                    json!({"method":"item/agentMessage/delta","params":{"delta":"Compose "}}),
                    json!({"type":"message","role":"user","content":"User echo"}),
                    json!({"type":"token","content":"paired title"}),
                    json!({"type":"turn.completed","content":"Unused fallback"}),
                ],
                "Compose paired title",
            ),
            (
                vec![
                    json!({"type":"token","content":"Partial"}),
                    json!({"method":"item/completed","params":{"item":{"type":"agentMessage","text":"\u{feff} Full paired title \n"}}}),
                    json!({"method":"turn/completed","params":{"turn":{"status":"completed"}}}),
                    json!({"type":"token","content":"Late text"}),
                ],
                "Full paired title",
            ),
            (
                vec![json!({"type":"session.completed","text":"Completion title"})],
                "Completion title",
            ),
        ];
        for (events, expected) in cases {
            let mut transport = TemporaryTurnTransport::new("", false, false);
            transport.events = events;
            let transport = Arc::new(transport);
            let provider =
                RemoteCliProvider::new(transport.clone(), "node".into(), "codex".into(), None);
            let title = provider
                .title_turn("Original prompt", "/repo", None)
                .await
                .unwrap();
            assert_eq!(title, expected);
            assert_eq!(
                transport.operations(),
                ["start-session", "send-turn", "stop-session"]
            );
        }
    }

    #[tokio::test(start_paused = true)]
    async fn title_turn_rejects_text_only_failures_even_during_send() {
        let cases = [
            (
                json!({"method":"turn/completed","params":{"turn":{"status":"failed","error":{"message":"Paired turn failed"}}}}),
                "Paired turn failed",
                false,
            ),
            (
                json!({"type":"provider.error","message":"Device stopped responding"}),
                "Device stopped responding",
                true,
            ),
            (
                json!({"type":"tool.start"}),
                "Unexpected tool use in provider turn",
                true,
            ),
            (
                json!({"type":"tool.approval-required"}),
                "Unexpected tool use in provider turn",
                true,
            ),
        ];
        for (event, expected, stall_send) in cases {
            let mut transport = TemporaryTurnTransport::new("", false, false);
            transport.events = vec![json!({"type":"token","content":"Partial title"}), event];
            transport.stall_send = stall_send;
            let transport = Arc::new(transport);
            let provider =
                RemoteCliProvider::new(transport.clone(), "node".into(), "codex".into(), None);
            let error = tokio::time::timeout(
                Duration::from_secs(1),
                provider.title_turn("Original prompt", "/repo", None),
            )
            .await
            .expect("a failure event should settle before the send deadline")
            .unwrap_err();
            assert_eq!(error, expected);
            assert_eq!(
                transport.operations(),
                ["start-session", "send-turn", "stop-session"]
            );
            let state = provider.state.lock().unwrap();
            assert!(state.listeners.is_empty());
            assert!(state.completions.is_empty());
            assert!(state.sessions.is_empty());
        }
    }

    #[tokio::test]
    async fn title_turn_stops_session_when_send_fails() {
        let transport = Arc::new(TemporaryTurnTransport::new("unused", true, false));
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

    #[tokio::test(start_paused = true)]
    async fn title_turn_stops_session_when_caller_times_out() {
        let mut transport = TemporaryTurnTransport::new("unused", false, false);
        transport.events.clear();
        transport.stall_send = true;
        let transport = Arc::new(transport);
        let provider =
            RemoteCliProvider::new(transport.clone(), "node".into(), "codex".into(), None);

        let result = tokio::time::timeout(
            Duration::from_secs(1),
            provider.title_turn("Original prompt", "/repo", None),
        )
        .await;
        assert!(result.is_err());
        {
            let state = provider.state.lock().unwrap();
            assert!(state.listeners.is_empty());
            assert!(state.completions.is_empty());
        }
        tokio::time::timeout(Duration::from_secs(1), transport.unsubscribed.notified())
            .await
            .expect("the stopped title session should release its transport listener");
        assert_eq!(
            transport.operations(),
            ["start-session", "send-turn", "stop-session"]
        );
        let calls = transport.calls.lock().unwrap();
        let id = calls[0].1["sessionId"].as_str().unwrap();
        assert_eq!(calls[2].1["sessionId"], id);
        assert!(provider.session(id).is_none());
    }

    #[tokio::test]
    async fn paired_title_cleans_up_late_start_on_its_bound_socket() {
        use crate::{
            routes::{auth::AuthState, providers::ProviderDirectory},
            runtime::node_ws::ComposedNodes,
            services::{
                node_permissions::{NodeHello, NodePermissionsService},
                node_state_manager::NodePlatform,
            },
            ws::WsHubConfig,
            ws_user_authority::WsUserAuthority,
        };
        use futures_util::{SinkExt, StreamExt, future::BoxFuture};
        use tokio_tungstenite::{
            WebSocketStream,
            tungstenite::{Message, protocol::Role},
        };

        const WAIT: Duration = Duration::from_secs(10);
        type Device = WebSocketStream<tokio::io::DuplexStream>;

        struct Account(Value);
        impl ProviderDirectory for Account {
            fn get_account(&self, id: &str, user: &str) -> BoxFuture<'static, Option<Value>> {
                let account =
                    (self.0["id"] == id && self.0["userId"] == user).then(|| self.0.clone());
                Box::pin(async move { account })
            }
        }

        async fn frame(device: &mut Device, kind: &str) -> Value {
            tokio::time::timeout(WAIT, async {
                loop {
                    let Message::Text(text) = device.next().await.unwrap().unwrap() else {
                        continue;
                    };
                    let frame: Value = serde_json::from_str(text.as_ref()).unwrap();
                    if frame["type"] == kind {
                        return frame["payload"].clone();
                    }
                    assert_ne!(frame["type"], "error", "{frame}");
                }
            })
            .await
            .unwrap_or_else(|_| panic!("device did not receive {kind}"))
        }

        async fn send(device: &mut Device, frame: Value) {
            device
                .send(Message::Text(frame.to_string().into()))
                .await
                .unwrap();
        }

        async fn connect(hub: Arc<WsHub>, credential: String) -> Device {
            let (server, client) = tokio::io::duplex(8192);
            tokio::spawn(async move { hub.serve_upgraded(server, Some(credential)).await });
            let mut device = WebSocketStream::from_raw_socket(client, Role::Client, None).await;
            assert_eq!(
                frame(&mut device, "session.created").await["authenticated"],
                true
            );
            send(
                &mut device,
                json!({"type":"node.hello","payload":{
                    "id":"device","name":"Paired Device","platform":"linux","role":"remote",
                    "capabilities":{"surfaces":["filesystem"],"providers":["codex"]}
                }}),
            )
            .await;
            send(
                &mut device,
                json!({"type":"fs.register-node","payload":{
                    "id":"device","name":"Paired Device","platform":"linux",
                    "providers":["codex"],"confirmRegistration":true
                }}),
            )
            .await;
            assert_eq!(frame(&mut device, "node.registration").await["ok"], true);
            device
        }

        async fn reply(device: &mut Device, request: &Value, result: Value) {
            send(
                device,
                json!({"type":"provider.op-response","payload":{
                    "requestId":request["requestId"],"result":result
                }}),
            )
            .await;
        }

        let db = rusqlite::Connection::open_in_memory().unwrap();
        crate::db::migrate_database(&db).unwrap();
        db.execute_batch("INSERT INTO users (id, username, password_hash, created_at, updated_at) VALUES ('owner', 'owner', 'fixture', 'old', 'old');").unwrap();
        let permissions = NodePermissionsService::new(Some(&db));
        let credential = permissions
            .enroll_node(
                &NodeHello {
                    id: "device".into(),
                    name: Some("Paired Device".into()),
                    platform: Some("linux".into()),
                    role: Some("remote".into()),
                },
                "owner",
                u64::MAX,
            )
            .unwrap()
            .unwrap();
        permissions.update_permissions("device", json!({"agent":true}).as_object().unwrap(), None);
        let auth = AuthState::new(db, "paired-title-fixture".into()).unwrap();
        let hub = Arc::new(WsHub::new(WsHubConfig {
            nodes: Some(Arc::new(ComposedNodes::new(
                auth.worker(),
                tokio::runtime::Handle::current(),
                "fixture",
                NodePlatform::Linux,
            ))),
            session_authority: Some(Arc::new(WsUserAuthority::new(auth.worker(), WAIT))),
            ..Default::default()
        }));
        let mut original = connect(hub.clone(), credential.clone()).await;
        let account =
            json!({"id":"paired","userId":"owner","nodeId":"device","providerType":"codex"});
        let transport = Arc::new(HubRemoteProviderTransport::new(
            hub.clone(),
            Arc::new(Account(account.clone())),
            "owner".into(),
            "device".into(),
            "paired".into(),
            account,
        ));
        let provider =
            RemoteCliProvider::new(transport.clone(), "device".into(), "paired".into(), None);
        let mut title = Box::pin(provider.title_turn("Original prompt", "/repo", None));
        let start = tokio::select! {
            start = frame(&mut original, "provider.op-request") => start,
            result = &mut title => panic!("title returned before startup reply: {result:?}"),
        };
        assert_eq!(start["op"], "start-session");
        drop(title);
        assert!(
            provider
                .session(start["sessionId"].as_str().unwrap())
                .is_none()
        );
        reply(&mut original, &start, json!({"ok":true})).await;
        let stop = frame(&mut original, "provider.op-request").await;
        assert_eq!(stop["op"], "stop-session");
        assert_eq!(stop["sessionId"], start["sessionId"]);
        reply(&mut original, &stop, json!({"stopped":true})).await;

        let mut starting = transport.operation(
            "device",
            "start-session",
            json!({"sessionId":"accepted-session"}),
            WAIT,
        );
        let start = tokio::select! {
            start = frame(&mut original, "provider.op-request") => start,
            result = &mut starting => panic!("startup returned before reply: {result:?}"),
        };
        assert_eq!(start["op"], "start-session");
        assert_eq!(start["sessionId"], "accepted-session");
        reply(&mut original, &start, json!({"ok":true})).await;
        starting.await.unwrap();

        let mut replacement = connect(hub, credential).await;
        tokio::select! {
            result = transport.operation("device", "stop-session", json!({"sessionId":"accepted-session"}), WAIT) => {
                assert_eq!(result.unwrap_err(), "Remote provider request failed: Unavailable");
            }
            request = frame(&mut replacement, "provider.op-request") => {
                panic!("cleanup was delivered to the replacement connection: {request:?}");
            }
        }
    }

    #[tokio::test]
    async fn title_turn_surfaces_stop_failure_after_successful_turn() {
        let transport = Arc::new(TemporaryTurnTransport::new("Compose title", false, true));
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
