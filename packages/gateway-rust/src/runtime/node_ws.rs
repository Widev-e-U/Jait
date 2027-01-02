//! Node capability grants over the WebSocket (`nodes.list`, `nodes.get`, `nodes.update-permissions`,
//! `nodes.forget`).
//!
//! The persisted nodes and their deny-by-default grants are overlaid with the live registry. Paired nodes
//! can register through `node.hello`. The gateway advertises the reference `Gateway (<hostname>)`
//! identity. The gateway's grants can only be changed by the gateway's
//! owner (the first account); any other node can only be managed by the owner of its credential. A failed
//! lookup denies.
use crate::{
    db::worker::{DatabaseError, DatabaseWorker, OperationError},
    routes::update::{NodeUpdateDirectory, UpdateNode},
    services::{
        node_credentials::{NodeCredentialsService, NodeIdentity},
        node_permissions::{
            NodeCapability, NodeHello, NodePermissionRecord, NodePermissions,
            NodePermissionsService, PairedNodeReservation,
        },
        node_state_manager::{
            CapabilityUpdate, FilesystemRegistration, NODE_PROTOCOL_VERSION, NodeLifecycle,
            NodePlatform, NodeRegistrySnapshot, NodeRole, NodeState, NodeStateManager,
            NodeSurfaceType, UpsertNodeInput,
        },
        users::UserService,
    },
    ws::{
        NodeForget, NodeRegistrationAuthority, NodeUpdateError, NodeUpdateTarget,
        RemoteProviderEventResult, WsNodeControl,
    },
};
use futures_util::future::BoxFuture;
use rusqlite::{Connection, Transaction, TransactionBehavior, params};
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, HashSet},
    sync::{Arc, Mutex},
};
use tokio::runtime::Handle;

mod topology;

pub const GATEWAY_NODE_ID: &str = "gateway";

/// Choose from the owner's visible devices in their original order. A match
/// is a routing hint only. The caller still checks grants at dispatch.
pub(crate) fn select_provider_node(
    nodes: &[Value],
    directory: &str,
    pinned: Option<&str>,
    supports: impl Fn(&[Value]) -> bool,
) -> Option<String> {
    let windows = crate::providers::paired_mcp::has_windows_root(directory);
    nodes.iter().find_map(|node| {
        let id = node["id"].as_str()?;
        if id.is_empty()
            || id == GATEWAY_NODE_ID
            || node["isGateway"] == true
            || pinned.is_some_and(|target| target != id)
            || (windows && node["platform"] != "windows")
        {
            return None;
        }
        let providers = node["providers"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        supports(providers).then(|| id.to_owned())
    })
}

/// Capabilities the reference reports for a node that is not connected.
fn empty_capabilities() -> Value {
    json!({"providers": [], "surfaces": [], "tools": [], "screenShare": false, "voice": false, "preview": false})
}

pub struct ComposedNodes {
    worker: DatabaseWorker,
    runtime: Handle,
    registry: Arc<Mutex<NodeStateManager>>,
}

impl ComposedNodes {
    /// `hostname` and `platform` are the gateway's own, as the filesystem routes advertise them.
    pub fn new(
        worker: DatabaseWorker,
        runtime: Handle,
        hostname: &str,
        platform: NodePlatform,
    ) -> Self {
        let mut registry = NodeStateManager::default();
        registry.upsert_node(UpsertNodeInput {
            id: GATEWAY_NODE_ID.into(),
            name: format!("Gateway ({hostname})"),
            platform,
            role: NodeRole::Gateway,
            client_id: GATEWAY_NODE_ID.into(),
            is_gateway: Some(true),
            protocol_version: None,
            app_version: None,
            capabilities: Some(CapabilityUpdate {
                providers: Some(Vec::new()),
                surfaces: Some(vec![NodeSurfaceType::Filesystem]),
                ..Default::default()
            }),
        });
        Self {
            worker,
            runtime,
            registry: Arc::new(Mutex::new(registry)),
        }
    }

    /// Runs a job on the database worker from a blocking thread.
    fn database<T: Send + 'static>(
        &self,
        job: impl FnOnce(&Connection) -> Result<T, OperationError> + Send + 'static,
    ) -> Result<T, String> {
        self.runtime
            .block_on(self.worker.run(job))
            .map_err(|error| error.to_string())
    }

    pub(crate) async fn filesystem_nodes(
        &self,
        owner: String,
    ) -> Result<Vec<Value>, DatabaseError> {
        let registry = self.registry.clone();
        self.worker
            .run(move |db| {
                let registrations = registry
                    .lock()
                    .map_err(|_| "node registry lock poisoned")?
                    .filesystem_registrations(&owner);
                let credentials = NodeCredentialsService::new(Some(db));
                let mut visible = Vec::new();
                for (hash, node) in registrations {
                    if credentials
                        .resolve_active_hash(&hash)?
                        .is_some_and(|identity| {
                            identity.user_id == owner
                                && Some(identity.node_id.as_str()) == node["id"].as_str()
                        })
                    {
                        visible.push(node);
                    }
                }
                Ok(visible)
            })
            .await
    }

    pub(crate) async fn resource_workers(
        &self,
        owner: String,
    ) -> Result<Vec<Value>, DatabaseError> {
        let registry = self.registry.clone();
        self.worker
            .run(move |db| {
                let registry = registry.lock().map_err(|_| "node registry lock poisoned")?;
                let credentials = NodeCredentialsService::new(Some(db));
                let permissions = NodePermissionsService::new(Some(db));
                let mut workers = Vec::new();
                for node in registry.list_nodes().into_iter().filter(|node| {
                    node.role == NodeRole::Desktop
                        && node.platform == NodePlatform::Windows
                        && node.lifecycle == NodeLifecycle::Ready
                        && node.capabilities.tools.iter().any(|tool| tool == "resource.worker")
                }) {
                    let Some((_, hash)) = registry.filesystem_socket(&node.id, &owner) else {
                        continue;
                    };
                    if credentials.resolve_active_hash(hash)?.is_some_and(|identity| {
                        identity.node_id == node.id && identity.user_id == owner
                    }) {
                        workers.push(json!({
                            "id": node.id,
                            "name": node.name,
                            "sharing": node.capabilities.tools.iter().any(|tool| tool == "resource.worker.sharing"),
                            "terminalGranted": permissions.is_granted(&node.id, NodeCapability::Terminal),
                        }));
                    }
                }
                Ok(workers)
            })
            .await
    }

    pub(crate) async fn owned_node_names(
        &self,
        owner: String,
        node_ids: HashSet<String>,
    ) -> Result<BTreeMap<String, String>, String> {
        if node_ids.is_empty() {
            return Ok(BTreeMap::new());
        }
        let registry = self.registry.clone();
        self.worker
            .run(move |db| {
                let nodes = registry
                    .lock()
                    .map_err(|_| "node registry lock poisoned")?
                    .list_nodes();
                let credentials = NodeCredentialsService::new(Some(db));
                let mut names = BTreeMap::new();
                for node in nodes.into_iter().filter(|node| node_ids.contains(&node.id)) {
                    if credentials.owner(&node.id)?.as_deref() == Some(owner.as_str()) {
                        names.insert(node.id, node.name);
                    }
                }
                Ok(names)
            })
            .await
            .map_err(|error| error.to_string())
    }

    pub(crate) fn live_nodes(&self) -> Result<Vec<NodeState>, String> {
        self.registry
            .lock()
            .map(|registry| registry.list_nodes())
            .map_err(|_| "node registry lock poisoned".to_owned())
    }
}

impl NodeUpdateDirectory for ComposedNodes {
    fn list_update_nodes(
        &self,
        user_id: String,
    ) -> BoxFuture<'_, Result<Vec<UpdateNode>, DatabaseError>> {
        Box::pin(async move {
            let registry = self.registry.clone();
            self.worker
                .run(move |db| {
                    let nodes = registry
                        .lock()
                        .map_err(|_| "node registry lock poisoned")?
                        .list_nodes();
                    let credentials = NodeCredentialsService::new(Some(db));
                    let permissions = NodePermissionsService::new(Some(db));
                    let mut eligible = Vec::new();
                    for node in nodes
                        .into_iter()
                        .filter(|node| node.capabilities.gateway_update)
                    {
                        if credentials.owner(&node.id)?.as_deref() != Some(user_id.as_str()) {
                            continue;
                        }
                        eligible.push(UpdateNode {
                            granted: permissions.is_granted(&node.id, NodeCapability::Update),
                            online: node.lifecycle == NodeLifecycle::Ready,
                            id: node.id,
                            name: node.name,
                            app_version: node.app_version,
                        });
                    }
                    Ok(eligible)
                })
                .await
        })
    }
}

impl WsNodeControl for ComposedNodes {
    fn register_paired(
        &self,
        authority: NodeRegistrationAuthority,
        node: UpsertNodeInput,
        require_registered_socket: bool,
        publish: Box<dyn FnOnce(UpsertNodeInput, Option<String>) -> bool + Send>,
    ) -> Result<bool, &'static str> {
        let registry = self.registry.clone();
        self.database(move |db| {
            if require_registered_socket
                && registry
                    .lock()
                    .map_err(|_| "node registry lock poisoned")?
                    .get_client_id(&node.id)
                    != Some(node.client_id.as_str())
            {
                return Ok(Err("NODE_FORBIDDEN"));
            }
            let hello = NodeHello {
                id: node.id.clone(),
                name: Some(node.name.clone()),
                platform: serde_json::to_value(&node.platform)
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_owned)),
                role: serde_json::to_value(&node.role)
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_owned)),
            };
            let permissions = NodePermissionsService::new(Some(db));
            let credential = match authority.credential {
                Some(token) => {
                    match permissions.reserve_paired_node(&hello, &token, &authority.user_id)? {
                        PairedNodeReservation::Registered => None,
                        PairedNodeReservation::Forbidden => return Ok(Err("NODE_FORBIDDEN")),
                        PairedNodeReservation::NameTaken => return Ok(Err("DEVICE_NAME_TAKEN")),
                    }
                }
                None => match permissions.enroll_node(
                    &hello,
                    &authority.user_id,
                    authority.expires_at,
                )? {
                    Ok(credential) => Some(credential),
                    Err(code) => return Ok(Err(code)),
                },
            };
            // Publish before this worker accepts another credential or registry mutation.
            Ok(Ok(publish(node, credential)))
        })
        .unwrap_or(Err("DEVICE_REGISTRATION_FAILED"))
    }

    fn publish_paired(
        &self,
        node: UpsertNodeInput,
        filesystem: Option<FilesystemRegistration>,
    ) -> Option<NodeState> {
        let mut registry = self.registry.lock().ok()?;
        let node = registry.upsert_node(node);
        if let Some(registration) = filesystem {
            registry.register_filesystem(&node.id, registration);
        }
        Some(node)
    }

    fn live_registry_snapshot(&self) -> Option<NodeRegistrySnapshot> {
        self.registry
            .lock()
            .ok()
            .map(|mut registry| registry.get_snapshot())
    }

    fn paired_node(&self, node_id: &str, client_id: &str) -> Option<NodeState> {
        let registry = self.registry.lock().ok()?;
        if registry.get_client_id(node_id) != Some(client_id) {
            return None;
        }
        registry.get_node(node_id).cloned()
    }

    fn disconnect_client(&self, client_id: &str) -> Vec<(NodeState, Option<String>)> {
        self.registry
            .lock()
            .map(|mut registry| registry.disconnect_nodes(client_id))
            .unwrap_or_default()
    }

    fn update_target(
        &self,
        user_id: String,
        node_id: String,
    ) -> BoxFuture<'_, Result<NodeUpdateTarget, NodeUpdateError>> {
        Box::pin(async move {
            let registry = self.registry.clone();
            self.worker
                .run(move |db| {
                    if NodeCredentialsService::new(Some(db))
                        .owner(&node_id)?
                        .as_deref()
                        != Some(user_id.as_str())
                    {
                        return Ok(Err(NodeUpdateError::Unavailable));
                    }
                    let registry = registry.lock().map_err(|_| "node registry lock poisoned")?;
                    let target = registry
                        .get_node(&node_id)
                        .filter(|node| {
                            node.capabilities.gateway_update
                                && node.lifecycle == NodeLifecycle::Ready
                        })
                        .and_then(|node| node.app_version.as_ref())
                        .filter(|version| !version.is_empty())
                        .zip(registry.get_client_id(&node_id));
                    let Some((version, client_id)) = target else {
                        return Ok(Err(NodeUpdateError::Unavailable));
                    };
                    if !NodePermissionsService::new(Some(db))
                        .is_granted(&node_id, NodeCapability::Update)
                    {
                        return Ok(Err(NodeUpdateError::Permission));
                    }
                    Ok(Ok(NodeUpdateTarget {
                        client_id: client_id.to_owned(),
                        version: version.clone(),
                    }))
                })
                .await
                .unwrap_or(Err(NodeUpdateError::Unavailable))
        })
    }

    fn filesystem_target(
        &self,
        user_id: String,
        node_id: String,
    ) -> BoxFuture<'_, Result<String, crate::ws::FilesystemRequestError>> {
        use crate::{
            security::project_source_restrictions::{
                ProjectSourceRestrictions, RESTRICTED, UNVERIFIED,
            },
            ws::FilesystemRequestError::{Permission, SourcePolicy, Unavailable},
        };
        Box::pin(async move {
            let registry = self.registry.clone();
            self.worker
                .run(move |db| {
                    let registry = registry.lock().map_err(|_| "node registry lock poisoned")?;
                    let Some((client_id, hash)) = registry.filesystem_socket(&node_id, &user_id)
                    else {
                        return Ok(Err(Unavailable));
                    };
                    if !NodeCredentialsService::new(Some(db))
                        .resolve_active_hash(hash)?
                        .is_some_and(|identity| {
                            identity.user_id == user_id && identity.node_id == node_id
                        })
                    {
                        return Ok(Err(Unavailable));
                    }
                    if !NodePermissionsService::new(Some(db))
                        .is_granted(&node_id, NodeCapability::Filesystem)
                    {
                        return Ok(Err(Permission));
                    }
                    let client_id = client_id.to_owned();
                    drop(registry);
                    // The device registration scopes the destination. The read protocol
                    // cannot prove that the underlying sources exclude an account rule.
                    Ok(match ProjectSourceRestrictions::load(db, &user_id) {
                        Ok(rules) if rules.is_empty() => Ok(client_id),
                        Ok(_) => Err(SourcePolicy(RESTRICTED)),
                        Err(_) => Err(SourcePolicy(UNVERIFIED)),
                    })
                })
                .await
                .unwrap_or(Err(Unavailable))
        })
    }

    fn node_target(
        &self,
        user_id: String,
        node_id: String,
    ) -> BoxFuture<'_, Result<String, crate::ws::FilesystemRequestError>> {
        use crate::ws::FilesystemRequestError::Unavailable;
        Box::pin(async move {
            let registry = self.registry.clone();
            self.worker
                .run(move |db| {
                    if NodeCredentialsService::new(Some(db))
                        .owner(&node_id)?
                        .as_deref()
                        != Some(user_id.as_str())
                    {
                        return Ok(Err(Unavailable));
                    }
                    let registry = registry.lock().map_err(|_| "node registry lock poisoned")?;
                    Ok(registry
                        .get_client_id(&node_id)
                        .map(|client_id| client_id.to_owned())
                        .ok_or(Unavailable))
                })
                .await
                .unwrap_or(Err(Unavailable))
        })
    }

    fn capability_target(
        &self,
        user_id: String,
        node_id: String,
        capability: NodeCapability,
    ) -> BoxFuture<'_, Result<String, crate::ws::FilesystemRequestError>> {
        use crate::ws::FilesystemRequestError::{Permission, Unavailable};
        Box::pin(async move {
            let registry = self.registry.clone();
            self.worker
                .run(move |db| {
                    if NodeCredentialsService::new(Some(db))
                        .owner(&node_id)?
                        .as_deref()
                        != Some(user_id.as_str())
                    {
                        return Ok(Err(Unavailable));
                    }
                    let registry = registry.lock().map_err(|_| "node registry lock poisoned")?;
                    let Some(client_id) = registry.get_client_id(&node_id) else {
                        return Ok(Err(Unavailable));
                    };
                    if !NodePermissionsService::new(Some(db)).is_granted(&node_id, capability) {
                        return Ok(Err(Permission));
                    }
                    Ok(Ok(client_id.to_owned()))
                })
                .await
                .unwrap_or(Err(Unavailable))
        })
    }

    fn persist_remote_provider_events(
        &self,
        client_id: String,
        credential: String,
        identity: NodeIdentity,
        session_id: String,
        event: Value,
    ) -> BoxFuture<'_, RemoteProviderEventResult> {
        use crate::{
            providers::{
                remote_cli::for_each_remote_event, todo_result::extract_todo_result_items,
            },
            routes::threads::thread_status_event,
            services::{
                paired_assistant::PairedAssistant, thread_activity::append_committed_activity,
                thread_provider_events::ThreadProviderEvents, thread_recovery,
            },
        };
        Box::pin(async move {
            let mut events = Vec::new();
            for_each_remote_event(&session_id, event, |event, _| {
                if (event["type"] == "session.error" && event["error"].is_string())
                    || matches!(
                        event["type"].as_str(),
                        Some(
                            "tool.start"
                                | "tool.result"
                                | "tool.approval-required"
                                | "turn.completed"
                                | "session.completed"
                        )
                    )
                    || (event["type"] == "token" && event["content"].is_string())
                    || (event["type"] == "message"
                        && event["role"] != "user"
                        && event["content"].is_string())
                {
                    events.push(event);
                }
            });
            if events.is_empty() {
                return RemoteProviderEventResult::default();
            }
            let registry = self.registry.clone();
            let lookup = (
                client_id.clone(),
                credential.clone(),
                identity.clone(),
                session_id.clone(),
            );
            let result = self
                .worker
                .run(move |db| {
                    let (client_id, credential, identity, session_id) = lookup;
                    let tx = Transaction::new_unchecked(db, TransactionBehavior::Immediate)?;
                    if NodeCredentialsService::new(Some(&tx)).resolve_active(&credential)?
                        != Some(identity.clone())
                        || !NodePermissionsService::new(Some(&tx))
                            .is_granted(&identity.node_id, NodeCapability::Agent)
                    {
                        return Ok(Default::default());
                    }
                    // Keep the registered socket stable through commit. The same SQLite
                    // transaction fences revocation and changes to the thread binding.
                    let registry = registry.lock().map_err(|_| "node registry lock poisoned")?;
                    if registry.get_client_id(&identity.node_id) != Some(client_id.as_str()) {
                        return Ok(Default::default());
                    }
                    let (thread_id, stored_status) = {
                        let mut statement = tx.prepare(
                            "SELECT id, status FROM agent_threads
                         WHERE user_id = ?1 AND execution_node_id = ?2 AND provider_session_id = ?3
                         LIMIT 2",
                        )?;
                        let mut rows = statement.query(params![
                            identity.user_id,
                            identity.node_id,
                            session_id
                        ])?;
                        let Some(thread) = rows.next()? else {
                            return Ok(Default::default());
                        };
                        let binding = (thread.get::<_, String>(0)?, thread.get::<_, String>(1)?);
                        if rows.next()?.is_some() {
                            return Ok(Default::default());
                        }
                        binding
                    };
                    let mut status = stored_status.as_str();
                    let mut mapper = ThreadProviderEvents::default();
                    let mut assistant = PairedAssistant::load(&tx, &thread_id)?;
                    let mut thread_events = Vec::new();
                    let mut failed_worker = None;
                    for event in events {
                        let session_completed = event["type"] == "session.completed";
                        let error = if event["type"] == "session.error" {
                            event["error"].as_str()
                        } else {
                            None
                        };
                        let terminal = session_completed || error.is_some();
                        if status != "running" && !(terminal && status == "completed") {
                            continue;
                        }
                        if event["type"] == "token" {
                            if let Some(content) = event["content"].as_str() {
                                assistant.push(content)?;
                            }
                            continue;
                        }
                        let full_message = (event["type"] == "message"
                            && event["role"] == "assistant")
                            .then(|| event["content"].as_str())
                            .flatten();
                        let checkpoint = if event["type"] == "turn.started" {
                            None
                        } else {
                            assistant.finish(&session_id, full_message, &mut thread_events)?
                        };
                        let activity = match checkpoint {
                            Some(activity) => Some(activity),
                            None => mapper.log_provider_event(&tx, &thread_id, &event)?,
                        };
                        if let Some(activity) = activity {
                            thread_events.push((
                                "thread.activity",
                                json!({
                                    "threadId": thread_id, "event": event, "activity": activity,
                                }),
                            ));
                        }
                        if event["type"] == "tool.result"
                            && event["ok"] == true
                            && let Some(items) = extract_todo_result_items(
                                event["tool"].as_str(),
                                &event["data"],
                                &Value::Null,
                            )?
                        {
                            let activity = append_committed_activity(
                                &tx,
                                &thread_id,
                                "todo",
                                "Todo list updated",
                                &json!({"items":items}),
                            )?;
                            thread_events.push((
                                "thread.activity",
                                json!({"threadId": thread_id, "activity": activity}),
                            ));
                        }
                        if terminal || event["type"] == "turn.completed" {
                            let now: String = tx.query_row(
                                "SELECT strftime('%Y-%m-%dT%H:%M:%fZ','now')",
                                [],
                                |row| row.get(0),
                            )?;
                            if let Some(error) = error {
                                status = thread_recovery::record_paired_error(
                                    &tx,
                                    &thread_id,
                                    &identity.user_id,
                                    error,
                                    &now,
                                    true,
                                )?;
                                if status == "error" {
                                    failed_worker = Some((thread_id.clone(), now));
                                }
                            } else if session_completed {
                                thread_recovery::mark_completed_and_clear_session(
                                    &tx, &thread_id, &now,
                                )?;
                                status = "completed";
                            } else {
                                thread_recovery::mark_completed(&tx, &thread_id, &now)?;
                                status = "completed";
                            }
                            thread_events.push((
                                "thread.status",
                                thread_status_event(&tx, &thread_id, status, error)?,
                            ));
                            if terminal {
                                break;
                            }
                        }
                    }
                    tx.commit()?;
                    Ok((thread_events, failed_worker))
                })
                .await;
            let (thread_events, failed_worker) = match result {
                Ok(result) => result,
                Err(error) => {
                    eprintln!("Remote provider events could not be persisted: {error}");
                    return RemoteProviderEventResult::default();
                }
            };
            let stop_failed_worker = failed_worker.map(|(thread_id, failed_at)| {
                let worker = self.worker.clone();
                let registry = self.registry.clone();
                let operation = Arc::new((client_id, credential, identity, session_id, thread_id, failed_at));
                Arc::new(move || -> BoxFuture<'static, bool> {
                    let (worker, registry, operation) = (worker.clone(), registry.clone(), operation.clone());
                    Box::pin(async move {
                        worker.run(move |db| {
                            let (client_id, credential, identity, session_id, thread_id, failed_at) = &*operation;
                            if NodeCredentialsService::new(Some(db)).resolve_active(credential)?.as_ref()
                                != Some(identity)
                            {
                                return Ok(false);
                            }
                            let registry = registry.lock().map_err(|_| "node registry lock poisoned")?;
                            if registry.get_client_id(&identity.node_id) != Some(client_id.as_str()) {
                                return Ok(false);
                            }
                            // A retry or a reused handle would make the old stop unsafe to send.
                            Ok(db.query_row(
                                "SELECT EXISTS(SELECT 1 FROM agent_threads
                                    WHERE id = ?1 AND user_id = ?2 AND execution_node_id = ?3
                                      AND status = 'error' AND provider_session_id IS NULL AND updated_at = ?4)
                                    AND NOT EXISTS(SELECT 1 FROM agent_threads
                                    WHERE user_id = ?2 AND execution_node_id = ?3 AND provider_session_id = ?5)",
                                params![thread_id, identity.user_id, identity.node_id, failed_at, session_id],
                                |row| row.get::<_, bool>(0),
                            )?)
                        }).await.unwrap_or(false)
                    })
                }) as crate::ws::ProviderDispatchCheck
            });
            RemoteProviderEventResult {
                thread_events,
                stop_failed_worker,
            }
        })
    }

    fn is_registered_socket(&self, node_id: &str, client_id: &str) -> bool {
        self.registry
            .lock()
            .is_ok_and(|registry| registry.get_client_id(node_id) == Some(client_id))
    }

    fn can_access(&self, user: &str, node_id: &str) -> bool {
        let (user, node_id) = (user.to_owned(), node_id.to_owned());
        self.database(move |db| {
            if node_id == GATEWAY_NODE_ID {
                return Ok(UserService::new(db).is_owner(&user)?);
            }
            Ok(NodeCredentialsService::new(Some(db))
                .owner(&node_id)?
                .is_some_and(|owner| owner == user))
        })
        .unwrap_or(false)
    }

    fn snapshot(&self) -> Result<Vec<Value>, String> {
        let live = self.live_nodes()?;
        let live_ids: Vec<String> = live.iter().map(|node| node.id.clone()).collect();
        let (stored, live_permissions) = self.database(move |db| {
            let service = NodePermissionsService::new(Some(db));
            let permissions: Vec<(String, NodePermissions)> = live_ids
                .into_iter()
                .map(|id| {
                    let grants = service.get_permissions(&id);
                    (id, grants)
                })
                .collect();
            Ok((service.list_node_permissions(), permissions))
        })?;
        Ok(merge_snapshot(stored, &live, &live_permissions))
    }

    fn permission_denied(&self, node_id: &str, capability: NodeCapability) -> Option<String> {
        let node_id = node_id.to_owned();
        self.database(move |db| {
            let service = NodePermissionsService::new(Some(db));
            if service.is_granted(&node_id, capability) {
                return Ok(None);
            }
            let message = format!(
                "permission_denied: node {node_id} not granted {}",
                capability.as_str()
            );
            service.log_denied(&node_id, capability, &message);
            Ok(Some(message))
        })
        // A failed lookup denies.
        .unwrap_or_else(Some)
    }

    fn update_permissions(
        &self,
        node_id: &str,
        grants: &Map<String, Value>,
        mut on_revoked: Box<dyn FnMut(NodeCapability) + Send>,
    ) -> Result<(), String> {
        let (node_id, grants) = (node_id.to_owned(), grants.clone());
        self.database(move |db| {
            let service = NodePermissionsService::new(Some(db));
            service.update_permissions(&node_id, &grants, None);
            for capability in [
                NodeCapability::Update,
                NodeCapability::Filesystem,
                NodeCapability::Terminal,
                NodeCapability::Agent,
                NodeCapability::Browser,
                NodeCapability::Screen,
            ] {
                if grants.contains_key(capability.as_str())
                    && !service.is_granted(&node_id, capability)
                {
                    on_revoked(capability);
                }
            }
            Ok(())
        })
    }

    fn forget(&self, node_id: &str) -> Result<NodeForget, String> {
        let node_id = node_id.to_owned();
        let registry = self.registry.clone();
        self.database(move |db| {
            if registry
                .lock()
                .expect("node registry")
                .get_node(&node_id)
                .is_some()
            {
                return Ok(NodeForget::Online);
            }
            let forgotten = NodePermissionsService::new(Some(db)).forget_node(&node_id)?;
            Ok(if forgotten {
                NodeForget::Forgotten
            } else {
                NodeForget::NotFound
            })
        })
    }
}

fn state_value(state: &NodeState, permissions: &NodePermissions) -> Value {
    let mut node = serde_json::to_value(state).unwrap_or(Value::Null);
    node["permissions"] = json!(permissions);
    node
}

/// The reference `buildNodePermissionSnapshot`: persisted nodes first, overlaid with their live state,
/// then live nodes that were never persisted. Connected nodes sort first, then the most recently seen.
fn merge_snapshot(
    stored: Vec<NodePermissionRecord>,
    live: &[NodeState],
    live_permissions: &[(String, NodePermissions)],
) -> Vec<Value> {
    let mut nodes: Vec<Value> = Vec::new();
    for record in &stored {
        let state = live.iter().find(|node| node.id == record.node_id);
        let lifecycle = state.map_or(NodeLifecycle::Disconnected, |node| node.lifecycle.clone());
        let name = record
            .name
            .clone()
            .or_else(|| state.map(|node| node.name.clone()))
            .unwrap_or_else(|| record.node_id.clone());
        nodes.push(json!({
            "id": record.node_id,
            "name": name,
            "platform": record.platform.clone()
                .or_else(|| state.and_then(|node| serde_json::to_value(&node.platform).ok()?.as_str().map(str::to_owned)))
                .unwrap_or_else(|| "linux".to_owned()),
            "role": record.role.clone()
                .or_else(|| state.and_then(|node| serde_json::to_value(&node.role).ok()?.as_str().map(str::to_owned)))
                .unwrap_or_else(|| "remote".to_owned()),
            "lifecycle": lifecycle,
            "protocolVersion": state.map_or(f64::from(NODE_PROTOCOL_VERSION), |node| node.protocol_version),
            "capabilities": state.map_or_else(empty_capabilities, |node| json!(node.capabilities)),
            "connectedAt": state.map_or_else(|| record.last_seen_at.clone(), |node| node.connected_at.clone()),
            "lastSeenAt": state.map_or_else(|| record.last_seen_at.clone(), |node| node.last_seen_at.clone()),
            "firstSeenAt": record.first_seen_at,
            "permissions": record.permissions,
        }));
    }
    for state in live {
        if stored.iter().any(|record| record.node_id == state.id) {
            continue;
        }
        let permissions = live_permissions
            .iter()
            .find(|(id, _)| *id == state.id)
            .map(|(_, grants)| grants.clone())
            .unwrap_or_default();
        nodes.push(state_value(state, &permissions));
    }
    let ready = |node: &Value| node["lifecycle"] == "ready";
    let seen = |node: &Value| node["lastSeenAt"].as_str().unwrap_or_default().to_owned();
    nodes.sort_by(|a, b| {
        if ready(a) != ready(b) {
            return if ready(a) {
                std::cmp::Ordering::Less
            } else {
                std::cmp::Ordering::Greater
            };
        }
        seen(b).cmp(&seen(a))
    });
    nodes
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::num::NonZeroU16;

    fn controls() -> ComposedNodes {
        let db = Connection::open_in_memory().unwrap();
        crate::db::migrate_database(&db).unwrap();
        db.execute_batch(
            "INSERT INTO users(id,username,password_hash,created_at,updated_at) VALUES
                ('owner','owner','fixture','2026-01-01','x'),('guest','guest','fixture','2026-02-01','x');
             INSERT INTO nodes(node_id,name,platform,role,first_seen_at,last_seen_at,created_at,updated_at,user_id)
                VALUES('laptop','Laptop','macos','desktop','2026-03-01T00:00:00.000Z','2026-03-02T00:00:00.000Z','x','x','guest');
             INSERT INTO node_permissions(node_id,capability,granted,updated_at) VALUES('laptop','terminal',1,'x');
             INSERT INTO node_credentials(token_hash,node_id,user_id,created_at) VALUES('fixture','laptop','guest','x');",
        )
        .unwrap();
        ComposedNodes::new(
            DatabaseWorker::new(db, NonZeroU16::new(4).unwrap()).unwrap(),
            Handle::current(),
            "build-host",
            NodePlatform::Linux,
        )
    }

    /// The controls block on the database worker, so they run off the async runtime.
    async fn blocking<T: Send + 'static>(
        nodes: std::sync::Arc<ComposedNodes>,
        job: impl FnOnce(&ComposedNodes) -> T + Send + 'static,
    ) -> T {
        tokio::task::spawn_blocking(move || job(&nodes))
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn the_gateway_belongs_to_its_owner_and_other_nodes_to_their_credential_owner() {
        let nodes = std::sync::Arc::new(controls());
        assert!(blocking(nodes.clone(), |n| n.can_access("owner", "gateway")).await);
        assert!(!blocking(nodes.clone(), |n| n.can_access("guest", "gateway")).await);
        assert!(blocking(nodes.clone(), |n| n.can_access("guest", "laptop")).await);
        assert!(!blocking(nodes.clone(), |n| n.can_access("owner", "laptop")).await);
        // An unknown node has no credential owner, so nobody may manage it.
        assert!(!blocking(nodes.clone(), |n| n.can_access("owner", "missing")).await);
    }

    #[tokio::test]
    async fn network_devices_follow_live_support_grants_and_credential_owner() {
        let nodes = controls();
        assert!(
            nodes
                .network_devices("owner".into())
                .await
                .unwrap()
                .is_empty()
        );
        let devices = nodes.network_devices("guest".into()).await.unwrap();
        assert_eq!(devices[0]["online"], false);
        assert_eq!(devices[0]["accessMethods"], json!([]));
        let mut laptop = UpsertNodeInput {
            id: "laptop".into(),
            name: "Laptop".into(),
            platform: NodePlatform::Macos,
            role: NodeRole::Desktop,
            client_id: "hidden-socket".into(),
            is_gateway: None,
            protocol_version: None,
            app_version: Some("1.2.3".into()),
            // Legacy clients can stream output without supporting commands.
            capabilities: Some(CapabilityUpdate {
                surfaces: Some(vec![NodeSurfaceType::Terminal, NodeSurfaceType::Computer]),
                ..Default::default()
            }),
        };
        nodes.publish_paired(laptop.clone(), None);
        let devices = nodes.network_devices("guest".into()).await.unwrap();
        assert_eq!(devices[0]["online"], true);
        assert_eq!(devices[0]["accessMethods"], json!([]));
        laptop.capabilities = Some(CapabilityUpdate {
            interactive_terminal: Some(true),
            providers: Some(vec!["example".to_owned()]),
            tools: Some(vec!["computer.act".into()]),
            ..Default::default()
        });
        nodes.publish_paired(
            laptop,
            Some(FilesystemRegistration {
                owner: "guest".into(),
                credential_hash: "fixture".into(),
                providers: None,
                provider_statuses: None,
            }),
        );
        let devices = nodes.network_devices("guest".into()).await.unwrap();
        assert_eq!(devices[0]["accessMethods"], json!(["terminal"]));
        assert_eq!(devices[0]["version"], "1.2.3");
        assert!(!devices[0].to_string().contains("hidden-socket"));
        assert!(!devices[0].to_string().contains("fixture"));
        nodes
            .worker
            .run(|db| {
                db.execute(
                    "UPDATE node_permissions SET granted=0 WHERE node_id='laptop'",
                    [],
                )?;
                Ok(())
            })
            .await
            .unwrap();
        let devices = nodes.network_devices("guest".into()).await.unwrap();
        assert_eq!(devices[0]["accessMethods"], json!([]));

        nodes
            .worker
            .run(|db| {
                db.execute(
                    "INSERT INTO node_permissions(node_id,capability,granted,updated_at)
                        VALUES('laptop','filesystem',1,'x'),('laptop','input',1,'x')",
                    [],
                )?;
                Ok(())
            })
            .await
            .unwrap();
        let devices = nodes.network_devices("guest".into()).await.unwrap();
        assert_eq!(devices[0]["accessMethods"], json!(["filesystem", "input"]));
        nodes
            .worker
            .run(|db| {
                db.execute("DELETE FROM node_credentials WHERE node_id='laptop'", [])?;
                Ok(())
            })
            .await
            .unwrap();
        let devices = nodes.network_devices("guest".into()).await.unwrap();
        assert_eq!(devices[0]["online"], false);
        assert_eq!(devices[0]["accessMethods"], json!([]));
        nodes.disconnect_client("hidden-socket");
        let devices = nodes.network_devices("guest".into()).await.unwrap();
        assert_eq!(devices[0]["online"], false);
    }

    #[tokio::test]
    async fn the_snapshot_lists_the_live_gateway_and_stored_nodes_with_deny_by_default_grants() {
        let nodes = std::sync::Arc::new(controls());
        let snapshot = blocking(nodes.clone(), |n| n.snapshot().unwrap()).await;
        let ids: Vec<&str> = snapshot.iter().map(|n| n["id"].as_str().unwrap()).collect();
        // Connected nodes first, then stored ones that are not connected.
        assert_eq!(ids, ["gateway", "laptop"]);
        let gateway = &snapshot[0];
        assert_eq!(gateway["name"], "Gateway (build-host)");
        assert_eq!(gateway["role"], "gateway");
        assert_eq!(gateway["lifecycle"], "ready");
        assert_eq!(gateway["capabilities"]["surfaces"], json!(["filesystem"]));
        assert!(
            gateway["permissions"]
                .as_object()
                .unwrap()
                .values()
                .all(|granted| granted == false),
            "{gateway}"
        );
        let laptop = &snapshot[1];
        assert_eq!(laptop["lifecycle"], "disconnected");
        assert_eq!(laptop["capabilities"], empty_capabilities());
        assert_eq!(laptop["firstSeenAt"], "2026-03-01T00:00:00.000Z");
        assert_eq!(laptop["permissions"]["terminal"], true);
        assert_eq!(laptop["permissions"]["filesystem"], false);
    }

    #[tokio::test]
    async fn grants_persist_and_only_a_disconnected_stored_node_can_be_forgotten() {
        let nodes = std::sync::Arc::new(controls());
        let grants = json!({"filesystem": true, "terminal": 0});
        let grants = grants.as_object().unwrap().clone();
        blocking(nodes.clone(), move |n| {
            n.update_permissions("gateway", &grants, Box::new(|_| {}))
                .unwrap()
        })
        .await;
        let snapshot = blocking(nodes.clone(), |n| n.snapshot().unwrap()).await;
        assert_eq!(snapshot[0]["permissions"]["filesystem"], true);
        assert_eq!(snapshot[0]["permissions"]["terminal"], false);
        assert_eq!(
            blocking(nodes.clone(), |n| n.forget("gateway").unwrap()).await,
            NodeForget::Online
        );
        assert_eq!(
            blocking(nodes.clone(), |n| n.forget("nope").unwrap()).await,
            NodeForget::NotFound
        );
        assert_eq!(
            blocking(nodes.clone(), |n| n.forget("laptop").unwrap()).await,
            NodeForget::Forgotten
        );
        let removed = nodes
            .worker
            .run(|db| {
                Ok(db.query_row(
                    "SELECT NOT EXISTS(SELECT 1 FROM node_permissions WHERE node_id='laptop')
                    AND NOT EXISTS(SELECT 1 FROM node_credentials WHERE node_id='laptop')",
                    [],
                    |row| row.get::<_, bool>(0),
                )?)
            })
            .await
            .unwrap();
        assert!(removed);
        let snapshot = blocking(nodes, |n| n.snapshot().unwrap()).await;
        assert_eq!(snapshot.len(), 1);
        assert_eq!(snapshot[0]["permissions"]["filesystem"], true);
    }
}
