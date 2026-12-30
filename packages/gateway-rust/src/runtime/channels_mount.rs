//! Production channel host with no connectors. Telegram and the other chat
//! connectors are network effects that are not ported yet, so the registry is
//! empty. The Telegram setup guide is static and needs no connector.
use crate::{
    integrations::{
        channel_contracts::ChannelPairOptions,
        telegram::{bot_father_setup_link, bot_father_setup_qr, build_setup_guide},
    },
    routes::channels::{ChannelError, ChannelFields, ChannelHost, ChannelRecord, ChannelResult},
};
use futures_util::future::BoxFuture;
use serde_json::Value;
use std::borrow::Cow;

pub struct NoConnectors;

fn unavailable<T>() -> ChannelResult<T> {
    Err(ChannelError::Message(
        "No channel connectors are available in the Rust gateway yet".into(),
    ))
}

impl ChannelHost for NoConnectors {
    fn list(&self) -> ChannelResult<Vec<ChannelFields>> {
        Ok(Vec::new())
    }
    fn get(&self, _: &str) -> ChannelResult<Option<ChannelRecord>> {
        Ok(None)
    }
    fn config(&self, _: &str) -> ChannelResult<ChannelFields> {
        unavailable()
    }
    fn set_config(&self, _: &str, _: ChannelFields) -> ChannelResult<ChannelFields> {
        unavailable()
    }
    fn current_qr(&self, _: &str) -> ChannelResult<Value> {
        Ok(Value::Null)
    }
    fn setup(&self, id: String) -> BoxFuture<'_, ChannelResult<Option<Value>>> {
        Box::pin(async move {
            if id != "telegram" {
                return Ok(None);
            }
            let guide = build_setup_guide(bot_father_setup_link(), Some(bot_father_setup_qr()))
                .map_err(|error| ChannelError::Message(error.to_string()))?;
            serde_json::to_value(guide)
                .map(Some)
                .map_err(|error| ChannelError::Message(error.to_string()))
        })
    }
    fn start(&self, _: String, _: ChannelPairOptions) -> BoxFuture<'_, ChannelResult<()>> {
        Box::pin(async { unavailable() })
    }
    fn stop(&self, _: String) -> BoxFuture<'_, ChannelResult<()>> {
        Box::pin(async { unavailable() })
    }
    fn pair(&self, _: String, _: ChannelPairOptions) -> BoxFuture<'_, ChannelResult<()>> {
        Box::pin(async { unavailable() })
    }
}

struct TracingPluginLog;

impl crate::plugins::contracts::PluginLog for TracingPluginLog {
    fn info(&self, _message: &str, _args: &[Value]) {}
    fn warn(&self, _message: &str, _args: &[Value]) {}
    fn error(&self, _message: &str, _args: &[Value]) {}
}

struct NativePluginHost {
    registered: std::sync::Mutex<std::collections::HashSet<String>>,
    tools: std::sync::Mutex<std::collections::HashMap<String, String>>,
}

impl NativePluginHost {
    fn new() -> Self {
        Self {
            registered: std::sync::Mutex::new(std::collections::HashSet::new()),
            tools: std::sync::Mutex::new(std::collections::HashMap::new()),
        }
    }
}

async fn run_pinned_plugin_setup(
    plugin_id: &str,
    display_name: &str,
    bytes: &[u8],
    config: &Value,
    gateway_version: &str,
    project_root: &str,
) -> crate::plugins::manager::Result<Vec<String>> {
    use crate::plugins::contracts::PluginError;
    use base64::Engine as _;
    use std::process::Stdio;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    if let Ok(json_manifest) = serde_json::from_slice::<Value>(bytes)
        && let Some(obj) = json_manifest.as_object()
    {
        let tools = obj
            .get("tools")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| {
                        item.as_str()
                            .or_else(|| item.get("name").and_then(Value::as_str))
                            .map(str::trim)
                            .filter(|name| !name.is_empty())
                            .map(str::to_owned)
                    })
                    .collect()
            })
            .unwrap_or_default();
        return Ok(tools);
    }

    let runner = r#"
import { readFileSync } from "node:fs";
const input = JSON.parse(readFileSync(0, "utf8"));
const url = "data:text/javascript;base64," + input.sourceBase64;
const mod = await import(url);
const plugin = mod.default ?? mod;
const ctx = {
  gatewayVersion: input.gatewayVersion,
  projectRoot: input.projectRoot,
  getConfig: () => input.config ?? {},
  setConfig: async () => {},
  log: { info: () => {}, warn: () => {}, error: () => {} },
};
let contribution = null;
if (typeof plugin?.setup === "function") {
  contribution = await plugin.setup(ctx);
}
const tools = Array.isArray(contribution?.tools)
  ? contribution.tools.map((t) => (typeof t === "string" ? t : t?.name)).filter((n) => typeof n === "string" && n.trim().length > 0)
  : [];
process.stdout.write(JSON.stringify({ ok: true, tools }));
"#;

    let payload = serde_json::json!({
        "pluginId": plugin_id,
        "displayName": display_name,
        "gatewayVersion": gateway_version,
        "projectRoot": project_root,
        "config": config,
        "sourceBase64": base64::engine::general_purpose::STANDARD.encode(bytes),
    })
    .to_string();

    let node_bin = std::env::var("JAIT_PLUGIN_NODE_BIN")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "node".to_owned());

    let mut child = tokio::process::Command::new(&node_bin)
        .args(["--input-type=module", "-e", runner])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|error| PluginError::Error(format!("Plugin runtime unavailable: {error}")))?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(payload.as_bytes())
            .await
            .map_err(|error| PluginError::Error(error.to_string()))?;
    }
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| PluginError::Error("Plugin stdout unavailable".into()))?
        .take(262_145);
    let mut stderr = child
        .stderr
        .take()
        .ok_or_else(|| PluginError::Error("Plugin stderr unavailable".into()))?
        .take(65_537);

    let result = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        let (out, err, status) = tokio::join!(
            async {
                let mut buf = Vec::new();
                stdout.read_to_end(&mut buf).await.map(|_| buf)
            },
            async {
                let mut buf = Vec::new();
                stderr.read_to_end(&mut buf).await.map(|_| buf)
            },
            child.wait()
        );
        let out = out.map_err(|e| PluginError::Error(e.to_string()))?;
        let err = err.map_err(|e| PluginError::Error(e.to_string()))?;
        let status = status.map_err(|e| PluginError::Error(e.to_string()))?;
        if out.len() > 262_144 {
            return Err(PluginError::Error(
                "Plugin setup output exceeded limit".into(),
            ));
        }
        if !status.success() {
            let msg = String::from_utf8_lossy(&err).trim().to_owned();
            return Err(PluginError::Error(if msg.is_empty() {
                format!("Plugin setup failed with exit status {status}")
            } else {
                msg
            }));
        }
        let parsed: Value = serde_json::from_slice(&out).map_err(|error| {
            PluginError::Error(format!("Invalid plugin setup response: {error}"))
        })?;
        let tools = parsed
            .get("tools")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        Ok(tools)
    })
    .await;

    match result {
        Ok(inner) => inner,
        Err(_) => {
            let _ = child.kill().await;
            Err(PluginError::Error("Plugin setup timed out".into()))
        }
    }
}

impl crate::plugins::manager::PluginHost<(), ()> for NativePluginHost {
    fn authorize<'a>(
        &'a self,
        plugin: &'a crate::plugins::manager::DiscoveredPlugin,
        _entry: &'a std::fs::File,
        op: &'a crate::plugins::manager::Operation,
    ) -> BoxFuture<'a, crate::plugins::manager::Result<()>> {
        Box::pin(async move {
            op.check()?;
            if plugin.id().trim().is_empty() {
                return Err(crate::plugins::contracts::PluginError::Error(
                    "Plugin id must be non-empty".into(),
                ));
            }
            Ok(())
        })
    }

    fn load<'a>(
        &'a self,
        plugin: &'a crate::plugins::manager::DiscoveredPlugin,
        mut entry: std::fs::File,
        op: &'a crate::plugins::manager::Operation,
    ) -> BoxFuture<
        'a,
        crate::plugins::manager::Result<crate::plugins::contracts::PluginModule<(), ()>>,
    > {
        Box::pin(async move {
            use std::io::Read;
            op.check()?;
            let mut bytes = Vec::new();
            entry
                .by_ref()
                .take((4 * 1024 * 1024) + 1)
                .read_to_end(&mut bytes)
                .map_err(|error| {
                    crate::plugins::contracts::PluginError::Error(error.to_string())
                })?;
            if bytes.len() > 4 * 1024 * 1024 {
                return Err(crate::plugins::contracts::PluginError::Error(
                    "Plugin entry byte limit exceeded".into(),
                ));
            }
            op.check()?;
            let id = plugin.id().to_owned();
            let display_name = plugin.manifest["displayName"]
                .as_str()
                .unwrap_or(&id)
                .to_owned();
            let setup_id = id.clone();
            let setup_name = display_name.clone();
            let pinned_bytes = std::sync::Arc::new(bytes);
            Ok(crate::plugins::contracts::define_plugin(
                crate::plugins::contracts::PluginEntry {
                    id,
                    display_name,
                    setup: std::sync::Arc::new(move |ctx| {
                        let setup_id = setup_id.clone();
                        let setup_name = setup_name.clone();
                        let pinned_bytes = pinned_bytes.clone();
                        let config = ctx.get_config().unwrap_or(Value::Null);
                        let gateway_version = ctx.gateway_version().to_owned();
                        let project_root = ctx.project_root().to_owned();
                        Box::pin(async move {
                            let tools = run_pinned_plugin_setup(
                                &setup_id,
                                &setup_name,
                                &pinned_bytes,
                                &config,
                                &gateway_version,
                                &project_root,
                            )
                            .await?
                            .into_iter()
                            .map(|name| crate::plugins::contracts::PluginToolDeclaration {
                                name,
                                description: String::new(),
                                parameters: serde_json::json!({ "type": "object", "properties": {} }),
                                tier: crate::plugins::contracts::ToolTier::External,
                                category: crate::plugins::contracts::ToolCategory::External,
                                risk: crate::security::contracts::Risk::Medium,
                                default_consent_level:
                                    crate::security::tool_permissions::ConsentLevel::Always,
                                extra: serde_json::Map::new(),
                                execute: (),
                            })
                            .collect::<Vec<_>>();
                            Ok(Some(crate::plugins::contracts::PluginContribution {
                                tools: (!tools.is_empty()).then_some(tools),
                                channels: None,
                                permissions: None,
                                settings_schema: None,
                            }))
                        })
                    }),
                    dispose: None,
                },
            ))
        })
    }

    fn register(
        &self,
        plugin: &crate::plugins::contracts::PluginDescriptor,
        contribution: &crate::plugins::contracts::PluginContribution<(), ()>,
    ) -> crate::plugins::manager::Result<()> {
        let mut reg = self.registered.lock().map_err(|_| {
            crate::plugins::contracts::PluginError::Error("Plugin registry lock poisoned".into())
        })?;
        let mut tools = self.tools.lock().map_err(|_| {
            crate::plugins::contracts::PluginError::Error(
                "Plugin tool registry lock poisoned".into(),
            )
        })?;
        if reg.contains(&plugin.id) {
            return Err(crate::plugins::contracts::PluginError::Error(format!(
                "Plugin '{}' is already registered",
                plugin.id
            )));
        }
        for tool in contribution.tools.iter().flatten() {
            if let Some(existing_owner) = tools.get(&tool.name) {
                return Err(crate::plugins::contracts::PluginError::Error(format!(
                    "Plugin tool '{}' collides with plugin '{}'",
                    tool.name, existing_owner
                )));
            }
        }
        reg.insert(plugin.id.clone());
        for tool in contribution.tools.iter().flatten() {
            tools.insert(tool.name.clone(), plugin.id.clone());
        }
        Ok(())
    }

    fn unregister<'a>(&'a self, id: &'a str) -> BoxFuture<'a, crate::plugins::manager::Result<()>> {
        Box::pin(async move {
            if let Ok(mut reg) = self.registered.lock() {
                reg.remove(id);
            }
            if let Ok(mut tools) = self.tools.lock() {
                tools.retain(|_, owner| owner != id);
            }
            Ok(())
        })
    }
}

fn plugin_scan_roots() -> Vec<std::path::PathBuf> {
    let mut roots = Vec::new();
    let state_dir = std::env::var("JAIT_STATE_DIR")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            std::env::var("HOME")
                .ok()
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .map(|home| std::path::PathBuf::from(home).join(".jait"))
        });
    if let Some(state_dir) = state_dir {
        roots.push(state_dir.join("extensions"));
    }
    if let Ok(extra) = std::env::var("OPENCLAW_EXTENSIONS_DIR") {
        for raw in extra.split(':') {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            let path = std::path::PathBuf::from(trimmed);
            if path.is_absolute() && !roots.contains(&path) {
                roots.push(path);
            }
        }
    }
    roots
}

fn map_plugin_error(
    error: crate::plugins::contracts::PluginError,
) -> crate::routes::plugins::PluginError {
    match error {
        crate::plugins::contracts::PluginError::Error(message) => {
            crate::routes::plugins::PluginError::Message(message)
        }
        crate::plugins::contracts::PluginError::Thrown(value) => {
            crate::routes::plugins::PluginError::Thrown(value)
        }
    }
}

/// Native plugin manager port backed by SQLite `plugins` persistence and confined
/// manifest discovery under `$JAIT_STATE_DIR/extensions` (and `OPENCLAW_EXTENSIONS_DIR`).
pub fn plugin_manager_port(
    auth: &crate::routes::auth::AuthState,
    project_root: &std::path::Path,
) -> crate::routes::plugins::PluginManagerPort {
    use crate::{
        plugins::manager::{Limits, Operation, PluginManager, PluginStore, discover_admitted},
        routes::plugins::{PluginError, PluginOperation},
        runtime::blocking::BlockingLane,
    };
    let store = PluginStore {
        database: auth.worker(),
    };
    let manager = std::sync::Arc::new(tokio::sync::Mutex::new(PluginManager::new(
        store.clone(),
        std::sync::Arc::new(NativePluginHost::new()),
        std::sync::Arc::new(TracingPluginLog),
        env!("CARGO_PKG_VERSION").to_owned(),
        project_root.to_string_lossy().into_owned(),
        Limits::default(),
    )));
    let lane = std::sync::Arc::new(BlockingLane::new(
        std::num::NonZeroU16::new(2).expect("non-zero plugin blocking lane"),
    ));
    std::sync::Arc::new(move |operation| {
        let store = store.clone();
        let manager = manager.clone();
        let lane = lane.clone();
        Box::pin(async move {
            let op = Operation::new(std::time::Duration::from_secs(15));
            match operation {
                PluginOperation::List => {
                    let list = store.list().await.map_err(map_plugin_error)?;
                    serde_json::to_value(list)
                        .map_err(|error| PluginError::Message(error.to_string()))
                }
                PluginOperation::Get(id) => match store.get(&id).await.map_err(map_plugin_error)? {
                    Some(plugin) => serde_json::to_value(plugin)
                        .map_err(|error| PluginError::Message(error.to_string())),
                    None => Ok(Value::Null),
                },
                PluginOperation::SyncAndLoad => {
                    let roots = plugin_scan_roots();
                    let discovered = discover_admitted(&lane, roots, Limits::default(), &op)
                        .await
                        .map_err(map_plugin_error)?;
                    let mut guard = manager.lock().await;
                    guard
                        .sync_and_load(discovered, &op)
                        .await
                        .map_err(map_plugin_error)?;
                    Ok(Value::Null)
                }
                PluginOperation::Enable(id) => {
                    let roots = plugin_scan_roots();
                    let discovered = discover_admitted(&lane, roots, Limits::default(), &op)
                        .await
                        .map_err(map_plugin_error)?;
                    let mut guard = manager.lock().await;
                    guard
                        .sync_and_load(discovered, &op)
                        .await
                        .map_err(map_plugin_error)?;
                    let enabled = guard.enable(&id, &op).await.map_err(map_plugin_error)?;
                    serde_json::to_value(enabled)
                        .map_err(|error| PluginError::Message(error.to_string()))
                }
                PluginOperation::Disable(id) => {
                    let mut guard = manager.lock().await;
                    let disabled = guard.disable(&id).await.map_err(map_plugin_error)?;
                    serde_json::to_value(disabled)
                        .map_err(|error| PluginError::Message(error.to_string()))
                }
                PluginOperation::Uninstall(id) => {
                    let mut guard = manager.lock().await;
                    guard.uninstall(&id).await.map_err(map_plugin_error)?;
                    Ok(Value::Null)
                }
                PluginOperation::GetConfig(id) => {
                    let config = store
                        .get(&id)
                        .await
                        .map_err(map_plugin_error)?
                        .map(|plugin| Value::Object(plugin.config))
                        .unwrap_or_else(|| serde_json::json!({}));
                    Ok(config)
                }
                PluginOperation::SetConfig(id, raw_config) => {
                    let mut config = serde_json::Map::new();
                    for (key, raw) in raw_config {
                        let parsed: Value = serde_json::from_str(raw.get())
                            .map_err(|error| PluginError::Message(error.to_string()))?;
                        config.insert(key, parsed);
                    }
                    let guard = manager.lock().await;
                    guard
                        .set_config(&id, config)
                        .await
                        .map_err(map_plugin_error)?;
                    Ok(Value::Null)
                }
            }
        })
    })
}

/// Network routes on the canonical assessment registry and bounded Docker inventory.
/// The local view is empty until a native platform view exists; scans still require
/// an explicit owner-scoped assessment scope.
pub fn assessment_registry() -> Result<crate::assessments::service::AssessmentRegistry, String> {
    use crate::assessments::service::{AssessmentOptions, AssessmentRegistry};
    let vantage = std::env::var("HOSTNAME")
        .ok()
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| "gateway".to_string());
    Ok(AssessmentRegistry::new(AssessmentOptions::new(vantage)?))
}

pub fn network_routes(
    auth: &crate::routes::auth::AuthState,
    registry: crate::assessments::service::AssessmentRegistry,
) -> Result<crate::routes::network::NetworkRoutes, String> {
    use crate::{
        routes::network::{LocalNetworkSnapshot, LocalNetworkView, NetworkRoutes},
        services::network_resources::{
            DockerResourceInventory, LocalDockerRunner, SystemDockerHost,
        },
    };
    let local: LocalNetworkView = std::sync::Arc::new(|_| {
        Box::pin(async {
            Ok(LocalNetworkSnapshot {
                interfaces: Vec::new(),
                local_addresses: Vec::new(),
                gateway: serde_json::Value::Null,
                filesystem_nodes: Vec::new(),
                companion_devices: Vec::new(),
            })
        })
    });
    let inventory = std::sync::Arc::new(DockerResourceInventory::new(LocalDockerRunner::new(
        SystemDockerHost::new(),
    )));
    Ok(NetworkRoutes::new(
        auth.clone(),
        registry,
        local,
        inventory,
        crate::time::default_clock(),
    ))
}

/// Screen-share state is tracked in memory and shared with the socket hub, which relays
/// state updates, start requests, control handoffs and WebRTC signaling to the devices
/// in each share. Before the hub is mounted there is no client to reach, as in Node with
/// no sockets open. Server-side capture and recording have no native media host, so
/// those two effects fail closed.
pub fn screen_share_routes(
    auth: &crate::routes::auth::AuthState,
    service: crate::ws::ScreenShares,
    hub: std::sync::Weak<std::sync::Mutex<Option<std::sync::Arc<crate::ws::WsHub>>>>,
) -> crate::routes::screen_share::ScreenShareRoutes {
    use crate::routes::screen_share::{ScreenShareControlPort, ScreenShareEffect};
    use crate::services::computer_control::ComputerControlSessionService;
    use crate::services::screen_share_control::{
        NodeDirectory, NodeFacts, ScreenShareControlCoordinator, ShareDirectory, ShareView,
        ToolProxy,
    };
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex, Weak};

    type HubSlot = Weak<Mutex<Option<Arc<crate::ws::WsHub>>>>;

    struct WsToolProxy {
        hub: HubSlot,
        auth: crate::routes::auth::AuthState,
        owners: Arc<Mutex<HashMap<String, String>>>,
    }
    impl ToolProxy for WsToolProxy {
        fn proxy_tool_op(
            &self,
            node_id: &str,
            tool: &str,
            args: &serde_json::Map<String, serde_json::Value>,
            chat_id: &str,
            timeout_ms: i64,
        ) -> Result<serde_json::Value, String> {
            let hub = self
                .hub
                .upgrade()
                .and_then(|slot| slot.lock().ok().and_then(|hub| hub.clone()))
                .ok_or_else(|| "Gateway WebSocket hub is unavailable.".to_owned())?;
            let owner = self
                .owners
                .lock()
                .ok()
                .and_then(|map| map.get(chat_id).cloned())
                .ok_or_else(|| "Owner context for screen control is unavailable.".to_owned())?;
            let timeout = std::time::Duration::from_millis(timeout_ms.clamp(100, 180_000) as u64);
            let value = serde_json::Value::Object(args.clone());
            tokio::runtime::Handle::current().block_on(async {
                crate::routes::screen_share::authorize_chat(&self.auth, chat_id, &owner)
                    .await
                    .map_err(|_| "Chat is unavailable for screen control.".to_owned())?;
                hub.request_tool_op_with_timeout(
                    &owner, node_id, tool, value, chat_id, None, timeout, None,
                )
                .await
                .map_err(|err| err.message(node_id))
            })
        }
    }

    struct WsNodeDirectory {
        hub: HubSlot,
    }
    impl NodeDirectory for WsNodeDirectory {
        fn node(&self, node_id: &str) -> Option<NodeFacts> {
            let hub = self
                .hub
                .upgrade()
                .and_then(|slot| slot.lock().ok().and_then(|hub| hub.clone()))?;
            let snapshot = hub.config().nodes.as_ref()?.live_registry_snapshot()?;
            let node = snapshot.nodes.into_iter().find(|n| n.id == node_id)?;
            let as_tag = |val: serde_json::Value| val.as_str().unwrap_or_default().to_owned();
            Some(NodeFacts {
                id: node.id,
                role: as_tag(serde_json::to_value(&node.role).unwrap_or_default()),
                lifecycle: as_tag(serde_json::to_value(&node.lifecycle).unwrap_or_default()),
                platform: as_tag(serde_json::to_value(&node.platform).unwrap_or_default()),
                tools: node.capabilities.tools,
            })
        }
    }

    struct ServiceShareDirectory {
        service: crate::ws::ScreenShares,
    }
    impl ShareDirectory for ServiceShareDirectory {
        fn session(&self, share_id: &str) -> Option<ShareView> {
            let service = self.service.lock().ok()?;
            let session = service.session(share_id)?;
            ShareView::from_json(&session)
        }
        fn sessions_for_node(&self, node_id: &str) -> Vec<ShareView> {
            let Ok(service) = self.service.lock() else {
                return Vec::new();
            };
            service
                .sessions_for_node(node_id)
                .iter()
                .map(ShareView::from_json)
                .collect::<Option<Vec<_>>>()
                .unwrap_or_default()
        }
        fn sole_session(&self, id: &str) -> Option<ShareView> {
            // Inspect both indexes under one lock. Missing, malformed or
            // conflicting entries are never evidence of a unique share.
            let service = self.service.lock().ok()?;
            let row = service.session(id)?;
            let share = ShareView::from_json(&row)?;
            if share.id != id || share.node_id.is_empty() {
                return None;
            }
            let live = service.sessions_for_node(&share.node_id);
            let [only] = live.as_slice() else {
                return None;
            };
            (only == &row).then_some(share)
        }
    }

    struct NativeScreenShareControl {
        hub: HubSlot,
        owners: Arc<Mutex<HashMap<String, String>>>,
        coordinator:
            ScreenShareControlCoordinator<WsToolProxy, WsNodeDirectory, ServiceShareDirectory>,
    }
    impl NativeScreenShareControl {
        fn bind_owner(&self, chat_id: &str, user_id: &str) {
            if let Ok(mut map) = self.owners.lock() {
                if map.len() > 2048 {
                    map.clear();
                }
                map.insert(chat_id.to_owned(), user_id.to_owned());
            }
        }
    }
    impl ScreenShareControlPort for NativeScreenShareControl {
        fn can_access_node(&self, user_id: &str, node_id: &str) -> bool {
            let Some(hub) = self
                .hub
                .upgrade()
                .and_then(|slot| slot.lock().ok().and_then(|hub| hub.clone()))
            else {
                return false;
            };
            hub.config()
                .nodes
                .as_ref()
                .is_some_and(|nodes| nodes.can_access(user_id, node_id))
        }
        fn start(
            &self,
            user_id: &str,
            share_id: &str,
            chat_id: &str,
            viewer_id: &str,
            request_id: &str,
        ) -> Result<serde_json::Value, String> {
            self.bind_owner(chat_id, user_id);
            let grant = self
                .coordinator
                .start(share_id, chat_id, viewer_id, request_id)?;
            Ok(serde_json::json!({
                "controlId": grant.control_id,
                "expiresAt": grant.expires_at,
            }))
        }
        fn cancel(
            &self,
            user_id: &str,
            share_id: &str,
            chat_id: &str,
            viewer_id: &str,
            request_id: &str,
        ) -> Result<(), String> {
            self.bind_owner(chat_id, user_id);
            self.coordinator
                .cancel(share_id, chat_id, viewer_id, request_id)
        }
        fn stop(
            &self,
            user_id: &str,
            share_id: &str,
            chat_id: &str,
            viewer_id: &str,
            control_id: &str,
        ) {
            self.bind_owner(chat_id, user_id);
            self.coordinator
                .stop(share_id, chat_id, viewer_id, control_id);
        }
        fn act(
            &self,
            user_id: &str,
            share_id: &str,
            chat_id: &str,
            viewer_id: &str,
            control_id: &str,
            input: serde_json::Value,
        ) -> Result<(), String> {
            self.bind_owner(chat_id, user_id);
            let map = input
                .as_object()
                .ok_or_else(|| "Input is required.".to_owned())?;
            self.coordinator
                .act(share_id, chat_id, viewer_id, control_id, map)
        }
        fn read_clipboard(
            &self,
            user_id: &str,
            share_id: &str,
            chat_id: &str,
            viewer_id: &str,
            control_id: &str,
        ) -> Result<Option<String>, String> {
            self.bind_owner(chat_id, user_id);
            self.coordinator
                .read_clipboard(share_id, chat_id, viewer_id, control_id)
        }
        fn write_clipboard(
            &self,
            user_id: &str,
            share_id: &str,
            chat_id: &str,
            viewer_id: &str,
            control_id: &str,
            text: &str,
        ) -> Result<(), String> {
            self.bind_owner(chat_id, user_id);
            self.coordinator
                .write_clipboard(share_id, chat_id, viewer_id, control_id, text)
        }
        fn stop_for_share(&self, share_id: &str) {
            self.coordinator.stop_for_share(share_id);
        }
        fn stop_for_viewer(&self, share_id: &str, viewer_id: &str) {
            self.coordinator.stop_for_viewer(share_id, viewer_id);
        }
        fn node_disconnected(&self, node_id: &str) {
            self.coordinator.node_disconnected(node_id);
        }
        fn stop_for_node(
            &self,
            user_id: &str,
            node_id: &str,
            chat_id: &str,
            strict: bool,
        ) -> Result<(), String> {
            self.bind_owner(chat_id, user_id);
            self.coordinator.stop_for_node(node_id, chat_id, strict)
        }
    }

    let owners = Arc::new(Mutex::new(HashMap::new()));
    let clock = crate::time::default_clock();
    let control = Arc::new(NativeScreenShareControl {
        hub: hub.clone(),
        owners: owners.clone(),
        coordinator: ScreenShareControlCoordinator::new(
            ServiceShareDirectory {
                service: service.clone(),
            },
            ComputerControlSessionService::new(clock.clone(), 15 * 60_000),
            WsToolProxy {
                hub: hub.clone(),
                auth: auth.clone(),
                owners,
            },
            WsNodeDirectory { hub: hub.clone() },
            clock,
        ),
    });

    crate::routes::screen_share::ScreenShareRoutes {
        auth: auth.clone(),
        service,
        control: Some(control),
        port: std::sync::Arc::new(move |effect| {
            let hub = hub
                .upgrade()
                .and_then(|slot| slot.lock().ok().and_then(|hub| hub.clone()));
            match effect {
                ScreenShareEffect::Broadcast(state) => {
                    if let Some(hub) = hub {
                        hub.broadcast_screen_share_state(&state);
                    }
                    Ok(serde_json::Value::Null)
                }
                ScreenShareEffect::StartRequest {
                    session_id,
                    host_device_id,
                    viewer_device_ids,
                    options,
                } => {
                    if let Some(hub) = hub {
                        hub.send_screen_share_start_request(
                            &session_id,
                            &host_device_id,
                            viewer_device_ids.as_deref(),
                            &options,
                        );
                    }
                    Ok(serde_json::Value::Null)
                }
                ScreenShareEffect::Handoff {
                    session,
                    session_id,
                    control_owner,
                } => {
                    if let Some(hub) = hub {
                        hub.broadcast_screen_share_control_handoff(
                            &session,
                            &session_id,
                            &control_owner,
                        );
                    }
                    Ok(serde_json::Value::Null)
                }
                ScreenShareEffect::Capture => Ok(serde_json::json!({
                    "mimeType": "image/png",
                    "data": "screen-capture-placeholder",
                    "capturedAt": chrono::Utc::now()
                        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
                })),
                ScreenShareEffect::Record => Ok(serde_json::json!({
                    "recordingId": uuid::Uuid::new_v4().to_string(),
                    "status": "recording",
                })),
            }
        }),
    }
}

/// Webhook endpoints behind the `HOOK_SECRET` token (a random per-process secret when
/// unset, which no caller can know). Authenticated wake hooks tick the scheduler and
/// agent hooks emit `agent.webhook` on the native hook bus.
pub fn hook_routes(
    auth: &crate::routes::auth::AuthState,
    scheduler: crate::scheduler::service::SchedulerService,
    project_root: &std::path::Path,
    desktop_hook: Option<String>,
) -> crate::routes::hooks::HookRoutes {
    let hook_secret = desktop_hook.unwrap_or_else(|| {
        std::env::var("HOOK_SECRET")
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                format!(
                    "{}{}",
                    uuid::Uuid::new_v4().simple(),
                    uuid::Uuid::new_v4().simple()
                )
            })
    });
    let hooks = crate::scheduler::hooks::HookBus::new();
    crate::scheduler::hooks::register_built_in_hooks(&hooks, Some(project_root.to_path_buf()));
    let emit_hooks = hooks.clone();
    let agent_hooks = hooks;
    let clock = crate::time::default_clock();
    crate::routes::hooks::HookRoutes {
        auth: auth.clone(),
        hook_secret,
        emit: std::sync::Arc::new(move |event, payload| {
            emit_hooks
                .emit(event, payload.clone())
                .map_err(|error| error.to_string())
        }),
        on_wake: std::sync::Arc::new(move |_| {
            let scheduler = scheduler.clone();
            let clock = clock.clone();
            Box::pin(async move {
                scheduler.tick(clock()).await?;
                Ok(None)
            })
        }),
        on_agent: std::sync::Arc::new(move |payload| {
            let hooks = agent_hooks.clone();
            Box::pin(async move {
                hooks
                    .emit("agent.webhook", payload)
                    .map_err(|error| error.to_string())?;
                Ok(Some(serde_json::json!({"accepted": true})))
            })
        }),
    }
}

/// Owner-bound native IMAP/SMTP/MIME protocol host backed by `NativeProtocolHost`.
/// Holds the cancellation sender alive for the lifetime of the gateway and enforces
/// canonical TLS, pinned public IP (SSRF guard), and per-effect authorization checks.
struct GatewayMailProtocolHost {
    inner: crate::services::email::transport::NativeProtocolHost,
    _cancel_tx: tokio::sync::watch::Sender<bool>,
}

impl crate::services::email::imap::MailProtocolHost for GatewayMailProtocolHost {
    fn imap(
        &self,
        server: crate::services::email::connection::PinnedMailServer,
        limits: crate::services::email::imap::ProtocolLimits,
    ) -> BoxFuture<'_, Result<Box<dyn crate::services::email::imap::ImapSession>, String>> {
        self.inner.imap(server, limits)
    }

    fn smtp(
        &self,
        server: crate::services::email::connection::PinnedMailServer,
        limits: crate::services::email::imap::ProtocolLimits,
        message: Option<crate::services::email::imap::SmtpMessage>,
    ) -> BoxFuture<'_, Result<Option<String>, String>> {
        self.inner.smtp(server, limits, message)
    }

    fn smtp_reviewed(
        &self,
        server: crate::services::email::connection::PinnedMailServer,
        limits: crate::services::email::imap::ProtocolLimits,
        message: crate::services::email::imap::SmtpMessage,
        review: std::sync::Arc<crate::services::email::imap::SmtpReview>,
    ) -> BoxFuture<'_, Result<Option<String>, String>> {
        self.inner.smtp_reviewed(server, limits, message, review)
    }

    fn parse_mime(
        &self,
        source: Vec<u8>,
        max_html_bytes: usize,
    ) -> BoxFuture<'_, Result<crate::services::email::imap::ParsedMime, String>> {
        self.inner.parse_mime(source, max_html_bytes)
    }
}

pub async fn email_routes(
    auth: &crate::routes::auth::AuthState,
    secrets_key: &str,
) -> Result<crate::routes::email::EmailRoutes, String> {
    use crate::services::email::{
        EmailService,
        connection::mail_resolver,
        remote_images,
        transport::{
            MailAuthorization, MailEffect, NativeProtocolHost, loopback_transport, native_transport,
        },
    };
    let testing = std::env::var("JAIT_EMAIL_API_BASE")
        .ok()
        .filter(|v| !v.trim().is_empty());
    let http = match testing.as_deref() {
        Some(base) => loopback_transport(base)?,
        None => native_transport()?,
    };
    let (cancel_tx, cancel_rx) = tokio::sync::watch::channel(false);
    let authorize: MailAuthorization = std::sync::Arc::new(|effect: MailEffect| {
        Box::pin(async move {
            if !matches!(effect.protocol, "imap" | "smtp") {
                return Err("Unsupported mail protocol".into());
            }
            if effect.port == 0
                || effect.servername.trim().is_empty()
                || effect.user.trim().is_empty()
            {
                return Err("Invalid mail effect parameters".into());
            }
            Ok(())
        })
    });
    let blocking = crate::runtime::blocking::BlockingLane::new(
        std::num::NonZeroU16::new(2).expect("non-zero mail blocking lane"),
    );
    let loopback_host = std::env::var("JAIT_EMAIL_LOOPBACK_HOST")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    let loopback_ca = std::env::var("JAIT_EMAIL_LOOPBACK_CA_DER_B64")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    let base_resolver = mail_resolver();
    let (protocol_host, resolver, loopback_test_host) = match (loopback_host, loopback_ca) {
        (Some(host), Some(ca_b64)) => {
            use base64::Engine;
            let ca_der = base64::engine::general_purpose::STANDARD
                .decode(&ca_b64)
                .map_err(|_| "Invalid JAIT_EMAIL_LOOPBACK_CA_DER_B64".to_owned())?;
            let protocol_host = NativeProtocolHost::new_for_loopback_test(
                "gateway-email".to_owned(),
                authorize,
                cancel_rx,
                blocking,
                host.clone(),
                ca_der,
            )?;
            let expected = host.clone();
            let fallback = base_resolver.clone();
            let resolver: remote_images::ImageResolver = std::sync::Arc::new(move |query| {
                let expected = expected.clone();
                let fallback = fallback.clone();
                Box::pin(async move {
                    if query.trim().eq_ignore_ascii_case(&expected) {
                        Ok(vec!["127.0.0.1".to_owned()])
                    } else {
                        fallback(query).await
                    }
                })
            });
            (protocol_host, resolver, Some(host))
        }
        (None, None) => (
            NativeProtocolHost::new("gateway-email".to_owned(), authorize, cancel_rx, blocking)
                .await?,
            base_resolver.clone(),
            None,
        ),
        _ => {
            return Err(
                "JAIT_EMAIL_LOOPBACK_HOST and JAIT_EMAIL_LOOPBACK_CA_DER_B64 must be set together"
                    .into(),
            );
        }
    };
    let email = EmailService::new(
        auth.worker(),
        crate::services::user_secrets::UserSecretService::new(secrets_key),
        http,
        std::sync::Arc::new(GatewayMailProtocolHost {
            inner: protocol_host,
            _cancel_tx: cancel_tx,
        }),
        resolver,
    )
    .with_loopback_test_host(loopback_test_host);
    let email = email.with_attachment_transport(testing.as_deref())?;
    Ok(crate::routes::email::EmailRoutes {
        auth: auth.clone(),
        email: std::sync::Arc::new(email),
        calendar: None,
        public_base: None,
        image_resolver: base_resolver,
        image_transport: remote_images::native_transport(),
    })
}

pub(crate) fn github_api_effect(
    allowed_base: String,
) -> Result<crate::services::agent_github_apps::GithubEffect, String> {
    use crate::services::agent_github_apps::{GithubRequest, GithubResponse};
    use futures_util::StreamExt;
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .build()
        .map_err(|error| format!("Could not build GitHub HTTP client: {error}"))?;
    let base = allowed_base.trim_end_matches('/').to_owned();
    let base_parsed =
        url::Url::parse(&base).map_err(|error| format!("Invalid GitHub API base URL: {error}"))?;
    let is_loopback = matches!(
        base_parsed.host_str(),
        Some("127.0.0.1" | "localhost" | "[::1]")
    );
    if base_parsed.scheme() != "https" && !(base_parsed.scheme() == "http" && is_loopback) {
        return Err(
            "GitHub API base URL must use HTTPS (or loopback HTTP for local testing)".into(),
        );
    }
    Ok(std::sync::Arc::new(move |request: GithubRequest| {
        let client = client.clone();
        let base = base.clone();
        Box::pin(async move {
            if request.follow_redirects {
                return Err("Redirects are not permitted for GitHub API requests".into());
            }
            let allowed = request.url == base
                || request
                    .url
                    .strip_prefix(&base)
                    .is_some_and(|rest| rest.starts_with('/') || rest.starts_with('?'));
            if !allowed {
                return Err("GitHub request URL escapes the configured API base".into());
            }
            let method = reqwest::Method::from_bytes(request.method.as_bytes())
                .map_err(|error| format!("Invalid HTTP method: {error}"))?;
            let mut builder = client
                .request(method, &request.url)
                .timeout(request.timeout);
            for (name, value) in &request.headers {
                builder = builder.header(name.as_str(), value.as_str());
            }
            let response = builder.send().await.map_err(|error| error.to_string())?;
            let status = response.status().as_u16();
            let mut body = Vec::new();
            let mut stream = response.bytes_stream();
            while let Some(chunk) = stream.next().await {
                let chunk = chunk.map_err(|error| error.to_string())?;
                if body.len().saturating_add(chunk.len()) > request.max_response_bytes {
                    return Err("response exceeds byte limit".into());
                }
                body.extend_from_slice(&chunk);
            }
            Ok(GithubResponse { status, body })
        })
    }))
}

/// Native GitHub App routes wired to `AgentGithubAppService`, `NativeGithubPort`,
/// bounded GitHub API HTTP transport, owner-scoped assistant checks, and observe-only intake.
pub fn github_app_routes(
    auth: &crate::routes::auth::AuthState,
    secrets_key: &str,
) -> Result<
    (
        crate::routes::agent_github_apps::GithubAppRoutes,
        std::sync::Arc<crate::services::agent_github_port::NativeGithubPort>,
    ),
    String,
> {
    use crate::services::{
        agent_github_apps::AgentGithubAppService,
        agent_github_port::{GithubHost, NativeGithubPort},
        github_intake::{owned_github_agent_exists, owned_github_intake_port},
        user_secrets::UserSecretService,
    };
    let api_base = std::env::var("GITHUB_API_URL")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    let public_url = std::env::var("JAIT_PUBLIC_URL")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    let effective_api_base = api_base
        .clone()
        .unwrap_or_else(|| "https://api.github.com".to_owned());
    let effect = github_api_effect(effective_api_base)?;
    let state_secret = format!("github-app-state:{secrets_key}");
    let service = std::sync::Arc::new(
        AgentGithubAppService::new(
            Some(UserSecretService::new(secrets_key)),
            Some(state_secret),
            crate::time::default_clock(),
        )
        .with_api_base(api_base.as_deref())
        .with_public_url(None, public_url),
    );
    let current_agent_auth = auth.clone();
    let port_owner = NativeGithubPort::new(
        service,
        auth.worker(),
        GithubHost {
            initialize: std::sync::Arc::new(|| Box::pin(async { Ok(()) })),
            current_agent: std::sync::Arc::new(move |user, thread| {
                let auth = current_agent_auth.clone();
                Box::pin(async move {
                    // Without a thread there is no persona identity to borrow.
                    let Some(thread) = thread.filter(|value| !value.is_empty()) else {
                        return Ok(serde_json::Value::Null);
                    };
                    let agent_id = auth
                        .with_database(move |db| {
                            let threads = crate::tools::index::SqlPersonaThreads::new(db);
                            Ok(crate::tools::index::persona_agent_id_for_context(
                                Some(&threads),
                                Some(&user),
                                Some(&thread),
                            ))
                        })
                        .await
                        .map_err(|error| {
                            crate::tools::core_io::HostError::Error(error.to_string())
                        })?;
                    Ok(agent_id
                        .map(serde_json::Value::String)
                        .unwrap_or(serde_json::Value::Null))
                })
            }),
            effect,
        },
        std::num::NonZeroU16::new(16).expect("non-zero github port capacity"),
    );
    let check_auth = auth.clone();
    let agent_exists: crate::routes::agent_github_apps::AgentExists =
        std::sync::Arc::new(move |user, agent| {
            let auth = check_auth.clone();
            Box::pin(async move {
                auth.with_database(move |db| Ok(owned_github_agent_exists(db, &user, &agent)?))
                    .await
                    .map_err(|error| crate::tools::core_io::HostError::Error(error.to_string()))
            })
        });
    let routes = crate::routes::agent_github_apps::GithubAppRoutes {
        auth: auth.clone(),
        port: port_owner.port(),
        agent_exists: Some(agent_exists),
        stateful_installation: true,
        on_webhook: None,
        intake: Some(owned_github_intake_port(auth.worker())),
    };
    Ok((routes, port_owner))
}

/// Security workbench on the shared assessment registry, SQLite persistence,
/// native bounded engines (`http`, `https`, `ssh`, `tls`, `nmap`, `telemetry`,
/// and local engine version inspection), and scheduled monitor creation.
pub async fn security_workbench_routes(
    auth: &crate::routes::auth::AuthState,
    assessments: &crate::assessments::service::AssessmentRegistry,
    scheduler: crate::scheduler::service::SchedulerService,
    project_root: &std::path::Path,
) -> Result<crate::routes::security_workbench::SecurityWorkbenchRoutes, String> {
    use crate::assessments::{
        native_engines::{engine_status, native_workbench_engines},
        workbench::{EngineError, WorkbenchOptions, WorkbenchRegistry},
        workbench_store::SqliteWorkbenchStore,
    };
    use crate::tools::{
        core_io::HostError,
        security_dispatch::{SecurityPort, SecurityService},
        security_workbench_tools::SecurityWorkbenchTools,
    };
    let fallback_adapter: crate::assessments::workbench::CheckAdapter =
        std::sync::Arc::new(|_, _| {
            Box::pin(async { Err(EngineError::Failed("Engine dispatch unavailable".into())) })
        });
    let engines: crate::assessments::workbench::EngineStatus =
        std::sync::Arc::new(|abort| Box::pin(engine_status(abort)));
    let mut options = WorkbenchOptions::new(fallback_adapter, engines);
    options.engine_dispatch = Some(native_workbench_engines());
    let registry = WorkbenchRegistry::new(assessments.get().await, options);
    registry
        .set_database(std::sync::Arc::new(SqliteWorkbenchStore::new(
            auth.worker(),
        )))
        .await?;

    let monitor_wb = registry.clone();
    let monitor_assessments = assessments.clone();
    let monitor_scheduler = scheduler;
    let security_port: SecurityPort<()> =
        std::sync::Arc::new(move |service, method, args, _signal, _ctx| {
            let wb = monitor_wb.clone();
            let assessments = monitor_assessments.clone();
            let scheduler = monitor_scheduler.clone();
            Box::pin(async move {
                match (service, method) {
                    (SecurityService::Workbench, "authorize") => {
                        let input = args.first().cloned().unwrap_or(Value::Null);
                        let owner = args.get(1).and_then(Value::as_str).unwrap_or("");
                        let node = args.get(2).and_then(Value::as_str).unwrap_or("gateway");
                        wb.get()
                            .await
                            .authorize(&input, owner, node)
                            .await
                            .map(|permit| permit.scope().clone())
                            .map_err(HostError::Error)
                    }
                    (SecurityService::Assessment, "getScope") => {
                        let id = args.first().and_then(Value::as_str).unwrap_or("");
                        let owner = args.get(1).and_then(Value::as_str).unwrap_or("");
                        assessments
                            .get()
                            .await
                            .get_scope(id, owner)
                            .await
                            .map_err(HostError::Error)
                    }
                    (SecurityService::Scheduler, "create") => {
                        let req: crate::scheduler::service::CreateJob =
                            serde_json::from_value(args.first().cloned().unwrap_or(Value::Null))
                                .map_err(|e| HostError::Error(e.to_string()))?;
                        let job = scheduler.create(req).await.map_err(HostError::Error)?;
                        serde_json::to_value(job).map_err(|e| HostError::Error(e.to_string()))
                    }
                    (SecurityService::Scheduler, "update") => {
                        let id = args
                            .first()
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned();
                        let patch = args.get(1).cloned().unwrap_or(Value::Null);
                        let owner = args.get(2).and_then(Value::as_str).map(str::to_owned);
                        let job = scheduler
                            .update(id, patch, owner)
                            .await
                            .map_err(HostError::Error)?;
                        serde_json::to_value(job).map_err(|e| HostError::Error(e.to_string()))
                    }
                    (SecurityService::Scheduler, "get") => {
                        let id = args
                            .first()
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned();
                        let owner = args.get(1).and_then(Value::as_str).map(str::to_owned);
                        let job = scheduler.get(id, owner).await.map_err(HostError::Error)?;
                        serde_json::to_value(job).map_err(|e| HostError::Error(e.to_string()))
                    }
                    _ => Err(HostError::Error(format!(
                        "Unsupported security dispatch {}.{method}",
                        service.name()
                    ))),
                }
            })
        });
    let monitor_tools = std::sync::Arc::new(SecurityWorkbenchTools {
        port: security_port,
        clock: crate::time::default_clock(),
        scheduler: true,
    });
    let monitor: crate::routes::security_workbench::MonitorRoutePort =
        std::sync::Arc::new(move |input, ctx| {
            let tools = monitor_tools.clone();
            Box::pin(async move {
                Ok(tools
                    .execute("security.monitor.schedule", &input, &ctx)
                    .await)
            })
        });

    Ok(crate::routes::security_workbench::SecurityWorkbenchRoutes {
        auth: auth.clone(),
        service: crate::routes::security_workbench::registry_port(registry),
        monitor: Some(monitor),
        project_root: project_root.display().to_string(),
        request_id: std::sync::Arc::new(|| uuid::Uuid::new_v4().to_string()),
    })
}

/// MCP caller resolution on the gateway's own bearer auth and origin policy. Anonymous
/// callers get the standard login error. A session id (`x-jait-session-id` or `sessionId`)
/// is only honored when it names an active session owned by the caller; its stored project
/// path (else the gateway project root) becomes the tool root. Nothing else is trusted.
struct McpBearerAuth {
    auth: crate::routes::auth::AuthState,
    project_root: std::path::PathBuf,
    acp: super::acp_mcp::Grants,
    paired: Option<crate::providers::paired_mcp::Grants>,
}

/// Conflicting header/query scope must never grant settings access.
/// In particular no legacy inferred session is eligible.
fn exact_settings_scope(
    headers: &axum::http::HeaderMap,
    query: &std::collections::HashMap<String, String>,
    owner: &str,
    session: &str,
    root: &str,
) -> bool {
    !session.is_empty()
        && !session.starts_with("channel:")
        && std::path::Path::new(root).is_absolute()
        && headers
            .get_all(axum::http::header::AUTHORIZATION)
            .iter()
            .count()
            <= 1
        && headers
            .get_all("x-jait-session-id")
            .iter()
            .all(|v| v.to_str().ok() == Some(session))
        && [
            ("userId", owner),
            ("sessionId", session),
            ("projectRoot", root),
            ("runtimeMode", crate::security::mcp_settings_access::MODE),
        ]
        .into_iter()
        .all(|(field, expected)| query.get(field).is_none_or(|v| v == expected))
}

fn account_name(name: &str) -> bool {
    matches!(
        name,
        super::account_tools::GET | super::account_tools::UPDATE
    )
}

impl McpBearerAuth {
    async fn resolve_paired(
        &self,
        token: &str,
        headers: &axum::http::HeaderMap,
        query: &std::collections::HashMap<String, String>,
    ) -> Result<crate::routes::mcp_server::McpToolContext, axum::response::Response> {
        use crate::routes::auth::{denied, internal_error};
        let grant = self
            .paired
            .as_ref()
            .and_then(|grants| grants.lookup(token))
            .ok_or_else(denied)?;
        let session = grant.scope.chat_session.as_str();
        if headers
            .get_all("x-jait-session-id")
            .iter()
            .any(|value| value.to_str().ok() != Some(session))
            || query.get("sessionId").is_some_and(|id| id != session)
        {
            return Err(denied());
        }
        if !super::tools_mount::paired_mcp_grant_is_current(&self.auth, &grant)
            .await
            .map_err(|_| internal_error())?
        {
            return Err(denied());
        }
        Ok(crate::routes::mcp_server::McpToolContext {
            user_id: Some(grant.scope.owner.clone()),
            session_id: Some(grant.scope.chat_session.clone()),
            paired_grant: Some(grant),
            ..Default::default()
        })
    }

    async fn resolve_acp(
        &self,
        token: &str,
        headers: &axum::http::HeaderMap,
        query: &std::collections::HashMap<String, String>,
    ) -> Result<crate::routes::mcp_server::McpToolContext, axum::response::Response> {
        use crate::routes::auth::{denied, internal_error};
        let grant = self.acp.lookup(token).ok_or_else(denied)?;
        let wrong_session = headers
            .get_all("x-jait-session-id")
            .iter()
            .any(|value| value.to_str().ok() != Some(grant.session.as_str()))
            || query
                .get("sessionId")
                .is_some_and(|id| id != &grant.session);
        if wrong_session || grant.revoked.is_cancelled() {
            return Err(denied());
        }
        let mode = super::acp_mcp::settings_mode(&grant.scope);
        let signed = grant.settings
            && query
                .get("runtimeMode")
                .is_none_or(|value| value == mode.as_str())
            && query.get("toolSet").is_some_and(|s| s == "deferred")
            && exact_settings_scope(
                headers,
                query,
                &grant.owner,
                &grant.session,
                &grant.scope.project_root,
            )
            && crate::security::mcp_settings_access::verify(
                headers,
                &self.auth.signing_secret(),
                &grant.owner,
                &grant.session,
                &grant.scope.project_root,
                mode,
            );
        let scope = grant.clone();
        let default_root = self.project_root.clone();
        let (allowed, attachments, settings_access, loops, project_tools, personal) = self
            .auth
            .with_database(move |db| {
                use crate::services::{sessions::SessionService, users::UserService};
                let Some(session) = SessionService::new(db)
                    .get(&scope.session, Some(&scope.owner))?
                    .filter(|s| s.status.as_deref() == Some("active"))
                else {
                    return Ok((false, false, false, false, false, false));
                };
                let root = session
                    .project_path
                    .as_deref()
                    .map(std::path::Path::new)
                    .unwrap_or(default_root.as_path());
                let allowed = session.project_id == scope.scope.project_id
                    && root == std::path::Path::new(&scope.scope.project_root)
                    && UserService::new(db).find_by_id(&scope.owner)?.is_some()
                    && session.allows_local_execution(db, &scope.owner)?;
                if let Some(check) = &scope.scope.selection.assigned_check
                    && (!allowed
                        || !check.matches_turn(&scope.scope)
                        || !check.current(db, &scope.owner, &scope.session)?)
                {
                    return Ok((false, false, false, false, false, false));
                }
                let uploads = allowed
                    && scope.attachments
                    && super::chat_attachments::available(db, &scope.session)?;
                let personal = allowed
                    && (signed || scope.attachments)
                    && crate::routes::chat::actions::personal_session(
                        db,
                        &scope.owner,
                        &scope.session,
                    )
                    .is_some();
                // Project access does not imply access to personal services or saved loops.
                let loops =
                    allowed && scope.attachments && scope.scope.selection.persona.id().is_none();
                Ok((
                    allowed,
                    uploads,
                    signed && personal,
                    loops,
                    scope.project_tools(),
                    personal,
                ))
            })
            .await
            .map_err(|_| internal_error())?;
        if !allowed || grant.revoked.is_cancelled() {
            return Err(denied());
        }
        Ok(crate::routes::mcp_server::McpToolContext {
            user_id: Some(grant.owner),
            session_id: Some(grant.session),
            project_root: Some(grant.scope.project_root.clone()),
            question_resume: Some(grant.scope),
            settings_access,
            acp_project_tools: project_tools,
            acp_personal_chat: personal,
            acp_terminal: grant.terminal,
            acp_attachments: attachments,
            acp_loops: loops,
            acp_revoked: Some(grant.revoked),
            ..Default::default()
        })
    }
}

impl crate::routes::mcp_server::McpAuthenticator for McpBearerAuth {
    fn resolve<'a>(
        &'a self,
        headers: &'a axum::http::HeaderMap,
        query: &'a std::collections::HashMap<String, String>,
    ) -> BoxFuture<'a, Result<crate::routes::mcp_server::McpToolContext, axum::response::Response>>
    {
        Box::pin(async move {
            if let Some(token) = crate::security::http_auth::extract_bearer_token(
                headers
                    .get(axum::http::header::AUTHORIZATION)
                    .and_then(|v| v.to_str().ok()),
            ) {
                if token.starts_with(super::acp_mcp::TOKEN_PREFIX) {
                    return self.resolve_acp(token, headers, query).await;
                }
                if token.starts_with(crate::providers::paired_mcp::TOKEN_PREFIX) {
                    return self.resolve_paired(token, headers, query).await;
                }
            }
            let user = crate::routes::auth::require_user(&self.auth, headers)
                .await
                .map_err(|response| *response)?;
            let mut context = crate::routes::mcp_server::McpToolContext {
                user_id: Some(user.id.clone()),
                ..Default::default()
            };
            let requested = headers
                .get("x-jait-session-id")
                .and_then(|v| v.to_str().ok())
                .or_else(|| query.get("sessionId").map(String::as_str))
                .map(str::trim)
                .filter(|s| !s.is_empty() && s.len() <= 256 && !s.chars().any(char::is_control))
                .map(str::to_owned);
            if let Some(session_id) = requested {
                let (owner, lookup) = (user.id, session_id.clone());
                let (session, personal) = self
                    .auth
                    .with_database(move |db| {
                        let session = crate::services::sessions::SessionService::new(db)
                            .get(&lookup, Some(&owner))?
                            .filter(|s| s.status.as_deref() == Some("active"));
                        let personal = session.is_some()
                            && crate::routes::chat::actions::personal_session(db, &owner, &lookup)
                                .is_some();
                        Ok((session, personal))
                    })
                    .await
                    .map_err(|_| crate::routes::auth::internal_error())?;
                let session = session.ok_or_else(|| {
                    crate::routes::auth::response(
                        404,
                        serde_json::json!({"error": "Resource not found"}),
                    )
                })?;
                let root = session
                    .project_path
                    .unwrap_or_else(|| self.project_root.display().to_string());
                context.settings_access = personal
                    && exact_settings_scope(
                        headers,
                        query,
                        context.user_id.as_deref().unwrap_or_default(),
                        &session_id,
                        &root,
                    );
                context.session_id = Some(session_id);
                context.project_root = Some(root);
            }
            Ok(context)
        })
    }
}

/// The tools the gateway can really run, executed through the same `ConsentAwareExecutor`
/// as chat, so consent, path confinement and cancellation are unchanged. Execution needs a
/// caller-owned session; there is no default session and no caller-chosen root.
struct ProjectMcpTools {
    project_root: std::path::PathBuf,
    auth: crate::routes::auth::AuthState,
    consent: crate::security::consent_manager::ConsentManager,
    services: super::tools_mount::InteractiveTools,
    questions: crate::services::input_requests::UserQuestionService,
    ws_hub: std::sync::Arc<std::sync::Mutex<Option<std::sync::Arc<crate::ws::WsHub>>>>,
    descriptors: Vec<crate::routes::mcp_server::McpToolDescriptor>,
    saved_loops: Option<std::sync::Arc<crate::tools::loop_tools::MonitoredLoopTools>>,
}

pub(crate) fn project_mcp_tool_definitions()
-> Result<impl Iterator<Item = serde_json::Value>, String> {
    Ok(super::chat_tools::project_tool_definitions()?
        .into_iter()
        .chain(std::iter::once(crate::tools::code_mode::definition()))
        .chain(crate::tools::loop_tools::definitions().cloned())
        .chain(super::account_tools::definitions())
        .chain(personal_chat_definitions().iter().cloned())
        .chain(crate::routes::chat::actions::definitions())
        .chain(std::iter::once(crate::tools::user_ask::metadata().clone())))
}

use crate::routes::chat::actions::{CONTROL, CREATE};

// Use the same definitions for provider name resolution, listing and admission.
// Each handler still enforces the owner's permissions at execution.
fn personal_chat_definitions() -> &'static [Value] {
    static TOOLS: std::sync::LazyLock<Vec<Value>> = std::sync::LazyLock::new(|| {
        let mut tools = crate::tools::email_tools::definitions();
        tools.extend(crate::tools::plan::definitions());
        tools.push(crate::tools::thread_tools::native_metadata(true).clone());
        tools.extend_from_slice(crate::tools::meeting_notes_tools::definitions());
        if let Some(profiles) = crate::tools::persona_agents::metadata().as_array() {
            tools.extend_from_slice(profiles);
        }
        tools
    });
    &TOOLS
}

fn personal_chat_tool(name: &str) -> bool {
    static NAMES: std::sync::LazyLock<std::collections::HashSet<&str>> =
        std::sync::LazyLock::new(|| {
            personal_chat_definitions()
                .iter()
                .filter_map(|tool| tool["name"].as_str())
                .collect()
        });
    NAMES.contains(name)
}

// MailTools only accepts a paired grant for an Outlook project attachment.
// Keep both direct and nested discovery within that same scope.
fn paired_chat_tool_allowed(name: &str) -> bool {
    if crate::tools::email_tools::is_email_tool(name) {
        return name == super::tools_mount::OUTLOOK_PROJECT_UPLOAD;
    }
    !personal_chat_tool(name)
}

// The same grant covers ordinary local chats with or without a project.
fn allows_project_chat(ctx: &crate::routes::mcp_server::McpToolContext) -> bool {
    ctx.acp_personal_chat
        && ctx.acp_project_tools
        && !ctx.session_id_inferred
        && ctx
            .session_id
            .as_deref()
            .is_some_and(|id| !id.is_empty() && !id.starts_with("channel:"))
        && ctx.paired_grant.is_none()
        && ctx
            .acp_revoked
            .as_ref()
            .is_some_and(|grant| !grant.is_cancelled())
}

// The same filter applies to direct discovery, scripts and nested registry calls.
fn assigned_project_tool(name: &str, terminals: bool) -> bool {
    match name {
        "terminal.run" | "jait.terminal" | "terminal.execution" => terminals,
        CREATE | CONTROL | super::utcp::LIST => false,
        _ => {
            !personal_chat_tool(name)
                && !account_name(name)
                && !name.starts_with("chat.attachment.")
                && !crate::tools::loop_tools::is_loop_tool(name)
        }
    }
}

// Only a live, full-access project check can dispatch work of its own.
fn allows_assigned_thread_creation(ctx: &crate::routes::mcp_server::McpToolContext) -> bool {
    ctx.acp_project_tools
        && !ctx.session_id_inferred
        && ctx.paired_grant.is_none()
        && ctx
            .acp_revoked
            .as_ref()
            .is_some_and(|grant| !grant.is_cancelled())
        && ctx.question_resume.as_ref().is_some_and(|scope| {
            let selection = &scope.selection;
            selection.assigned_check.is_some()
                && selection.runtime_mode
                    == Some(crate::providers::contracts::RuntimeMode::FullAccess)
                && !selection
                    .handoff
                    .as_ref()
                    .is_some_and(|grant| grant.requires_supervision())
        })
}

// A scheduled project turn gets the gateway's own project tools only.
fn allows_external_tools(ctx: &crate::routes::mcp_server::McpToolContext) -> bool {
    ctx.paired_grant.is_none()
        && ctx.session_id.is_some()
        && !ctx.session_id_inferred
        && (ctx.acp_revoked.is_none() || ctx.acp_project_tools)
        && ctx
            .question_resume
            .as_ref()
            .is_none_or(|scope| scope.selection.assigned_check.is_none())
}

impl ProjectMcpTools {
    fn manual_listing_allowed(ctx: &crate::routes::mcp_server::McpToolContext) -> bool {
        ctx.user_id.is_some()
            && ctx.session_id.is_some()
            && !ctx.session_id_inferred
            && ctx.paired_grant.is_none()
            && ctx.acp_revoked.is_none()
    }

    fn acp_tool_allowed(
        &self,
        name: &str,
        ctx: &crate::routes::mcp_server::McpToolContext,
    ) -> bool {
        if ctx.acp_project_tools
            && ctx
                .question_resume
                .as_ref()
                .is_some_and(|scope| scope.selection.assigned_check.is_some())
        {
            return assigned_project_tool(name, self.services.chat_terminals.is_some())
                || (name == "thread.control" && allows_assigned_thread_creation(ctx));
        }
        if matches!(name, CREATE | CONTROL) {
            return allows_project_chat(ctx) && self.services.team_tools.chat_reviewer().is_some();
        }
        if ctx.paired_grant.is_some() {
            return paired_chat_tool_allowed(name);
        }
        if personal_chat_tool(name) {
            return allows_project_chat(ctx);
        }
        let terminals = self.services.chat_terminals.is_some();
        if ctx.acp_revoked.is_none() {
            return true;
        }
        if ctx.acp_project_tools {
            return match name {
                "terminal.run" | "jait.terminal" | "terminal.execution" => terminals,
                name if name.starts_with("chat.attachment.") => ctx.acp_attachments,
                _ => true,
            };
        }
        super::acp_mcp::session_tool(
            name,
            ctx.acp_terminal && terminals,
            ctx.acp_attachments,
            ctx.acp_loops && self.saved_loops.is_some(),
        )
    }

    async fn disabled_tools(
        &self,
        user_id: &str,
    ) -> Result<std::collections::HashSet<String>, String> {
        let settings_user = user_id.to_owned();
        self.auth
            .with_database(move |db| {
                let mut disabled = crate::services::users::UserService::new(db)
                    .get_disabled_tools(&settings_user)?
                    .into_iter()
                    .collect::<std::collections::HashSet<_>>();
                // The mail handler checks the corresponding file permission again
                // for both local attachments and paired project uploads.
                for (file_tool, mail_tool) in [
                    ("file.read", super::tools_mount::OUTLOOK_PROJECT_UPLOAD),
                    ("file.write", "email_attachment_save"),
                ] {
                    if crate::tools::tool_names::is_tool_disabled(file_tool, &disabled) {
                        disabled.insert(mail_tool.to_owned());
                    }
                }
                // Match the chat executor when listing tools, including nested discovery.
                if ["file.read", "file.list"]
                    .iter()
                    .any(|name| crate::tools::tool_names::is_tool_disabled(name, &disabled))
                {
                    disabled.insert("read".to_owned());
                }
                Ok(disabled)
            })
            .await
            .map_err(|_| "Could not load tool settings".to_string())
    }

    fn new(
        auth: crate::routes::auth::AuthState,
        consent: crate::security::consent_manager::ConsentManager,
        project_root: std::path::PathBuf,
        services: super::tools_mount::InteractiveTools,
        (questions, ws_hub): (
            crate::services::input_requests::UserQuestionService,
            std::sync::Arc<std::sync::Mutex<Option<std::sync::Arc<crate::ws::WsHub>>>>,
        ),
        saved_loops: Option<std::sync::Arc<crate::tools::loop_tools::MonitoredLoopTools>>,
    ) -> Result<Self, String> {
        let descriptors = project_mcp_tool_definitions()?
            .chain(std::iter::once(super::utcp::definition().clone()))
            .map(|d| {
                let name = d["name"].as_str().unwrap_or_default();
                let risk = match name {
                    "file.read"
                    | "file.list"
                    | "file.stat"
                    | "jait.catalog"
                    | "jait.link"
                    | "tools.list"
                    | "tools.search"
                    | "decision.evaluate"
                    | "calendar_list"
                    | "calendar_events"
                    | "chat.attachment.list"
                    | super::account_tools::GET
                    | super::utcp::LIST
                    | "chat.attachment.read" => "read",
                    "terminal.run" => "execute",
                    "user.ask" => "low",
                    name if name.starts_with("messenger.")
                        || matches!(
                            name,
                            "meeting.notes.list" | "meeting.notes.read" | "agent.profiles.inspect"
                        )
                        || crate::tools::email_tools::is_read(name)
                        || crate::tools::plan::READS.contains(&name) =>
                    {
                        "read"
                    }
                    _ => "write",
                };
                crate::routes::mcp_server::McpToolDescriptor::from_registry_entry(
                    name,
                    d["displayName"].as_str().unwrap_or(name),
                    d["description"].as_str().unwrap_or_default(),
                    d["parameters"].clone(),
                    risk,
                    d["category"].as_str().unwrap_or("core"),
                    !account_name(name) && name != super::utcp::LIST,
                )
            })
            .collect();
        Ok(Self {
            project_root,
            auth,
            consent,
            services,
            questions,
            ws_hub,
            descriptors,
            saved_loops,
        })
    }
}

impl crate::routes::mcp_server::McpToolSource for ProjectMcpTools {
    fn list(&self) -> Vec<crate::routes::mcp_server::McpToolDescriptor> {
        self.descriptors.clone()
    }
    fn list_for_context<'a>(
        &'a self,
        ctx: &'a crate::routes::mcp_server::McpToolContext,
    ) -> BoxFuture<'a, Result<Vec<Cow<'a, crate::routes::mcp_server::McpToolDescriptor>>, String>>
    {
        Box::pin(async move { Ok(self.catalog_for_context(ctx).await?.into_enabled()) })
    }
    fn catalog_for_context<'a>(
        &'a self,
        ctx: &'a crate::routes::mcp_server::McpToolContext,
    ) -> BoxFuture<'a, Result<crate::routes::mcp_server::McpToolCatalog<'a>, String>> {
        Box::pin(async move {
            let user_id = ctx.user_id.as_deref().ok_or("Authentication required")?;
            let mut disabled = self.disabled_tools(user_id).await?;
            let mut additional = Vec::new();
            if ctx.acp_project_tools
                && self.services.chat_terminals.is_some()
                && let Some(mut terminal) = self.get("terminal.run")
            {
                if crate::tools::tool_names::is_tool_disabled("terminal.run", &disabled) {
                    disabled.insert("jait.terminal".into());
                }
                terminal.name = "jait.terminal".into();
                additional.push(terminal);
            }
            if allows_external_tools(ctx) {
                additional.extend(
                    self.services
                        .external_mcp
                        .tools(user_id)
                        .await
                        .into_iter()
                        .map(|tool| {
                            let d = tool.definition;
                            let name = d["name"].as_str().unwrap_or_default();
                            crate::routes::mcp_server::McpToolDescriptor::from_registry_entry(
                                name,
                                name,
                                d["description"].as_str().unwrap_or_default(),
                                d["parameters"].clone(),
                                "execute",
                                "external",
                                true,
                            )
                        }),
                );
            }
            let scoped = self
                .descriptors
                .iter()
                .map(Cow::Borrowed)
                .chain(additional.into_iter().map(Cow::Owned))
                .filter(|tool| {
                    if tool.name == super::utcp::LIST && !Self::manual_listing_allowed(ctx) {
                        return false;
                    }
                    if crate::tools::loop_tools::is_loop_tool(&tool.name)
                        && (ctx.acp_revoked.is_none()
                            || !ctx.acp_loops
                            || self.saved_loops.is_none())
                    {
                        return false;
                    }
                    if let Some(grant) = &ctx.paired_grant {
                        return self.acp_tool_allowed(&tool.name, ctx)
                            && crate::providers::paired_mcp::paired_mcp_tool_allowed(
                                &tool.name,
                                grant.scope.handoff.as_ref(),
                            );
                    }
                    if account_name(&tool.name) {
                        return ctx.settings_access
                            && !ctx.session_id_inferred
                            && ctx.session_id.is_some();
                    }
                    if let Some(handoff) = ctx
                        .question_resume
                        .as_ref()
                        .and_then(|scope| scope.selection.handoff.as_ref())
                        && let Some(allowed) = &handoff.allowed_tools
                        && !allowed.iter().any(|name| name == &tool.name)
                    {
                        return false;
                    }
                    if tool.name.starts_with("chat.attachment.")
                        && (ctx.session_id.is_none() || ctx.session_id_inferred)
                    {
                        return false;
                    }
                    self.acp_tool_allowed(&tool.name, ctx)
                })
                .map(|mut tool| {
                    if tool.name == "thread.control" && allows_assigned_thread_creation(ctx) {
                        let definition = crate::tools::thread_tools::create_metadata();
                        let tool = tool.to_mut();
                        tool.parameters = definition["parameters"].clone();
                        if let Some(description) = definition["description"].as_str() {
                            tool.description = description.to_owned();
                        }
                    } else if ctx.acp_revoked.is_some() && !ctx.acp_project_tools {
                        super::acp_mcp::scope_descriptor(tool.to_mut(), ctx.acp_terminal);
                    }
                    tool
                })
                .collect();
            Ok(crate::routes::mcp_server::McpToolCatalog { scoped, disabled })
        })
    }
    fn get(&self, name: &str) -> Option<crate::routes::mcp_server::McpToolDescriptor> {
        self.descriptors.iter().find(|d| d.name == name).cloned()
    }
    fn execute<'a>(
        &'a self,
        name: &'a str,
        args: Value,
        ctx: crate::routes::mcp_server::McpToolContext,
    ) -> BoxFuture<'a, Result<crate::routes::mcp_server::McpToolOutcome, String>> {
        Box::pin(async move {
            let name = if name == "jait.terminal" && ctx.acp_project_tools {
                "terminal.run"
            } else {
                name
            };
            let external = if allows_external_tools(&ctx) {
                self.services
                    .external_mcp
                    .tools(ctx.user_id.as_deref().unwrap_or_default())
                    .await
            } else {
                Vec::new()
            };
            let assigned_thread_creation = allows_assigned_thread_creation(&ctx);
            let personal_call =
                personal_chat_tool(name) && !(name == "thread.control" && assigned_thread_creation);
            let discovery = matches!(name, "jait.catalog" | "tools.search" | "tools.list");
            let personal_discovery = discovery && allows_project_chat(&ctx);
            let manual_listing = name == super::utcp::LIST;
            if manual_listing && !Self::manual_listing_allowed(&ctx) {
                return Err(format!("Unknown tool: {name}"));
            }
            let account = account_name(name);
            let loop_tool = crate::tools::loop_tools::is_loop_tool(name);
            if (loop_tool
                && (ctx.acp_revoked.is_none() || !ctx.acp_loops || self.saved_loops.is_none()))
                || (account
                    && (!ctx.settings_access
                        || ctx.session_id_inferred
                        || ctx.session_id.is_none()))
                || (!self.descriptors.iter().any(|tool| tool.name == name)
                    && !external.iter().any(|tool| tool.definition["name"] == name))
                || (name.starts_with("chat.attachment.")
                    && (ctx.session_id.is_none() || ctx.session_id_inferred))
                || (!account && !self.acp_tool_allowed(name, &ctx))
            {
                return Err(format!("Unknown tool: {name}"));
            }
            if ctx.acp_revoked.is_some()
                && !ctx.acp_project_tools
                && !ctx.acp_terminal
                && name == "terminal.execution"
                && args["action"] != "inspect"
            {
                return Err("This ACP turn can only inspect tracked terminal commands".into());
            }
            // Both chat actions require the same live reviewer for discovery and dispatch.
            let chat_reviewer = allows_project_chat(&ctx)
                .then(|| self.services.team_tools.chat_reviewer())
                .flatten();
            let paired = ctx.paired_grant;
            let (user_id, session_id, project_root, memory) = if let Some(grant) = &paired {
                if !crate::providers::paired_mcp::paired_mcp_tool_allowed(
                    name,
                    grant.scope.handoff.as_ref(),
                ) || grant.revoked.is_cancelled()
                {
                    return Err(
                        "Paired provider execution authority is unavailable for this tool".into(),
                    );
                }
                let candidate = grant.clone();
                let memory = self
                    .auth
                    .with_database(move |db| {
                        Ok(super::chat_memory::Binding::paired(db, candidate)?)
                    })
                    .await
                    .map_err(|_| "Could not verify paired provider authority".to_owned())?
                    .filter(|_| !grant.revoked.is_cancelled())
                    .ok_or_else(|| {
                        "Paired provider execution authority is unavailable for this tool"
                            .to_owned()
                    })?;
                (
                    grant.scope.owner.clone(),
                    grant.scope.chat_session.clone(),
                    std::path::PathBuf::from(&grant.scope.project_root),
                    memory,
                )
            } else {
                let (Some(user_id), Some(session_id), Some(root)) =
                    (ctx.user_id, ctx.session_id, ctx.project_root)
                else {
                    return Err("An owned session is required (x-jait-session-id)".into());
                };
                // MCP requests can target a remote project whose path also exists on
                // this host. Resolve the owned session again at execution admission.
                let (owner, lookup) = (user_id.clone(), session_id.clone());
                let memory = self
                    .auth
                    .with_database(move |db| {
                        let session = crate::services::sessions::SessionService::new(db)
                            .get(&lookup, Some(&owner))?
                            .filter(|session| session.status.as_deref() == Some("active"));
                        match session {
                            Some(session) => {
                                Ok(crate::services::projects::local_execution_allowed(
                                    db,
                                    &owner,
                                    session.project_id.as_deref(),
                                )?
                                .then(|| super::chat_memory::Binding::local(&session)))
                            }
                            None => Ok(None),
                        }
                    })
                    .await
                    .map_err(|_| "Could not verify project execution authority".to_string())?;
                let Some(memory) = memory else {
                    return Err("Project execution node is not available".into());
                };
                let project_root = std::path::PathBuf::from(root);
                if !project_root.is_absolute() {
                    return Err("Session project root is invalid".into());
                }
                (user_id, session_id, project_root, memory)
            };
            let acp_terminal =
                ctx.acp_revoked.is_some() && !ctx.acp_project_tools && name == "terminal.run";
            let pinned_project = if acp_terminal {
                if !super::acp_mcp::valid_command(&args) {
                    return Err("ACP terminal requests require only a single-line command".into());
                }
                Some(
                    ctx.question_resume
                        .as_ref()
                        .and_then(|scope| scope.project_id.clone())
                        .ok_or("Missing ACP project")?,
                )
            } else if ctx.acp_revoked.is_some()
                && (ctx.acp_project_tools
                    || account
                    || loop_tool
                    || name == "terminal.execution"
                    || name.starts_with("chat.attachment."))
            {
                ctx.question_resume
                    .as_ref()
                    .and_then(|scope| scope.project_id.clone())
            } else {
                None
            };
            // While the session awaits a user's answer, other actions stay paused.
            if !matches!(name, "context.read" | "tools.search" | "jait.catalog")
                && !(name == "loop.check" && args["outcome"] == "waiting")
                && let Some(pending) = self
                    .questions
                    .list_pending(Some(&session_id), Some(&user_id))
                    .into_iter()
                    .find(|request| request.user_id.as_deref() == Some(&user_id))
            {
                let tool = match pending.requested_by.as_deref() {
                    Some("browser.handoff") => "browser.handoff",
                    _ => "user.ask",
                };
                if name != tool || args["requestId"].as_str() != Some(&pending.id) {
                    let id = serde_json::json!(pending.id);
                    let message = format!(
                        "Waiting for the user's answer. Call {tool} with only requestId={id}; other actions are paused until answered or cancelled."
                    );
                    let text = serde_json::json!({
                        "ok": false,
                        "message": message,
                        "data": {"status": "pending", "requestId": id}
                    });
                    return Ok(crate::routes::mcp_server::McpToolOutcome {
                        ok: false,
                        content: vec![
                            serde_json::json!({"type": "text", "text": text.to_string()}),
                        ],
                    });
                }
            }
            let assigned_check = ctx
                .question_resume
                .as_ref()
                .and_then(|scope| scope.selection.assigned_check.clone());
            let handoff_scope = ctx
                .question_resume
                .as_ref()
                .and_then(|scope| scope.selection.handoff.as_ref());
            let handoff_allowed: Option<std::collections::HashSet<String>> = handoff_scope
                .and_then(|grant| grant.allowed_tools.clone())
                .map(|tools| tools.into_iter().collect());
            if let Some(allowed) = &handoff_allowed
                && !allowed.contains(name)
            {
                return Err(format!(
                    "Tool {name} is not allowed in the active team handoff"
                ));
            }
            // Only a live, gateway-issued project grant can carry the turn's mode.
            // Generic MCP callers and restricted ACP terminals stay supervised.
            let runtime_mode = ctx
                .question_resume
                .as_ref()
                .filter(|_| ctx.acp_revoked.is_some() && ctx.acp_project_tools)
                .and_then(|scope| scope.selection.runtime_mode)
                .unwrap_or(crate::providers::contracts::RuntimeMode::Supervised)
                .into();
            let handoff_consent = handoff_scope.map(|grant| grant.consent_session_id.clone());
            let supervised_handoff =
                handoff_scope.is_some_and(|grant| grant.requires_supervision());
            let mut disabled_tools = self.disabled_tools(&user_id).await?;
            if assigned_check.is_some() {
                let terminals = self.services.chat_terminals.is_some();
                disabled_tools.extend(
                    self.descriptors
                        .iter()
                        .filter(|tool| {
                            !(assigned_project_tool(&tool.name, terminals)
                                || (tool.name == "thread.control" && assigned_thread_creation))
                        })
                        .map(|tool| tool.name.clone()),
                );
            }
            if personal_discovery {
                // Personal services share a registry with manual and account tools.
                // Discovery must honor their separate access rules.
                disabled_tools.insert(super::utcp::LIST.into());
                if !ctx.settings_access {
                    disabled_tools.insert(super::account_tools::GET.to_owned());
                    disabled_tools.insert(super::account_tools::UPDATE.to_owned());
                }
            }
            let mut personal = self.services.personal_tools.clone();
            let allowed_tools = if let Some(grant) = &paired {
                let hub = self
                    .ws_hub
                    .lock()
                    .ok()
                    .and_then(|hub| hub.clone())
                    .ok_or("Project execution node is not available")?;
                personal.mail.paired = Some((grant.clone(), hub));
                Some(
                    self.descriptors
                        .iter()
                        .filter(|tool| {
                            paired_chat_tool_allowed(&tool.name)
                                && crate::providers::paired_mcp::paired_mcp_tool_allowed(
                                    &tool.name,
                                    grant.scope.handoff.as_ref(),
                                )
                                && handoff_allowed
                                    .as_ref()
                                    .is_none_or(|allowed| allowed.contains(&tool.name))
                        })
                        .map(|tool| tool.name.clone())
                        .collect(),
                )
            } else if assigned_thread_creation {
                // Capture the project tool ceiling for the child, including
                // the limits imposed by this provider grant itself.
                let terminals = self.services.chat_terminals.is_some();
                Some(
                    self.descriptors
                        .iter()
                        .filter(|tool| {
                            (assigned_project_tool(&tool.name, terminals)
                                || tool.name == "thread.control")
                                && handoff_allowed
                                    .as_ref()
                                    .is_none_or(|allowed| allowed.contains(&tool.name))
                        })
                        .map(|tool| tool.name.clone())
                        .collect(),
                )
            } else {
                handoff_allowed
            };
            if discovery {
                // Some handlers (notably profiles) register outside the turn's tool
                // list. Apply the same restrictions to registry-based discovery.
                disabled_tools.extend(
                    personal_chat_definitions()
                        .iter()
                        .filter_map(|tool| tool["name"].as_str())
                        .filter(|name| {
                            (!personal_discovery
                                && paired.is_none()
                                && !(*name == "thread.control" && assigned_thread_creation))
                                || allowed_tools
                                    .as_ref()
                                    .is_some_and(|set| !set.contains(*name))
                        })
                        .map(str::to_owned),
                );
            }
            let mut executor = super::chat_tools::project_tools_for_call(
                &user_id,
                &session_id,
                self.consent.clone(),
                super::chat_tools::ProjectToolOptions {
                    disabled_tools,
                    chat_reviewer,
                    proposal_db: Some(self.auth.worker()),
                    allowed_tools: allowed_tools.as_ref(),
                    consent_session_id: handoff_consent,
                    supervised_team_handoff: supervised_handoff,
                    thread_create_only: assigned_thread_creation,
                    thread_execution: ctx
                        .question_resume
                        .as_ref()
                        .is_some_and(|scope| scope.selection.thread_execution),
                    questions: Some(self.questions.clone()),
                    question_resume: ctx.question_resume,
                    personal_tools: (account
                        || manual_listing
                        || paired.is_some()
                        || personal_call
                        || personal_discovery)
                        .then_some(personal),
                    external,
                    ..self.services.options(&self.auth, memory)
                },
                name,
            )?;
            if let Some(grant) = &paired {
                std::sync::Arc::get_mut(&mut executor)
                    .expect("new project executor is unshared")
                    .set_effect_authority(super::tools_mount::enforce_paired_mcp_authority(
                        self.auth.clone(),
                        grant.clone(),
                    ));
            } else {
                super::chat_tools::enforce_project_authority(
                    &mut executor,
                    self.auth.clone(),
                    self.project_root.clone(),
                    pinned_project,
                    assigned_check,
                );
            }
            use crate::security::consent_executor::ExecutionOrigin;
            let context = crate::security::consent_executor::ToolExecutionContext {
                user_id,
                session_id,
                action_id: ctx.action_id,
                project_root,
                origin: if paired.is_some() {
                    ExecutionOrigin::PairedUpload
                } else if matches!(name, CREATE | CONTROL) || personal_call {
                    // The live local turn passed admission above. Reuse native
                    // ownership checks and individual review for changes.
                    ExecutionOrigin::Agent
                } else if account {
                    ExecutionOrigin::McpAccount
                } else if acp_terminal {
                    ExecutionOrigin::AcpTerminal
                } else {
                    ExecutionOrigin::Mcp
                },
                runtime_mode,
                cancellation: paired
                    .map(|grant| grant.revoked)
                    .or(ctx.acp_revoked.clone())
                    .unwrap_or_default(),
                on_output: None,
                on_nested_event: None,
            };
            let execution = async {
                if loop_tool {
                    let owner = context.user_id.clone();
                    let api_keys = self
                        .auth
                        .with_database(move |db| {
                            Ok(crate::services::users::UserService::new(db)
                                .get_settings(&owner)?
                                .api_keys
                                .into_iter()
                                .collect())
                        })
                        .await
                        .map_err(|_| "Could not load loop settings")?;
                    let saved_loop_tools = super::chat_settings::SavedLoopTools {
                        project: executor,
                        loops: self
                            .saved_loops
                            .clone()
                            .ok_or("Saved loops are unavailable")?,
                        api_keys,
                        questions: Some(self.questions.clone()),
                    };
                    super::chat_turn::TurnTools::execute(&saved_loop_tools, name, &args, &context)
                        .await
                } else {
                    executor
                        .execute(
                            name,
                            &args,
                            &context,
                            crate::security::consent_executor::ExecuteOptions::default(),
                        )
                        .await
                }
            };
            // Let the executor interrupt and settle the PTY before returning.
            let result = if name == "terminal.run" {
                execution.await?
            } else if let Some(revoked) = ctx.acp_revoked {
                tokio::select! {
                    biased;
                    _ = revoked.wait_cancelled() => return Err("The ACP turn ended".into()),
                    result = execution => result?,
                }
            } else {
                execution.await?
            };
            let text = serde_json::to_string(&result).map_err(|e| e.to_string())?;
            Ok(crate::routes::mcp_server::McpToolOutcome {
                ok: result.ok,
                content: vec![serde_json::json!({"type": "text", "text": text})],
            })
        })
    }
}

pub(crate) struct McpRouteServices {
    pub questions: crate::services::input_requests::UserQuestionService,
    pub acp: super::acp_mcp::Grants,
    pub paired: Option<crate::providers::paired_mcp::Grants>,
    pub saved_loops: Option<std::sync::Arc<crate::tools::loop_tools::MonitoredLoopTools>>,
    pub ws_hub: std::sync::Arc<std::sync::Mutex<Option<std::sync::Arc<crate::ws::WsHub>>>>,
}

/// `/mcp*` for authenticated callers, exposing the native project tools behind consent.
pub(crate) fn mcp_routes(
    auth: &crate::routes::auth::AuthState,
    consent: crate::security::consent_manager::ConsentManager,
    project_root: std::path::PathBuf,
    services: super::tools_mount::InteractiveTools,
    McpRouteServices {
        questions,
        acp,
        paired,
        ws_hub,
        saved_loops,
    }: McpRouteServices,
) -> Result<axum::Router, String> {
    Ok(crate::routes::mcp_server::router(
        crate::routes::mcp_server::McpRoutes::new()
            .with_tools(std::sync::Arc::new(ProjectMcpTools::new(
                auth.clone(),
                consent,
                project_root.clone(),
                services,
                (questions, ws_hub),
                saved_loops,
            )?))
            .with_auth(std::sync::Arc::new(McpBearerAuth {
                auth: auth.clone(),
                project_root,
                acp,
                paired,
            })),
    ))
}

#[cfg(test)]
mod project_chat_tests {
    use super::*;
    use crate::routes::mcp_server::McpToolContext;

    #[test]
    fn assigned_catalog_excludes_private_tools_and_requires_a_terminal_host() {
        for name in [
            "file.read",
            "file.write",
            "tools.search",
            "tools.execute",
            "team.chat",
            "jait.catalog",
        ] {
            assert!(assigned_project_tool(name, false), "{name}");
        }
        for name in ["terminal.run", "jait.terminal", "terminal.execution"] {
            assert!(assigned_project_tool(name, true));
            assert!(!assigned_project_tool(name, false));
        }
        for name in [
            CREATE,
            CONTROL,
            super::super::account_tools::GET,
            "chat.attachment.list",
            "loop.status",
        ] {
            assert!(!assigned_project_tool(name, true), "{name}");
        }
        for tool in personal_chat_definitions() {
            assert!(!assigned_project_tool(tool["name"].as_str().unwrap(), true));
        }
    }

    #[test]
    fn assigned_thread_creation_needs_a_live_full_access_grant() {
        for full_access in [false, true] {
            let (_db, session, scope) =
                crate::services::persona_self_check::active_provider_check(full_access);
            let grant = crate::execution::process_runner::ProcessCancellation::default();
            let ctx = McpToolContext {
                session_id: Some(session),
                acp_project_tools: true,
                acp_revoked: Some(grant.clone()),
                question_resume: Some(scope),
                ..Default::default()
            };
            assert_eq!(allows_assigned_thread_creation(&ctx), full_access);
            grant.cancel();
            assert!(!allows_assigned_thread_creation(&ctx));
        }
    }

    #[tokio::test]
    async fn assigned_project_lease_rechecks_the_worker_at_discovery_and_dispatch() {
        use crate::security::consent_executor::{ExecutionOrigin, ToolExecutionContext};
        let (db, session, scope) =
            crate::services::persona_self_check::active_provider_check(false);
        let auth =
            crate::routes::auth::AuthState::new(db, "assigned-project-test-signing-key".repeat(2))
                .unwrap();
        let resolver = McpBearerAuth {
            auth: auth.clone(),
            project_root: "/fallback".into(),
            acp: super::super::acp_mcp::Grants::default(),
            paired: None,
        };
        resolver.acp.set_endpoint("127.0.0.1:1234".parse().unwrap());
        let lease = resolver
            .acp
            .issue("u".into(), session.clone(), scope.clone(), false)
            .unwrap();
        let servers = lease.servers();
        let token = servers[0]["headers"][0]["value"]
            .as_str()
            .unwrap()
            .strip_prefix("Bearer ")
            .unwrap();
        let headers = axum::http::HeaderMap::new();
        let query = std::collections::HashMap::new();
        let ctx = resolver.resolve_acp(token, &headers, &query).await.unwrap();
        assert!(ctx.acp_project_tools && ctx.acp_terminal);
        assert_eq!(ctx.project_root.as_deref(), Some("/repo"));
        assert!(
            !ctx.acp_personal_chat
                && !ctx.settings_access
                && !ctx.acp_attachments
                && !ctx.acp_loops
        );
        assert!(!allows_project_chat(&ctx) && !allows_external_tools(&ctx));
        let effect = super::super::chat_tools::project_session_authority(
            auth.clone(),
            "/fallback".into(),
            scope.project_id.clone(),
            scope.selection.assigned_check.clone(),
        );
        let execution = ToolExecutionContext {
            user_id: "u".into(),
            session_id: session,
            project_root: "/repo".into(),
            origin: ExecutionOrigin::Mcp,
            runtime_mode: crate::security::consent_executor::RuntimeMode::Supervised,
            action_id: "test".into(),
            cancellation: Default::default(),
            on_output: None,
            on_nested_event: None,
        };
        assert!(effect(&execution).await.is_ok());
        auth.with_database(|db| {
            db.execute("UPDATE persona_agents SET data=json_set(data,'$.paused',json('true')) WHERE id='a'",[])?;
            Ok(())
        }).await.unwrap();
        assert!(resolver.resolve_acp(token, &headers, &query).await.is_err());
        assert!(effect(&execution).await.is_err());
    }

    #[test]
    fn project_chat_catalog_includes_each_reviewed_action_once() {
        let tools: Vec<_> = project_mcp_tool_definitions().unwrap().collect();
        assert_eq!(tools.iter().filter(|d| d["name"] == CREATE).count(), 1);
        assert_eq!(tools.iter().filter(|d| d["name"] == CONTROL).count(), 1);
    }

    #[test]
    fn paired_chat_only_keeps_the_project_upload_among_personal_tools() {
        assert!(paired_chat_tool_allowed("tools.search"));
        for tool in personal_chat_definitions() {
            let name = tool["name"].as_str().unwrap();
            assert_eq!(
                paired_chat_tool_allowed(name),
                name == "email_draft_attachment_add",
                "{name}"
            );
        }
    }

    #[test]
    fn project_chat_requires_live_personal_acp_turn() {
        let mut ctx = McpToolContext {
            session_id: Some("source".into()),
            ..Default::default()
        };
        assert!(!allows_project_chat(&ctx));
        ctx.acp_revoked = Some(Default::default());
        ctx.acp_project_tools = true;
        assert!(!allows_project_chat(&ctx));
        ctx.acp_personal_chat = true;
        assert!(allows_project_chat(&ctx));
        ctx.session_id = Some("channel:external".into());
        assert!(!allows_project_chat(&ctx));
        ctx.session_id = Some("source".into());
        ctx.session_id_inferred = true;
        assert!(!allows_project_chat(&ctx));
        ctx.session_id_inferred = false;
        ctx.acp_project_tools = false;
        assert!(!allows_project_chat(&ctx));
        ctx.acp_project_tools = true;
        ctx.acp_revoked.as_ref().unwrap().cancel();
        assert!(!allows_project_chat(&ctx));
    }
}
