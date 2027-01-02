//! Paired-node remote operation relay (`terminal.op-*`, `tool.op-*`, `provider.op-*`)
//! and owner-scoped streaming/event forwarding (`terminal.output`, `terminal.exit`,
//! `tool.op-output`, `tool.background-complete`, `provider.event`).
#[cfg(test)]
mod machines;
mod terminal;
use super::{
    DeliveryScope, FilesystemRequestError, HubInner, PairedNodeSocket, ProviderDispatchCheck,
    WsHub, envelope,
};
use crate::services::node_permissions::NodeCapability;
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};
use tokio::sync::oneshot;
use uuid::Uuid;

const REMOTE_OP_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_PENDING_REMOTE_OPS: usize = 128;
const MAX_PENDING_REMOTE_OPS_PER_NODE: usize = 16;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RemoteOpKind {
    Terminal,
    Tool,
    Provider,
}

impl RemoteOpKind {
    pub(super) fn from_response(kind: &str) -> Option<Self> {
        match kind {
            "terminal.op-response" => Some(Self::Terminal),
            "tool.op-response" => Some(Self::Tool),
            "provider.op-response" => Some(Self::Provider),
            _ => None,
        }
    }

    fn request_type(self) -> &'static str {
        match self {
            Self::Terminal => "terminal.op-request",
            Self::Tool => "tool.op-request",
            Self::Provider => "provider.op-request",
        }
    }

    fn timeout(self) -> FilesystemRequestError {
        FilesystemRequestError::Timeout(match self {
            Self::Terminal => "Remote terminal operation timed out",
            Self::Tool => "Remote tool operation timed out",
            Self::Provider => "Remote provider operation timed out",
        })
    }

    fn result(self, payload: &Value) -> Result<Value, FilesystemRequestError> {
        if let Some(error) = payload["error"].as_str().filter(|error| !error.is_empty()) {
            return Err(FilesystemRequestError::Remote(error.to_owned()));
        }
        Ok(payload.get("result").cloned().unwrap_or(Value::Null))
    }
}

pub(super) struct PendingRemoteOp {
    pub(super) socket: PairedNodeSocket,
    pub(super) capability: Option<NodeCapability>,
    pub(super) reply: oneshot::Sender<Result<Value, FilesystemRequestError>>,
    pub(super) kind: RemoteOpKind,
    pub(super) session_id: String,
    dispatch_check: Option<ProviderDispatchCheck>,
}

/// Reserved before dispatch so even a short-lived command can complete first.
/// The device never chooses the owner or the session receiving its output.
pub(super) struct WatchedCommand {
    pub(super) socket: PairedNodeSocket,
    session_id: String,
    dispatch_check: ProviderDispatchCheck,
    expires: tokio::time::Instant,
}

struct RemoteOpGuard<'a> {
    hub: &'a WsHub,
    request_id: Uuid,
}

impl Drop for RemoteOpGuard<'_> {
    fn drop(&mut self) {
        let mut inner = self.hub.inner.lock().expect("hub state");
        if let Some(pending) = inner.remote_ops.remove(&self.request_id) {
            inner.remote_background.remove(&self.request_id);
            if pending.kind == RemoteOpKind::Tool
                && pending.capability == Some(NodeCapability::Terminal)
                && self.hub.paired_socket_current(&inner, &pending.socket)
            {
                WsHub::enqueue_client(
                    &mut inner,
                    &pending.socket.client_id,
                    envelope(
                        "tool.op-cancel",
                        None,
                        json!({"requestId":self.request_id.to_string()}),
                    ),
                    DeliveryScope::Unscoped {
                        generation: pending.socket.generation,
                        requires_auth: true,
                    },
                );
            }
        }
    }
}

pub(crate) fn capability_for_tool(tool: &str) -> NodeCapability {
    if tool == "computer.observe" {
        NodeCapability::Screen
    } else if tool.starts_with("computer.") {
        NodeCapability::Input
    } else if tool.starts_with("terminal.") || tool == "jait.terminal" || tool == "execute" {
        NodeCapability::Terminal
    } else if tool.starts_with("file.")
        || tool.starts_with("fs.")
        || matches!(tool, "read" | "edit" | "search" | "image.view")
    {
        NodeCapability::Filesystem
    } else if tool.starts_with("browser.") {
        NodeCapability::Browser
    } else if tool.starts_with("screen.") {
        NodeCapability::Screen
    } else {
        NodeCapability::Agent
    }
}

impl WsHub {
    /// Pin the authenticated device at review time. An approval for a
    /// particular connected device cannot survive reconnect or grant loss.
    pub(crate) async fn review_device(
        self: &Arc<Self>,
        owner: &str,
        node: &str,
        tool: &str,
        authorize: ProviderDispatchCheck,
    ) -> Option<ProviderDispatchCheck> {
        let capability = capability_for_tool(tool);
        let id = self.capability_target(owner, node, capability).await.ok()?;
        let (socket, epoch) = {
            let inner = self.inner.lock().ok()?;
            let client = inner.clients.get(&id)?;
            let socket = PairedNodeSocket {
                user_id: owner.into(),
                node_id: node.into(),
                client_id: id,
                generation: client.generation,
            };
            if !self.paired_socket_current(&inner, &socket) {
                return None;
            }
            (
                socket,
                client
                    .device_epochs
                    .get(&capability)
                    .copied()
                    .unwrap_or_default(),
            )
        };
        let weak = Arc::downgrade(self);
        Some(Arc::new(move || {
            let weak = weak.clone();
            let socket = socket.clone();
            let authorize = authorize.clone();
            Box::pin(async move {
                let Some(hub) = weak.upgrade() else {
                    return false;
                };
                if !authorize().await
                    || !matches!(hub.capability_target(&socket.user_id,&socket.node_id,capability).await,Ok(id) if id==socket.client_id)
                    || hub.current_node(&socket.client_id).await != Some(true)
                {
                    return false;
                }
                let inner = hub.inner.lock().expect("hub state");
                hub.paired_socket_current(&inner, &socket)
                    && inner.clients.get(&socket.client_id).is_some_and(|client| {
                        client
                            .device_epochs
                            .get(&capability)
                            .copied()
                            .unwrap_or_default()
                            == epoch
                    })
            })
        }))
    }

    /// Identify the actual credential attached to the live socket. A new
    /// pairing with an old node name cannot inherit machine permissions.
    pub(crate) fn machine_pairing(
        &self,
        owner: &str,
        node: &str,
    ) -> Option<crate::services::machines::store::Pairing> {
        use crate::services::node_state_manager::{NodePlatform, NodeRole};
        let nodes = self.config.nodes.as_ref()?;
        let inner = self.inner.lock().ok()?;
        inner.clients.iter().find_map(|(id, client)| {
            let (token, identity) = client.node.as_ref()?;
            if identity.user_id != owner
                || identity.node_id != node
                || !self.paired_socket_current(
                    &inner,
                    &PairedNodeSocket {
                        user_id: owner.into(),
                        node_id: node.into(),
                        client_id: id.clone(),
                        generation: client.generation,
                    },
                )
            {
                return None;
            }
            let state = nodes.paired_node(node, id)?;
            if !matches!(
                state.platform,
                NodePlatform::Linux | NodePlatform::Macos | NodePlatform::Windows
            ) || !matches!(state.role, NodeRole::Remote | NodeRole::Desktop)
                || !state.capabilities.tools.iter().any(|t| t == "execute")
            {
                return None;
            }
            // An owner form can be open across a reconnect, re-pairing or
            // terminal grant change. Bind its selection to the observed socket
            // without returning either the token or its stored digest.
            let hash = crate::services::node_credentials::digest(token);
            let epoch = client
                .device_epochs
                .get(&NodeCapability::Terminal)
                .copied()
                .unwrap_or_default();
            let connection_id = crate::services::node_credentials::digest(&format!(
                "machine-selection/{hash}/{id}/{}/{}/{epoch}",
                client.generation, client.identity_generation
            ));
            Some(crate::services::machines::store::Pairing {
                hash,
                connection_id,
                windows: state.platform == NodePlatform::Windows,
                renew: state.role == NodeRole::Desktop,
                private_admin: state.platform == NodePlatform::Linux
                    && state.role == NodeRole::Remote
                    && state
                        .capabilities
                        .tools
                        .iter()
                        .any(|t| t == "terminal.machine-service"),
            })
        })
    }

    /// Terminal dispatch uses a paired socket, independent of file or worker sharing.
    pub(crate) async fn desktop_targets(&self, owner: &str) -> Option<Vec<Value>> {
        let nodes = self.config.nodes.as_ref()?;
        let sockets = {
            let inner = self.inner.lock().ok()?;
            inner
                .clients
                .iter()
                .filter_map(|(id, client)| {
                    let (_, identity) = client.node.as_ref()?;
                    (identity.user_id == owner).then(|| PairedNodeSocket {
                        user_id: owner.to_owned(),
                        node_id: identity.node_id.clone(),
                        client_id: id.clone(),
                        generation: client.generation,
                    })
                })
                .collect::<Vec<_>>()
        };
        let mut targets = Vec::new();
        for socket in sockets {
            if self.current_node(&socket.client_id).await != Some(true) {
                continue;
            }
            let granted = matches!(
                self.capability_target(owner, &socket.node_id, NodeCapability::Terminal).await,
                Ok(id) if id == socket.client_id
            );
            let inner = self.inner.lock().ok()?;
            if !self.paired_socket_current(&inner, &socket) {
                continue;
            }
            let Some(node) = nodes.paired_node(&socket.node_id, &socket.client_id) else {
                continue;
            };
            let mut value = serde_json::to_value(&node).ok()?;
            value["nodeId"] = json!(node.id);
            if let Some(target) = crate::tools::computer_tools::target_from_node(&value) {
                let mut result = target.to_json();
                result["platform"] = json!(node.platform);
                result["terminalGranted"] = json!(granted);
                targets.push(result);
            }
        }
        targets.sort_by(|a, b| a["nodeId"].as_str().cmp(&b["nodeId"].as_str()));
        Some(targets)
    }

    /// Presence alone never authorizes a request. Dispatch checks ownership and the agent grant.
    pub(crate) fn has_connected_paired_node(&self, node: &str) -> bool {
        let inner = self.inner.lock().expect("hub state");
        !inner.stopped
            && inner.clients.iter().any(|(client_id, client)| {
                Self::credential_current(client)
                    && client
                        .node
                        .as_ref()
                        .is_some_and(|(_, identity)| identity.node_id == node)
                    && self
                        .config
                        .nodes
                        .as_ref()
                        .is_some_and(|nodes| nodes.is_registered_socket(node, client_id))
            })
    }

    /// Web chat has no terminal credential in the request. Require a live,
    /// authenticated client which implements per-folder terminal chat grants.
    pub(crate) async fn web_terminal_client(&self, owner: &str, node: &str) -> Option<String> {
        let client = self.node_target(owner, node).await.ok()?;
        if self.current_node(&client).await != Some(true) {
            return None;
        }
        let inner = self.inner.lock().ok()?;
        let socket = PairedNodeSocket {
            user_id: owner.to_owned(),
            node_id: node.to_owned(),
            client_id: client.clone(),
            generation: inner.clients.get(&client)?.generation,
        };
        (self.paired_socket_current(&inner, &socket) && self.supports_terminal_chat(node, &client))
            .then_some(client)
    }

    pub(crate) fn supports_terminal_chat(&self, node: &str, client: &str) -> bool {
        self.config
            .nodes
            .as_ref()
            .and_then(|nodes| nodes.paired_node(node, client))
            .is_some_and(|state| state.capabilities.terminal_chat)
    }

    pub(crate) fn has_paired_provider(&self, node: &str, provider: &str) -> bool {
        let Some(nodes) = &self.config.nodes else {
            return false;
        };
        let inner = self.inner.lock().expect("hub state");
        !inner.stopped
            && inner.clients.iter().any(|(id, client)| {
                Self::credential_current(client)
                    && nodes
                        .paired_node(node, id)
                        .is_some_and(|n| n.capabilities.providers.iter().any(|p| p == provider))
            })
    }

    async fn capability_target(
        &self,
        user: &str,
        node: &str,
        capability: NodeCapability,
    ) -> Result<String, FilesystemRequestError> {
        self.config
            .nodes
            .as_ref()
            .ok_or(FilesystemRequestError::Unavailable)?
            .capability_target(user.to_owned(), node.to_owned(), capability)
            .await
    }

    async fn node_target(&self, user: &str, node: &str) -> Result<String, FilesystemRequestError> {
        self.config
            .nodes
            .as_ref()
            .ok_or(FilesystemRequestError::Unavailable)?
            .node_target(user.to_owned(), node.to_owned())
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn request_tool_op(
        &self,
        user: &str,
        node: &str,
        tool: &str,
        args: Value,
        session_id: &str,
        project_root: Option<&str>,
        authorize: ProviderDispatchCheck,
    ) -> Result<Value, FilesystemRequestError> {
        let wait = crate::tools::remote_executor::proxy_timeout_ms(
            tool,
            &args,
            &crate::execution::command_timeout::TimeoutPolicy::from_environment(),
        )
        .min(crate::execution::command_timeout::MAX_COMMAND_TIMEOUT_MS + 30_000.0);
        self.request_tool_op_with_timeout(
            user,
            node,
            tool,
            args,
            session_id,
            project_root,
            Duration::from_millis(wait as u64),
            Some(authorize),
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn request_tool_op_with_timeout(
        &self,
        user: &str,
        node: &str,
        tool: &str,
        args: Value,
        session_id: &str,
        project_root: Option<&str>,
        timeout: Duration,
        authorize: Option<ProviderDispatchCheck>,
    ) -> Result<Value, FilesystemRequestError> {
        let capability = capability_for_tool(tool);
        let payload = json!({
            "tool": tool,
            "args": args,
            "sessionId": session_id,
            "projectRoot": project_root,
        });
        self.request_paired_remote_op_with_timeout(
            user,
            node,
            RemoteOpKind::Tool,
            Some(capability),
            session_id,
            payload,
            Some(timeout),
            authorize,
            None,
        )
        .await
    }

    /// Deliver only to the session's paired node. The terminal checks the
    /// requested root against the folder its local user trusted.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn request_terminal_chat_tool(
        &self,
        user: &str,
        node: &str,
        tool: &str,
        args: Value,
        session_id: &str,
        project_root: &str,
        authorize: ProviderDispatchCheck,
    ) -> Result<Value, FilesystemRequestError> {
        let wait = crate::tools::remote_executor::proxy_timeout_ms(
            tool,
            &args,
            &crate::execution::command_timeout::TimeoutPolicy::from_environment(),
        )
        .min(crate::execution::command_timeout::MAX_COMMAND_TIMEOUT_MS + 30_000.0);
        let payload = json!({
            "tool": tool,
            "args": args,
            "sessionId": session_id,
            "projectRoot": project_root,
            "terminalChat": true,
        });
        self.request_paired_remote_op_with_timeout(
            user,
            node,
            RemoteOpKind::Tool,
            Some(capability_for_tool(tool)),
            session_id,
            payload,
            Some(Duration::from_millis(wait as u64)),
            Some(authorize),
            None,
        )
        .await
    }

    pub(crate) async fn request_provider_op(
        &self,
        user: &str,
        node: &str,
        op: &str,
        mut params: Value,
    ) -> Result<Value, FilesystemRequestError> {
        if !params.is_object() {
            params = json!({});
        }
        params["op"] = json!(op);
        let session_id = params
            .get("sessionId")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        self.request_paired_remote_op(
            user,
            node,
            RemoteOpKind::Provider,
            Self::provider_op_capability(op),
            &session_id,
            params,
        )
        .await
    }

    fn provider_op_capability(op: &str) -> Option<NodeCapability> {
        matches!(
            op,
            "start-session" | "send-turn" | "stop-session" | "update"
        )
        .then_some(NodeCapability::Agent)
    }

    fn provider_timeout(op: Option<&str>) -> Option<Duration> {
        Some(match op {
            Some("update") => {
                Duration::from_millis(crate::services::provider_updates::UPDATE_TIMEOUT_MS)
            }
            Some("list-models" | "start-login" | "logout") => Duration::from_secs(90),
            Some("auth-status" | "login-input") => Duration::from_secs(60),
            Some("start-session") => crate::providers::remote_cli::START_SESSION_TIMEOUT,
            Some("stop-session") => crate::providers::remote_cli::STOP_SESSION_TIMEOUT,
            Some("send-turn") => return None,
            _ => REMOTE_OP_TIMEOUT,
        })
    }

    /// Check the persisted account binding again at socket delivery. A queued
    /// login input or update must never outlive a removed or reassigned account.
    pub(crate) async fn request_bound_provider_account(
        &self,
        user: &str,
        node: &str,
        op: &str,
        mut params: Value,
        check: ProviderDispatchCheck,
    ) -> Result<Value, FilesystemRequestError> {
        params["op"] = json!(op);
        self.request_paired_remote_op_with_timeout(
            user,
            node,
            RemoteOpKind::Provider,
            Self::provider_op_capability(op),
            "",
            params,
            Self::provider_timeout(Some(op)),
            Some(check),
            None,
        )
        .await
    }

    pub(crate) async fn request_bound_provider_start(
        self: &Arc<Self>,
        user: &str,
        node: &str,
        session_id: &str,
        mut params: Value,
        dispatch_check: ProviderDispatchCheck,
    ) -> Result<ProviderDispatchCheck, FilesystemRequestError> {
        params["op"] = json!("start-session");
        params["sessionId"] = json!(session_id);
        // Startup, its first turn and any late cleanup belong to one socket generation.
        let client_id = self
            .capability_target(user, node, NodeCapability::Agent)
            .await?;
        let socket = {
            let inner = self.inner.lock().expect("hub state");
            let generation = inner
                .clients
                .get(&client_id)
                .ok_or(FilesystemRequestError::Unavailable)?
                .generation;
            PairedNodeSocket {
                user_id: user.to_owned(),
                node_id: node.to_owned(),
                client_id,
                generation,
            }
        };
        let hub = self.clone();
        let on_socket: ProviderDispatchCheck = Arc::new(move || {
            let current = hub.paired_socket_current(&hub.inner.lock().expect("hub state"), &socket);
            Box::pin(async move { current })
        });
        let check = Self::check_provider_socket(dispatch_check, on_socket.clone());
        self.request_paired_remote_op_with_timeout(
            user,
            node,
            RemoteOpKind::Provider,
            Some(NodeCapability::Agent),
            session_id,
            params,
            Some(crate::providers::remote_cli::START_SESSION_TIMEOUT),
            Some(check),
            None,
        )
        .await?;
        Ok(on_socket)
    }

    pub(crate) fn check_provider_socket(
        check: ProviderDispatchCheck,
        socket: ProviderDispatchCheck,
    ) -> ProviderDispatchCheck {
        Arc::new(move || {
            let (check, socket) = (check.clone(), socket.clone());
            Box::pin(async move { check().await && socket().await })
        })
    }
    pub(crate) async fn request_bound_provider_turn(
        &self,
        user: &str,
        node: &str,
        session_id: &str,
        mut params: Value,
        dispatch_check: ProviderDispatchCheck,
    ) -> Result<Value, FilesystemRequestError> {
        params["op"] = json!("send-turn");
        self.request_paired_remote_op_with_timeout(
            user,
            node,
            RemoteOpKind::Provider,
            Some(NodeCapability::Agent),
            session_id,
            params,
            None,
            Some(dispatch_check),
            None,
        )
        .await
    }

    pub(crate) async fn request_bound_provider_stop(
        &self,
        user: &str,
        node: &str,
        session_id: &str,
        dispatch_check: ProviderDispatchCheck,
    ) -> Result<Value, FilesystemRequestError> {
        self.request_paired_remote_op_with_timeout(
            user,
            node,
            RemoteOpKind::Provider,
            Some(NodeCapability::Agent),
            session_id,
            json!({"op": "stop-session", "sessionId": session_id}),
            Some(crate::providers::remote_cli::STOP_SESSION_TIMEOUT),
            Some(dispatch_check),
            None,
        )
        .await
    }

    async fn request_paired_remote_op(
        &self,
        user: &str,
        node: &str,
        kind: RemoteOpKind,
        capability: Option<NodeCapability>,
        session_id: &str,
        payload: Value,
    ) -> Result<Value, FilesystemRequestError> {
        let timeout = if kind == RemoteOpKind::Provider {
            Self::provider_timeout(payload["op"].as_str())
        } else {
            Some(REMOTE_OP_TIMEOUT)
        };
        self.request_paired_remote_op_with_timeout(
            user, node, kind, capability, session_id, payload, timeout, None, None,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn request_paired_remote_op_with_timeout(
        &self,
        user: &str,
        node: &str,
        kind: RemoteOpKind,
        capability: Option<NodeCapability>,
        session_id: &str,
        mut payload: Value,
        timeout: Option<Duration>,
        dispatch_check: Option<ProviderDispatchCheck>,
        binding: Option<&PairedNodeSocket>,
    ) -> Result<Value, FilesystemRequestError> {
        let request_id = Uuid::new_v4();
        payload["requestId"] = json!(request_id.to_string());
        let background = kind == RemoteOpKind::Tool
            && capability == Some(NodeCapability::Terminal)
            && payload["args"]["isBackground"] == true;
        let watch = if background {
            payload["backgroundId"] = json!(request_id.to_string());
            Some(
                dispatch_check
                    .clone()
                    .ok_or(FilesystemRequestError::Permission)?,
            )
        } else {
            None
        };
        let frame = envelope(kind.request_type(), Some(session_id), payload);
        let request = async {
            let client_id = match capability {
                Some(capability) => self.capability_target(user, node, capability).await?,
                None => self.node_target(user, node).await?,
            };
            let (reply, result) = oneshot::channel();
            let _guard = {
                let mut inner = self.inner.lock().expect("hub state");
                let generation = inner
                    .clients
                    .get(&client_id)
                    .ok_or(FilesystemRequestError::Unavailable)?
                    .generation;
                let socket = PairedNodeSocket {
                    user_id: user.to_owned(),
                    node_id: node.to_owned(),
                    client_id: client_id.clone(),
                    generation,
                };
                if binding.is_some_and(|expected| expected != &socket)
                    || !self.paired_socket_current(&inner, &socket)
                {
                    return Err(FilesystemRequestError::Unavailable);
                }
                if watch.is_some() {
                    let now = tokio::time::Instant::now();
                    inner.remote_background.retain(|_, job| job.expires > now);
                    if inner.remote_background.len() >= MAX_PENDING_REMOTE_OPS
                        || inner
                            .remote_background
                            .values()
                            .filter(|job| job.socket.node_id == node)
                            .count()
                            >= MAX_PENDING_REMOTE_OPS_PER_NODE
                    {
                        return Err(FilesystemRequestError::Busy);
                    }
                }
                if inner.remote_ops.len() >= MAX_PENDING_REMOTE_OPS
                    || inner
                        .remote_ops
                        .values()
                        .filter(|op| op.socket.node_id == node)
                        .take(MAX_PENDING_REMOTE_OPS_PER_NODE)
                        .count()
                        == MAX_PENDING_REMOTE_OPS_PER_NODE
                {
                    return Err(FilesystemRequestError::Busy);
                }
                if !Self::enqueue_client(
                    &mut inner,
                    &client_id,
                    frame,
                    DeliveryScope::RemoteOp {
                        request_id,
                        generation,
                    },
                ) {
                    return Err(FilesystemRequestError::Unavailable);
                }
                if let Some(check) = watch {
                    inner.remote_background.insert(
                        request_id,
                        WatchedCommand {
                            socket: socket.clone(),
                            session_id: session_id.to_owned(),
                            dispatch_check: check,
                            expires: tokio::time::Instant::now() + Duration::from_secs(86_430),
                        },
                    );
                }
                inner.remote_ops.insert(
                    request_id,
                    PendingRemoteOp {
                        socket,
                        capability,
                        reply,
                        kind,
                        session_id: session_id.to_owned(),
                        dispatch_check,
                    },
                );
                RemoteOpGuard {
                    hub: self,
                    request_id,
                }
            };
            result
                .await
                .map_err(|_| FilesystemRequestError::Disconnected)?
        };
        match timeout {
            Some(timeout) => tokio::time::timeout(timeout, request)
                .await
                .map_err(|_| kind.timeout())?,
            None => request.await,
        }
    }

    pub(super) async fn may_deliver_remote_op(&self, client_id: &str, request_id: Uuid) -> bool {
        let check = {
            let inner = self.inner.lock().expect("hub state");
            let Some(pending) = inner.remote_ops.get(&request_id) else {
                return false;
            };
            pending.dispatch_check.clone()
        };
        if let Some(check) = check
            && !check().await
        {
            self.finish_remote_op(request_id, Err(FilesystemRequestError::Unavailable));
            return false;
        }
        self.check_remote_op_socket(client_id, request_id)
            .await
            .is_some()
    }

    pub(super) async fn check_remote_op_socket(
        &self,
        client_id: &str,
        request_id: Uuid,
    ) -> Option<RemoteOpKind> {
        let (socket, kind, capability) = {
            let inner = self.inner.lock().expect("hub state");
            let pending = inner.remote_ops.get(&request_id)?;
            if pending.socket.client_id != client_id {
                return None;
            }
            (pending.socket.clone(), pending.kind, pending.capability)
        };
        let target = match capability {
            Some(capability) => {
                self.capability_target(&socket.user_id, &socket.node_id, capability)
                    .await
            }
            None => self.node_target(&socket.user_id, &socket.node_id).await,
        };
        match target {
            Ok(target)
                if target == client_id && self.current_node(client_id).await == Some(true) =>
            {
                let inner = self.inner.lock().expect("hub state");
                (inner.remote_ops.contains_key(&request_id)
                    && self.paired_socket_current(&inner, &socket))
                .then_some(kind)
            }
            Err(FilesystemRequestError::Permission) => {
                self.finish_remote_op(request_id, Err(FilesystemRequestError::Permission));
                None
            }
            _ => {
                self.finish_remote_op(request_id, Err(FilesystemRequestError::Disconnected));
                None
            }
        }
    }

    fn finish_remote_op(&self, request_id: Uuid, result: Result<Value, FilesystemRequestError>) {
        let mut inner = self.inner.lock().expect("hub state");
        if let Some(pending) = inner.remote_ops.remove(&request_id) {
            let result = if self.paired_socket_current(&inner, &pending.socket) {
                result
            } else {
                Err(FilesystemRequestError::Disconnected)
            };
            let mut result = result;
            if inner.remote_background.contains_key(&request_id) {
                if let Ok(value) = &mut result
                    && value["ok"] == true
                    && value["data"]["watched"] == true
                {
                    value["data"]["backgroundId"] = json!(request_id.to_string());
                } else {
                    inner.remote_background.remove(&request_id);
                }
            }
            let _ = pending.reply.send(result);
        }
    }

    pub(super) async fn receive_remote_op_response(
        &self,
        client_id: &str,
        kind: RemoteOpKind,
        payload: &Value,
    ) {
        let Some(request_id) = payload["requestId"]
            .as_str()
            .and_then(|id| Uuid::parse_str(id).ok())
        else {
            return;
        };
        if kind == RemoteOpKind::Tool {
            if !self.valid_tool_source(client_id, request_id).await {
                return;
            }
        } else if self.check_remote_op_socket(client_id, request_id).await != Some(kind) {
            return;
        }
        self.finish_remote_op(request_id, kind.result(payload));
    }

    async fn valid_tool_source(&self, client_id: &str, request_id: Uuid) -> bool {
        let expected = self
            .inner
            .lock()
            .expect("hub state")
            .remote_ops
            .get(&request_id)
            .is_some_and(|op| op.kind == RemoteOpKind::Tool && op.socket.client_id == client_id);
        expected && self.may_deliver_remote_op(client_id, request_id).await
    }

    /// Forward an owner-scoped frame from a paired node to its owner's browser clients.
    fn relay_paired_node_event_to_owner(
        &self,
        client_id: &str,
        event_type: &str,
        session_id: Option<&str>,
        mut payload: Value,
    ) {
        let mut inner = self.inner.lock().expect("hub state");
        let Some((owner_id, node_id)) = inner.clients.get(client_id).and_then(|client| {
            let node = client.node.as_ref()?;
            Some((node.1.user_id.clone(), node.1.node_id.clone()))
        }) else {
            return;
        };
        if let Some(obj) = payload.as_object_mut() {
            obj.entry("nodeId".to_owned())
                .or_insert_with(|| json!(node_id));
        }
        let frame = envelope(event_type, session_id, payload);
        Self::enqueue_browser_event(&mut inner, &owner_id, session_id, frame);
    }

    pub(super) async fn receive_tool_op_output(&self, client_id: &str, payload: &Value) {
        let Some(request_id) = payload["requestId"]
            .as_str()
            .and_then(|id| Uuid::parse_str(id).ok())
        else {
            return;
        };
        let Some(chunk) = payload["chunk"].as_str().filter(|c| !c.is_empty()) else {
            return;
        };
        if !self.valid_tool_source(client_id, request_id).await {
            return;
        }
        let session_id = {
            let inner = self.inner.lock().expect("hub state");
            let Some(op) = inner.remote_ops.get(&request_id) else {
                return;
            };
            op.session_id.clone()
        };
        self.relay_paired_node_event_to_owner(
            client_id,
            "tool.output",
            Some(&session_id),
            json!({
                "requestId": request_id.to_string(),
                "chunk": chunk,
            }),
        );
    }

    pub(super) async fn receive_remote_tool_background_complete(
        &self,
        client_id: &str,
        payload: &Value,
    ) {
        let Some(id) = payload["backgroundId"]
            .as_str()
            .and_then(|id| Uuid::parse_str(id).ok())
        else {
            return;
        };
        let (socket, check) = {
            let inner = self.inner.lock().expect("hub state");
            let Some(job) = inner.remote_background.get(&id) else {
                return;
            };
            if job.socket.client_id != client_id
                || !self.paired_socket_current(&inner, &job.socket)
                || payload
                    .get("sessionId")
                    .is_some_and(|sid| sid.as_str() != Some(job.session_id.as_str()))
            {
                return;
            }
            (job.socket.clone(), job.dispatch_check.clone())
        };
        let allowed = check().await
            && matches!(self.capability_target(&socket.user_id,&socket.node_id,NodeCapability::Terminal).await,
            Ok(target) if target==client_id)
            && self.current_node(client_id).await == Some(true);
        let session_id = {
            let mut inner = self.inner.lock().expect("hub state");
            let Some(job) = inner.remote_background.remove(&id) else {
                return;
            };
            if !allowed
                || job.expires <= tokio::time::Instant::now()
                || job.socket != socket
                || !self.paired_socket_current(&inner, &socket)
            {
                return;
            }
            job.session_id
        };
        let output = payload["output"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("(no output)");
        self.relay_paired_node_event_to_owner(
            client_id,"tool.result",Some(&session_id),
            json!({"backgroundId":id.to_string(),"exitCode":payload["exitCode"].as_i64(),"output":output}),
        );
    }

    pub(super) async fn receive_remote_provider_event(
        self: &Arc<Self>,
        client_id: &str,
        payload: &Value,
    ) {
        let Some(session_id) = payload["sessionId"].as_str().filter(|id| !id.is_empty()) else {
            return;
        };
        let Some(event) = payload.get("event").filter(|v| !v.is_null()) else {
            return;
        };
        let Some(nodes) = &self.config.nodes else {
            return;
        };
        let Some((credential, identity)) = self
            .inner
            .lock()
            .expect("hub state")
            .clients
            .get(client_id)
            .and_then(|client| client.node.clone())
        else {
            return;
        };
        if !matches!(
            self.capability_target(&identity.user_id, &identity.node_id, NodeCapability::Agent)
                .await,
            Ok(target) if target == client_id
        ) || self.current_node(client_id).await != Some(true)
        {
            return;
        }
        self.deliver_provider_event(&identity.user_id, &identity.node_id, session_id, event);
        let persisted = nodes
            .persist_remote_provider_events(
                client_id.to_owned(),
                credential,
                identity.clone(),
                session_id.to_owned(),
                event.clone(),
            )
            .await;
        for (kind, payload) in persisted.thread_events {
            self.broadcast_user_event(&identity.user_id, envelope(kind, Some(""), payload));
        }
        if nodes.is_registered_socket(&identity.node_id, client_id) {
            self.relay_paired_node_event_to_owner(
                client_id,
                "session.event",
                Some(session_id),
                json!({
                    "sessionId": session_id,
                    "event": event,
                }),
            );
        }
        if let Some(check) = persisted.stop_failed_worker {
            let hub = self.clone();
            let session_id = session_id.to_owned();
            // The socket must finish processing this event before it can read the stop response.
            tokio::spawn(async move {
                let result = hub
                    .request_paired_remote_op_with_timeout(
                        &identity.user_id,
                        &identity.node_id,
                        RemoteOpKind::Provider,
                        Some(NodeCapability::Agent),
                        &session_id,
                        json!({"op": "stop-session", "sessionId": session_id}),
                        Some(crate::providers::remote_cli::STOP_SESSION_TIMEOUT),
                        Some(check),
                        None,
                    )
                    .await;
                if result.is_err() {
                    eprintln!("Could not clean up failed paired provider session");
                }
            });
        }
    }

    /// Send a typed UI command to authenticated browser clients belonging to `user_id`.
    pub(crate) fn send_ui_command(&self, user_id: &str, session_id: Option<&str>, command: Value) {
        let mut inner = self.inner.lock().expect("hub state");
        let frame = envelope("ui.command", session_id.or(Some("")), command);
        Self::enqueue_browser_event(&mut inner, user_id, session_id, frame);
    }

    // Keep source lookup and queuing under one lock. Browsers without a
    // selected chat may receive events for any chat belonging to this user.
    fn enqueue_browser_event(
        inner: &mut HubInner,
        user_id: &str,
        session_id: Option<&str>,
        frame: Value,
    ) {
        let session = session_id.filter(|id| !id.is_empty());
        let targets: Vec<_> = inner
            .clients
            .iter()
            .filter(|(_, client)| {
                client.node.is_none()
                    && Self::credential_current(client)
                    && client.user_id.as_deref() == Some(user_id)
                    && (session.is_none()
                        || client.session_id.is_none()
                        || client.session_id.as_deref() == session)
            })
            .map(|(id, client)| (id.clone(), client.generation))
            .collect();
        for (target_id, generation) in targets {
            Self::enqueue_client(
                inner,
                &target_id,
                frame.clone(),
                DeliveryScope::Unscoped {
                    generation,
                    requires_auth: true,
                },
            );
        }
    }

    pub(super) fn receive_architecture_render_result(&self, client_id: &str, payload: &Value) {
        let Some(request_id) = payload["requestId"].as_str().filter(|id| !id.is_empty()) else {
            return;
        };
        let mut inner = self.inner.lock().expect("hub state");
        let Some(user_id) = inner.clients.get(client_id).and_then(|client| {
            Self::credential_current(client)
                .then(|| client.user_id.clone())
                .flatten()
        }) else {
            return;
        };
        let matches_owner = inner
            .architecture_renders
            .get(request_id)
            .is_some_and(|(owner, _)| owner == &user_id);
        if matches_owner && let Some((_, reply)) = inner.architecture_renders.remove(request_id) {
            let outcome = if payload["ok"].as_bool() == Some(true) {
                Ok(())
            } else {
                Err(payload["error"]
                    .as_str()
                    .unwrap_or("Architecture render failed")
                    .to_owned())
            };
            let _ = reply.send(outcome);
        }
    }

    pub(super) async fn send_browser_snapshot(&self, client_id: &str, session_id: Option<&str>) {
        let Some((owner, generation)) = self.user_connection(client_id) else {
            return;
        };
        let mut sessions = Vec::new();
        if let Some(registry) = &self.config.surfaces {
            for (surface, recorded_owner) in registry.list_with_owners() {
                if surface.kind() != "browser" {
                    continue;
                }
                if recorded_owner.as_deref() == Some(owner.as_str()) {
                    sessions.push(surface.snapshot());
                }
            }
        }
        let frame = envelope(
            "browser.updated",
            session_id.or(Some("")),
            json!({ "sessions": sessions }),
        );
        let mut inner = self.inner.lock().expect("hub state");
        Self::enqueue_client(
            &mut inner,
            client_id,
            frame,
            DeliveryScope::Unscoped {
                generation,
                requires_auth: true,
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::WsHub;

    #[test]
    fn provider_ops_require_agent_only_for_agent_execution() {
        for op in ["start-session", "send-turn", "stop-session", "update"] {
            assert_eq!(
                WsHub::provider_op_capability(op),
                Some(crate::services::node_permissions::NodeCapability::Agent),
                "{op}"
            );
        }
        for op in [
            "list-models",
            "auth-status",
            "start-login",
            "login-input",
            "logout",
            "account",
        ] {
            assert_eq!(WsHub::provider_op_capability(op), None, "{op}");
        }
    }
}
