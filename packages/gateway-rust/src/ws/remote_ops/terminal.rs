//! A remote terminal belongs to one authorized paired connection for its
//! entire lifetime. In particular already queued input cannot follow a
//! reconnect, even when the new connection has the same owner and node ID.
use super::{FilesystemRequestError, NodeCapability, PairedNodeSocket, RemoteOpKind, WsHub};
use crate::{
    surfaces::{
        registry::{Surface, SurfaceState},
        remote_terminal::{RemoteTerminalSurface, RemoteTerminalSurfaceOptions},
    },
    ws::{TerminalOpFuture, WsControlPlane},
};
use serde_json::{Value, json};
use std::{
    sync::{Arc, Weak},
    time::Duration,
};
use tokio::sync::{mpsc, oneshot};

const INPUT_TIMEOUT: Duration = Duration::from_secs(5);
const BACKLOG: usize = 64;
const MAX_INPUT_BYTES: usize = 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Operation {
    Start,
    Input,
    Resize,
    Stop,
}
impl Operation {
    fn name(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Input => "input",
            Self::Resize => "resize",
            Self::Stop => "stop",
        }
    }
}

struct Binding {
    hub: Weak<WsHub>,
    socket: PairedNodeSocket,
    grant: tokio::sync::watch::Receiver<()>,
    terminal: Weak<RemoteTerminalSurface>,
    authority: Option<crate::ws::ProviderDispatchCheck>,
    id: String,
}
impl Binding {
    fn connected(&self) -> bool {
        self.hub.upgrade().is_some_and(|hub| {
            let inner = hub.inner.lock().expect("hub state");
            !self.grant.has_changed().unwrap_or(true)
                && hub.paired_socket_current(&inner, &self.socket)
        })
    }

    fn current(&self, op: Operation) -> bool {
        if !self.connected() {
            return false;
        }
        // A cancelled or failed start can need cleanup after the reservation
        // has been withdrawn. Stop always addresses our original socket and ID.
        if op == Operation::Stop {
            return true;
        }
        let Some(hub) = self.hub.upgrade() else {
            return false;
        };
        let Some(registry) = &hub.config.surfaces else {
            return false;
        };
        let Some(terminal) = self.terminal.upgrade() else {
            return false;
        };
        let registered = if op == Operation::Start {
            if terminal.state() != SurfaceState::Starting {
                return false;
            }
            registry.surface(&self.id)
        } else {
            if terminal.state() != SurfaceState::Running {
                return false;
            }
            registry
                .surface_with_owner(&self.id)
                .and_then(|(surface, owner)| {
                    (owner.as_deref() == Some(&self.socket.user_id)).then_some(surface)
                })
        };
        registered.is_some_and(|surface| {
            Arc::ptr_eq(
                &surface,
                &(terminal as crate::surfaces::registry::SurfaceRef),
            )
        })
    }

    async fn dispatch(
        self: &Arc<Self>,
        op: Operation,
        mut args: Value,
        timeout: Duration,
    ) -> Result<Value, String> {
        let unavailable = || "Remote terminal is no longer available".to_owned();
        if !self.current(op) {
            return Err(unavailable());
        }
        let hub = self.hub.upgrade().ok_or_else(unavailable)?;
        args["op"] = json!(op.name());
        let target = self.clone();
        let reply = hub
            .request_paired_remote_op_with_timeout(
                &self.socket.user_id,
                &self.socket.node_id,
                RemoteOpKind::Terminal,
                Some(NodeCapability::Terminal),
                "",
                args,
                Some(timeout),
                Some(Arc::new(move || {
                    let target = target.clone();
                    Box::pin(async move {
                        if op != Operation::Stop
                            && let Some(check) = &target.authority
                            && !check().await
                        {
                            return false;
                        }
                        target.current(op)
                    })
                })),
                Some(&self.socket),
            )
            .await
            .map_err(|e| e.message(&self.socket.node_id))?;
        if !reply.is_object()
            || reply["ok"] == false
            || ["terminalId", "id"].iter().any(|key| {
                reply
                    .get(*key)
                    .is_some_and(|id| id.as_str() != Some(&self.id))
            })
        {
            return Err("Invalid remote terminal response".into());
        }
        Ok(reply)
    }
}

struct Input {
    op: Operation,
    args: Value,
    reply: Option<oneshot::Sender<Result<Value, String>>>,
}

struct Link {
    binding: Arc<Binding>,
    writer: mpsc::Sender<Input>,
}
impl Link {
    fn validate(&self, node: &str, args: &Value) -> Result<(), String> {
        if self.binding.socket.node_id != node
            || args["terminalId"].as_str() != Some(&self.binding.id)
        {
            return Err("Remote terminal binding changed".into());
        }
        Ok(())
    }
    fn enqueue(
        &self,
        op: &str,
        args: Value,
        reply: Option<oneshot::Sender<Result<Value, String>>>,
    ) -> Result<(), String> {
        let op = match op {
            "input"
                if args["data"]
                    .as_str()
                    .is_some_and(|s| s.len() <= MAX_INPUT_BYTES) =>
            {
                Operation::Input
            }
            "resize" => Operation::Resize,
            _ => return Err("Invalid remote terminal input".into()),
        };
        if !self.binding.current(op) {
            return Err("Remote terminal is unavailable".into());
        }
        self.writer
            .try_send(Input { op, args, reply })
            .map_err(|_| "Remote terminal input is unavailable or full".to_owned())
    }
}
impl WsControlPlane for Link {
    fn accepts_terminal_source(&self, client: &str) -> bool {
        self.binding.socket.client_id == client && self.binding.connected()
    }
    fn proxy_terminal_op<'a>(
        &'a self,
        node: &'a str,
        op: &'a str,
        args: Value,
        timeout: Duration,
    ) -> TerminalOpFuture<'a> {
        Box::pin(async move {
            self.validate(node, &args)?;
            match op {
                "start" => self.binding.dispatch(Operation::Start, args, timeout).await,
                "stop" => self.binding.dispatch(Operation::Stop, args, timeout).await,
                _ => {
                    let (tx, rx) = oneshot::channel();
                    self.enqueue(op, args, Some(tx))?;
                    tokio::time::timeout(timeout, rx)
                        .await
                        .map_err(|_| "Remote terminal input timed out")?
                        .map_err(|_| "Remote terminal disconnected")?
                }
            }
        })
    }
    fn send_terminal_op(&self, node: &str, op: &str, args: Value) -> Result<(), String> {
        self.validate(node, &args)?;
        self.enqueue(op, args, None)
    }
}

impl WsHub {
    /// Wake even idle terminal workers under the same lock as grant changes
    /// and enqueue a restricted notification before any new grants can admit
    /// more work. This never dispatches a terminal operation without a grant.
    pub(in crate::ws) fn invalidate_device_terminals(
        inner: &mut crate::ws::HubInner,
        node: &str,
        keep: Option<&str>,
    ) {
        let affected = inner
            .clients
            .values()
            .filter_map(|client| {
                let identity = &client.node.as_ref()?.1;
                if identity.node_id != node
                    || keep == Some(&client.id)
                    || !Self::credential_current(client)
                    || (client.terminal_grant.receiver_count() == 0
                        && !inner.remote_ops.values().any(|op| {
                            op.socket.client_id == client.id
                                && op.capability == Some(NodeCapability::Terminal)
                        })
                        && !inner
                            .remote_background
                            .values()
                            .any(|job| job.socket.client_id == client.id))
                {
                    return None;
                }
                client.terminal_grant.send_replace(());
                Some((client.id.clone(), client.generation))
            })
            .collect::<Vec<_>>();
        for (client, generation) in affected {
            // The device sees only the loss of its own terminal permission.
            // A full outbound queue disconnects it, which also closes PTYs.
            let event = super::envelope(
                "nodes.permissions",
                None,
                json!({"nodes":[{"id":node,"permissions":{"terminal":false}}]}),
            );
            Self::enqueue_client(
                inner,
                &client,
                event,
                super::DeliveryScope::Unscoped {
                    generation,
                    requires_auth: true,
                },
            );
        }
    }

    pub(crate) async fn paired_terminal(
        self: &Arc<Self>,
        owner: &str,
        node: &str,
        id: &str,
        options: RemoteTerminalSurfaceOptions,
        authority: Option<crate::ws::ProviderDispatchCheck>,
    ) -> Result<Arc<RemoteTerminalSurface>, FilesystemRequestError> {
        let client_id = self
            .capability_target(owner, node, NodeCapability::Terminal)
            .await?;
        let (socket, connection, mut revoked) = {
            let inner = self.inner.lock().expect("hub state");
            let client = inner
                .clients
                .get(&client_id)
                .ok_or(FilesystemRequestError::Unavailable)?;
            let socket = PairedNodeSocket {
                user_id: owner.into(),
                node_id: node.into(),
                client_id,
                generation: client.generation,
            };
            if !self.paired_socket_current(&inner, &socket) {
                return Err(FilesystemRequestError::Unavailable);
            }
            (
                socket,
                client.outbound.clone(),
                client.terminal_grant.subscribe(),
            )
        };
        let (writer, mut queue) = mpsc::channel::<Input>(BACKLOG);
        let surface = Arc::new_cyclic(|weak| {
            let binding = Arc::new(Binding {
                hub: Arc::downgrade(self),
                socket,
                grant: revoked.clone(),
                terminal: weak.clone(),
                authority,
                id: id.to_owned(),
            });
            let link = Arc::new(Link {
                binding: binding.clone(),
                writer,
            });
            let mut shutdown = self.shutdown_receiver();
            tokio::spawn(async move {
                loop {
                    let input = tokio::select! {biased;
                        _=shutdown.recv()=>break,
                        _=revoked.changed()=>break,
                        ()=connection.closed()=>break,
                        next=queue.recv()=>match next{Some(v)=>v,None=>return},
                    };
                    if input.reply.as_ref().is_some_and(oneshot::Sender::is_closed) {
                        continue;
                    }
                    // Serialize writes so that a pasted command cannot overtake preceding input.
                    let result = binding.dispatch(input.op, input.args, INPUT_TIMEOUT).await;
                    let failed = result.is_err();
                    if let Some(reply) = input.reply {
                        let _ = reply.send(result);
                    }
                    if failed {
                        // A revoked session may still have a live shell on an
                        // otherwise authorized device. Stop only that instance.
                        if let Some(terminal) = binding.terminal.upgrade() {
                            let _ = terminal.stop(Some("terminal input refused".into())).await;
                        }
                        break;
                    }
                }
                if let Some(terminal) = binding.terminal.upgrade()
                    && matches!(
                        terminal.state(),
                        SurfaceState::Starting | SurfaceState::Running
                    )
                {
                    terminal.ingest_exit(None, Some("disconnected"));
                }
            });
            RemoteTerminalSurface::new(id, link, node, options)
        });
        Ok(surface)
    }

    /// The node can emit output before the start acknowledgment. A pending
    /// surface buffers it, but only committed owners may subscribe or replay it.
    async fn terminal_event_source(
        &self,
        client: &str,
        id: &str,
    ) -> Option<Arc<RemoteTerminalSurface>> {
        let registry = self.config.surfaces.as_ref()?;
        let surface = registry.surface(id)?;
        let erased: Arc<dyn std::any::Any + Send + Sync> = surface;
        let terminal = erased.downcast::<RemoteTerminalSurface>().ok()?;
        if !terminal.accepts_source(client) {
            return None;
        }
        let owner = {
            let inner = self.inner.lock().expect("hub state");
            inner.clients.get(client)?.node.as_ref()?.1.user_id.clone()
        };
        if self
            .capability_target(&owner, terminal.node_id(), NodeCapability::Terminal)
            .await
            .ok()?
            .as_str()
            != client
            || !terminal.accepts_source(client)
        {
            return None;
        }
        let current = registry.surface(id)?;
        let expected: crate::surfaces::registry::SurfaceRef = terminal.clone();
        Arc::ptr_eq(&current, &expected).then_some(terminal)
    }

    pub(in crate::ws) async fn receive_remote_terminal_event(
        &self,
        client: &str,
        payload: &Value,
        exit: bool,
    ) {
        let Some(id) = payload["terminalId"].as_str() else {
            return;
        };
        let Some(terminal) = self.terminal_event_source(client, id).await else {
            return;
        };
        let (kind, frame) = if exit {
            let code = payload["exitCode"]
                .as_i64()
                .and_then(|n| i32::try_from(n).ok());
            let signal = match &payload["signal"] {
                Value::Number(n) => json!(n),
                Value::String(s) if s.len() <= 64 && !s.chars().any(char::is_control) => json!(s),
                _ => Value::Null,
            };
            let name = match &signal {
                Value::String(s) => Some(s.clone()),
                Value::Number(n) => Some(n.to_string()),
                _ => None,
            };
            terminal.ingest_exit(code, name.as_deref());
            (
                "terminal.exit",
                json!({"terminalId":id,"exitCode":code,"signal":signal}),
            )
        } else {
            let Some(data) = payload["data"].as_str().filter(|s| !s.is_empty()) else {
                return;
            };
            let data = terminal.ingest_redacted_output(data);
            if data.is_empty() {
                return;
            }
            ("terminal.output", json!({"terminalId":id,"data":data}))
        };
        if let Some(registry) = self.config.surfaces.as_ref()
            && registry.surface_with_owner(id).is_some_and(|(current, _)| {
                Arc::ptr_eq(
                    &current,
                    &(terminal.clone() as crate::surfaces::registry::SurfaceRef),
                )
            })
        {
            let session = terminal.session_id();
            self.relay_paired_node_event_to_owner(
                client,
                kind,
                session.as_deref().filter(|id| *id != "default"),
                frame,
            );
        }
    }
}
