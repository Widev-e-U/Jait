//! Paired-node remote operation relay (`terminal.op-*`, `tool.op-*`, `provider.op-*`)
//! and owner-scoped streaming/event forwarding (`terminal.output`, `terminal.exit`,
//! `tool.op-output`, `tool.background-complete`, `provider.event`).
use super::{DeliveryScope, FilesystemRequestError, PairedNodeSocket, WsHub, envelope};
use crate::execution::process_runner::ProcessCancellation;
use crate::providers::remote_cli::{
    OperationFuture, RemoteEventHandler, RemoteProviderTransport, Unsubscribe,
};
use crate::services::node_permissions::NodeCapability;
use serde_json::{Value, json};
use std::{
    collections::hash_map::Entry,
    sync::{Arc, Weak},
    time::Duration,
};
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
    pub(super) capability: NodeCapability,
    pub(super) reply: oneshot::Sender<Result<Value, FilesystemRequestError>>,
    pub(super) kind: RemoteOpKind,
    pub(super) session_id: String,
}

pub(super) struct RemoteProviderSubscription {
    pub(super) socket: PairedNodeSocket,
    handler: RemoteEventHandler,
    lifetime: ProcessCancellation,
}

impl Drop for RemoteProviderSubscription {
    fn drop(&mut self) {
        self.lifetime.cancel();
    }
}

struct PairedProviderTransport {
    hub: Weak<WsHub>,
    socket: PairedNodeSocket,
}

impl RemoteProviderTransport for PairedProviderTransport {
    fn providers(&self, node: &str) -> Option<Vec<String>> {
        let hub = self.hub.upgrade()?;
        let inner = hub.inner.lock().expect("hub state");
        if self.socket.node_id != node || !hub.paired_socket_current(&inner, &self.socket) {
            return None;
        }
        hub.config
            .nodes
            .as_ref()?
            .paired_node(node, &self.socket.client_id)
            .map(|state| state.capabilities.providers)
    }

    fn operation<'a>(
        &'a self,
        node: &'a str,
        operation: &'a str,
        mut params: Value,
        timeout: Duration,
    ) -> OperationFuture<'a> {
        Box::pin(async move {
            let unavailable = || "Remote provider device is unavailable".to_owned();
            let hub = self.hub.upgrade().ok_or_else(unavailable)?;
            if node != self.socket.node_id || !params.is_object() {
                return Err(unavailable());
            }
            params["op"] = json!(operation);
            let session_id = params["sessionId"].as_str().unwrap_or_default().to_owned();
            hub.request_paired_remote_op_with_timeout(
                &self.socket.user_id,
                node,
                RemoteOpKind::Provider,
                NodeCapability::Agent,
                &session_id,
                params,
                timeout,
                Some(&self.socket),
            )
            .await
            .map_err(|error| match error {
                FilesystemRequestError::Unavailable => unavailable(),
                FilesystemRequestError::Permission => "Remote device has no Agent grant".into(),
                FilesystemRequestError::Busy => "Remote device is busy".into(),
                other => other.message(node),
            })
        })
    }

    fn subscribe(
        &self,
        session_id: &str,
        handler: RemoteEventHandler,
        lifetime: ProcessCancellation,
    ) -> Result<Unsubscribe, String> {
        let unavailable = || "Remote provider device is unavailable".to_owned();
        let hub = self.hub.upgrade().ok_or_else(unavailable)?;
        let mut inner = hub.inner.lock().expect("hub state");
        if !hub.paired_socket_current(&inner, &self.socket) {
            return Err(unavailable());
        }
        let Entry::Vacant(entry) = inner.provider_subscriptions.entry(session_id.to_owned()) else {
            return Err("Remote provider session is already subscribed".into());
        };
        entry.insert(RemoteProviderSubscription {
            socket: self.socket.clone(),
            handler,
            lifetime,
        });
        let hub = self.hub.clone();
        let session_id = session_id.to_owned();
        Ok(Box::new(move || {
            if let Some(hub) = hub.upgrade() {
                hub.inner
                    .lock()
                    .expect("hub state")
                    .provider_subscriptions
                    .remove(&session_id);
            }
        }))
    }
}

struct RemoteOpGuard<'a> {
    hub: &'a WsHub,
    request_id: Uuid,
}

impl Drop for RemoteOpGuard<'_> {
    fn drop(&mut self) {
        let mut inner = self.hub.inner.lock().expect("hub state");
        inner.remote_ops.remove(&self.request_id);
    }
}

pub(crate) fn capability_for_tool(tool: &str) -> NodeCapability {
    if tool == "computer.observe" {
        NodeCapability::Screen
    } else if tool.starts_with("computer.") {
        NodeCapability::Input
    } else if tool.starts_with("terminal.") || tool == "jait.terminal" || tool == "execute" {
        NodeCapability::Terminal
    } else if tool.starts_with("file.") || tool.starts_with("fs.") {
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

    pub(crate) async fn remote_provider_transport(
        self: &Arc<Self>,
        user: &str,
        node: &str,
    ) -> Result<Arc<dyn RemoteProviderTransport>, FilesystemRequestError> {
        let client_id = self
            .capability_target(user, node, NodeCapability::Agent)
            .await?;
        let inner = self.inner.lock().expect("hub state");
        let client = inner
            .clients
            .get(&client_id)
            .ok_or(FilesystemRequestError::Unavailable)?;
        let socket = PairedNodeSocket {
            user_id: user.to_owned(),
            node_id: node.to_owned(),
            client_id,
            generation: client.generation,
        };
        if !self.paired_socket_current(&inner, &socket) {
            return Err(FilesystemRequestError::Unavailable);
        }
        Ok(Arc::new(PairedProviderTransport {
            hub: Arc::downgrade(self),
            socket,
        }))
    }

    pub(crate) async fn request_terminal_op(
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
        self.request_paired_remote_op(
            user,
            node,
            RemoteOpKind::Terminal,
            NodeCapability::Terminal,
            "",
            params,
        )
        .await
    }

    pub(crate) async fn request_tool_op(
        &self,
        user: &str,
        node: &str,
        tool: &str,
        args: Value,
        session_id: &str,
        project_root: Option<&str>,
    ) -> Result<Value, FilesystemRequestError> {
        self.request_tool_op_with_timeout(
            user,
            node,
            tool,
            args,
            session_id,
            project_root,
            REMOTE_OP_TIMEOUT,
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
            capability,
            session_id,
            payload,
            timeout,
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
            NodeCapability::Agent,
            &session_id,
            params,
        )
        .await
    }

    async fn request_paired_remote_op(
        &self,
        user: &str,
        node: &str,
        kind: RemoteOpKind,
        capability: NodeCapability,
        session_id: &str,
        payload: Value,
    ) -> Result<Value, FilesystemRequestError> {
        let timeout = if kind == RemoteOpKind::Provider && payload["op"] == "update" {
            Duration::from_millis(crate::services::provider_updates::UPDATE_TIMEOUT_MS)
        } else {
            REMOTE_OP_TIMEOUT
        };
        self.request_paired_remote_op_with_timeout(
            user, node, kind, capability, session_id, payload, timeout, None,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn request_paired_remote_op_with_timeout(
        &self,
        user: &str,
        node: &str,
        kind: RemoteOpKind,
        capability: NodeCapability,
        session_id: &str,
        mut payload: Value,
        timeout: Duration,
        bound_socket: Option<&PairedNodeSocket>,
    ) -> Result<Value, FilesystemRequestError> {
        let request_id = Uuid::new_v4();
        payload["requestId"] = json!(request_id.to_string());
        let frame = envelope(kind.request_type(), Some(session_id), payload);
        tokio::time::timeout(timeout, async {
            let client_id = self.capability_target(user, node, capability).await?;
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
                if bound_socket.is_some_and(|expected| expected != &socket)
                    || !self.paired_socket_current(&inner, &socket)
                {
                    return Err(FilesystemRequestError::Unavailable);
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
                inner.remote_ops.insert(
                    request_id,
                    PendingRemoteOp {
                        socket,
                        capability,
                        reply,
                        kind,
                        session_id: session_id.to_owned(),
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
        })
        .await
        .map_err(|_| kind.timeout())?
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
        match self
            .capability_target(&socket.user_id, &socket.node_id, capability)
            .await
        {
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
        if self.check_remote_op_socket(client_id, request_id).await == Some(kind) {
            self.finish_remote_op(request_id, kind.result(payload));
        }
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
        let targets: Vec<(String, u64)> = inner
            .clients
            .iter()
            .filter(|(_, client)| {
                client.node.is_none()
                    && Self::credential_current(client)
                    && client.user_id.as_deref() == Some(owner_id.as_str())
                    && match session_id.filter(|s| !s.is_empty()) {
                        Some(sid) => {
                            client.session_id.is_none() || client.session_id.as_deref() == Some(sid)
                        }
                        None => true,
                    }
            })
            .map(|(id, client)| (id.clone(), client.generation))
            .collect();
        for (target_id, generation) in targets {
            Self::enqueue_client(
                &mut inner,
                &target_id,
                frame.clone(),
                DeliveryScope::Unscoped {
                    generation,
                    requires_auth: true,
                },
            );
        }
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
        if self.check_remote_op_socket(client_id, request_id).await != Some(RemoteOpKind::Tool) {
            return;
        }
        let session_id = {
            let inner = self.inner.lock().expect("hub state");
            inner
                .remote_ops
                .get(&request_id)
                .map(|op| op.session_id.clone())
                .unwrap_or_default()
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

    pub(super) fn receive_remote_terminal_output(&self, client_id: &str, payload: &Value) {
        let Some(terminal_id) = payload["terminalId"].as_str().filter(|id| !id.is_empty()) else {
            return;
        };
        let Some(data) = payload["data"].as_str().filter(|d| !d.is_empty()) else {
            return;
        };
        self.relay_paired_node_event_to_owner(
            client_id,
            "terminal.output",
            Some(""),
            json!({
                "terminalId": terminal_id,
                "data": data,
            }),
        );
    }

    pub(super) fn receive_remote_terminal_exit(&self, client_id: &str, payload: &Value) {
        let Some(terminal_id) = payload["terminalId"].as_str().filter(|id| !id.is_empty()) else {
            return;
        };
        self.relay_paired_node_event_to_owner(
            client_id,
            "terminal.exit",
            Some(""),
            json!({
                "terminalId": terminal_id,
                "exitCode": payload.get("exitCode").cloned().unwrap_or(Value::Null),
                "signal": payload.get("signal").cloned().unwrap_or(Value::Null),
            }),
        );
    }

    pub(super) fn receive_remote_tool_background_complete(&self, client_id: &str, payload: &Value) {
        let Some(background_id) = payload["backgroundId"].as_str().filter(|id| !id.is_empty())
        else {
            return;
        };
        let session_id = payload
            .get("sessionId")
            .and_then(Value::as_str)
            .unwrap_or("");
        self.relay_paired_node_event_to_owner(
            client_id,
            "tool.result",
            Some(session_id),
            json!({
                "backgroundId": background_id,
                "exitCode": payload.get("exitCode").cloned().unwrap_or(Value::Null),
                "output": payload.get("output").and_then(Value::as_str).unwrap_or("(no output)"),
            }),
        );
    }

    pub(super) async fn receive_remote_provider_event(&self, client_id: &str, payload: &Value) {
        let Some(session_id) = payload["sessionId"].as_str().filter(|id| !id.is_empty()) else {
            return;
        };
        let Some(event) = payload.get("event").filter(|v| !v.is_null()) else {
            return;
        };
        let socket = {
            let inner = self.inner.lock().expect("hub state");
            let Some(client) = inner.clients.get(client_id) else {
                return;
            };
            let Some((_, identity)) = &client.node else {
                return;
            };
            PairedNodeSocket {
                user_id: identity.user_id.clone(),
                node_id: identity.node_id.clone(),
                client_id: client_id.to_owned(),
                generation: client.generation,
            }
        };
        if !matches!(
            self.capability_target(&socket.user_id, &socket.node_id, NodeCapability::Agent)
                .await,
            Ok(target) if target == client_id
        ) || self.current_node(client_id).await != Some(true)
        {
            return;
        }
        let adapter_event = {
            let inner = self.inner.lock().expect("hub state");
            if !self.paired_socket_current(&inner, &socket) {
                return;
            }
            inner
                .provider_subscriptions
                .get(session_id)
                .map(|subscription| {
                    (subscription.socket == socket).then(|| subscription.handler.clone())
                })
        };
        if let Some(handler) = adapter_event {
            if let Some(handler) = handler {
                handler(session_id, event.clone());
            }
            return;
        }
        let frame = envelope(
            "session.event",
            Some(session_id),
            json!({"sessionId": session_id, "event": event, "nodeId": socket.node_id}),
        );
        self.fan_out_scoped(frame, |client| {
            (client.node.is_none()
                && client.user_id.as_deref() == Some(socket.user_id.as_str())
                && client
                    .session_id
                    .as_deref()
                    .is_none_or(|bound| bound == session_id))
            .then(|| DeliveryScope::OwnerSessions {
                user_id: socket.user_id.clone(),
                session_ids: vec![session_id.to_owned()],
                generation: client.generation,
            })
        });
    }

    /// Send a typed UI command to authenticated browser clients belonging to `user_id`.
    pub(crate) fn send_ui_command(&self, user_id: &str, session_id: Option<&str>, command: Value) {
        let mut inner = self.inner.lock().expect("hub state");
        let frame = envelope("ui.command", session_id.or(Some("")), command);
        let targets: Vec<(String, u64)> = inner
            .clients
            .iter()
            .filter(|(_, client)| {
                client.node.is_none()
                    && Self::credential_current(client)
                    && client.user_id.as_deref() == Some(user_id)
                    && match session_id.filter(|s| !s.is_empty()) {
                        Some(sid) => {
                            client.session_id.is_none() || client.session_id.as_deref() == Some(sid)
                        }
                        None => true,
                    }
            })
            .map(|(id, client)| (id.clone(), client.generation))
            .collect();
        for (target_id, generation) in targets {
            Self::enqueue_client(
                &mut inner,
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
