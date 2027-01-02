//! Passive view of network evidence. The two interactive consumers share the
//! same owner filter and timestamps. There is no scanner or command executor
//! in this interface.
mod evidence;
mod view;

use crate::{
    assessments::service::AssessmentRegistry,
    db::worker::DatabaseWorker,
    services::calendar::js_text,
    time::{Clock, iso},
};
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    net::IpAddr,
    sync::{Arc, Mutex},
};

pub(crate) use evidence::saved_rows;
pub use evidence::scan_view;
pub(crate) use view::topology;

const MAX_NODES: usize = 4096;
const MAX_OWNER_NODES: usize = 256;

#[derive(Clone, Serialize, Deserialize)]
pub struct NetworkInterface {
    pub name: String,
    pub ip: String,
    pub mac: String,
    pub netmask: String,
    pub internal: bool,
}
#[derive(Clone)]
pub struct LocalNetworkSnapshot {
    pub interfaces: Vec<NetworkInterface>,
    /// Includes IPv6, which is omitted from the interfaces UI but excluded from
    /// the host visualization, matching the source's all-address filtering.
    pub local_addresses: Vec<String>,
    pub gateway: Value,
    pub filesystem_nodes: Vec<Value>,
    pub companion_devices: Vec<Value>,
}
/// Runtime-owned native local metadata and connected-device view. The caller
/// supplies the authenticated owner, so a view can enforce device visibility.
pub type LocalNetworkView =
    Arc<dyn Fn(String) -> BoxFuture<'static, Result<LocalNetworkSnapshot, String>> + Send + Sync>;

#[derive(Default)]
struct Observations {
    // Registrations are unverified announcements, isolated by owner.
    nodes: BTreeMap<(String, String), Value>,
    ssh: evidence::RecentSsh,
}

#[derive(Clone)]
pub(crate) struct MachineInventory {
    db: DatabaseWorker,
    local: LocalNetworkView,
    assessments: AssessmentRegistry,
    clock: Clock,
    state: Arc<Mutex<Observations>>,
}

impl MachineInventory {
    pub(crate) fn new(
        db: DatabaseWorker,
        local: LocalNetworkView,
        assessments: AssessmentRegistry,
        clock: Clock,
    ) -> Self {
        Self {
            db,
            local,
            assessments,
            clock,
            state: Default::default(),
        }
    }

    pub(crate) async fn snapshot(&self, owner: &str) -> Result<LocalNetworkSnapshot, String> {
        let snapshot = (self.local)(owner.to_owned()).await?;
        if snapshot.interfaces.len() > 1024
            || snapshot.local_addresses.len() > 4096
            || snapshot.filesystem_nodes.len() > 4096
            || snapshot.companion_devices.len() > 4096
        {
            return Err("Local network snapshot exceeds item limit".into());
        }
        Ok(snapshot)
    }

    pub(crate) fn record_ssh(&self, owner: &str, ip: IpAddr, port: u16, success: bool) {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .ssh
            .record(owner, ip, port, (self.clock)(), success);
    }

    pub(crate) async fn discoveries(&self, owner: &str) -> Result<Value, String> {
        let id = owner.to_owned();
        let saved = self
            .db
            .run_read(move |db| Ok(evidence::saved_hosts(db, &id)?))
            .await
            .map_err(|error| error.to_string())?;
        let history = self.assessments.get().await.history(owner).await?;
        let ssh = self
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .ssh
            .for_owner(owner, (self.clock)());
        Ok(evidence::discoveries(saved, &history, ssh))
    }

    pub(crate) async fn page(
        &self,
        owner: &str,
        offset: usize,
        limit: usize,
    ) -> Result<Value, String> {
        let snapshot = self.snapshot(owner).await?;
        let scan = self.discoveries(owner).await?;
        // Never start Docker or query another node to supplement a chat read.
        let topology = topology(snapshot, Value::Null, Some(scan), self.nodes(owner));
        Ok(view::page(&topology, offset, limit, (self.clock)()))
    }

    pub(crate) fn nodes(&self, owner: &str) -> Vec<Value> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .nodes
            .iter()
            .filter(|((user, _), _)| user == owner)
            .map(|(_, v)| v.clone())
            .collect()
    }

    pub(crate) fn register_node(&self, owner: &str, body: &Value) -> Result<Value, String> {
        let value = |key: &str, default: &str| {
            body.get(key)
                .filter(|v| !v.is_null())
                .map(js_text)
                .unwrap_or_else(|| default.into())
        };
        let id = value("id", "");
        let ip = value("ip", "");
        if id.is_empty() || ip.is_empty() {
            return Err("id and ip are required".into());
        }
        if id.len() > 256 || ip.len() > 256 || id.chars().chain(ip.chars()).any(char::is_control) {
            return Err("Invalid node id or address".into());
        }
        let capabilities = body
            .get("capabilities")
            .and_then(Value::as_array)
            .map(|v| v.iter().map(js_text).collect::<Vec<_>>())
            .unwrap_or_default();
        if capabilities.len() > 256 {
            return Err("Too many node capabilities".into());
        }
        let node = json!({
            "id":id,"ip":ip,"hostname":body.get("hostname").cloned().unwrap_or(Value::Null),
            "platform":value("platform","unknown"),"version":value("version","unknown"),
            "status":"online","lastSeen":iso((self.clock)()).map_err(|e| e.to_string())?,
            "capabilities":capabilities,
        });
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let key = (owner.into(), id);
        if !state.nodes.contains_key(&key)
            && (state.nodes.len() >= MAX_NODES
                || state.nodes.keys().filter(|(user, _)| user == owner).count() >= MAX_OWNER_NODES)
        {
            return Err("Network node registry capacity reached".into());
        }
        state.nodes.insert(key, node.clone());
        Ok(node)
    }
}
