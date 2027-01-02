//! Read-only projection of paired nodes and the local gateway for Network.
//! Registration and permission are separate. Dispatch still checks both.
use super::{
    ComposedNodes, GATEWAY_NODE_ID, NodeCapability, NodeCredentialsService, NodeLifecycle,
    NodePermissionsService, NodeState, NodeSurfaceType,
};
use crate::{
    providers::registry::ProviderRegistry,
    security::project_source_restrictions::ProjectSourceRestrictions,
    services::network_inventory::{LocalNetworkSnapshot, LocalNetworkView, NetworkInterface},
};
use serde_json::{Value, json};
use std::{collections::BTreeSet, sync::Arc};

impl ComposedNodes {
    pub(crate) fn network_view(self: &Arc<Self>, providers: ProviderRegistry) -> LocalNetworkView {
        let nodes = self.clone();
        Arc::new(move |owner| {
            let nodes = nodes.clone();
            let providers = providers.clone();
            Box::pin(async move {
                let (interfaces, local_addresses) = tokio::task::spawn_blocking(local_interfaces)
                    .await
                    .map_err(|error| error.to_string())?;
                let mut available = BTreeSet::new();
                for provider in providers.list() {
                    if provider
                        .owner_user_id()
                        .is_some_and(|id| !id.is_empty() && id != owner)
                        || provider
                            .execution_node_id()
                            .is_some_and(|id| !id.is_empty() && id != GATEWAY_NODE_ID)
                    {
                        continue;
                    }
                    let info = provider.info();
                    if info["available"] == true {
                        available.insert(
                            info["providerType"]
                                .as_str()
                                .unwrap_or(provider.id())
                                .to_owned(),
                        );
                    }
                }
                let devices = nodes.network_devices(owner).await?;
                let companion_devices = devices
                    .iter()
                    .filter(|v| v["role"] == "mobile")
                    .cloned()
                    .collect();
                let ip = gateway_ip(&interfaces);
                let name = hostname::get()
                    .ok()
                    .and_then(|v| v.into_string().ok())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "Gateway".into());
                let gateway = json!({
                    "id": GATEWAY_NODE_ID, "type":"gateway", "name":name,
                    "platform":std::env::consts::OS, "version":crate::VERSION, "ip":ip,
                    "osVersion":Value::Null, "providers":available, "online":true,
                });
                Ok(LocalNetworkSnapshot {
                    interfaces,
                    local_addresses,
                    gateway,
                    filesystem_nodes: devices,
                    companion_devices,
                })
            })
        })
    }

    pub(super) async fn network_devices(&self, owner: String) -> Result<Vec<Value>, String> {
        let registry = self.registry.clone();
        self.worker.run(move |db| {
            // Include paired devices across restarts, but never project other users'
            // records, socket IDs, credential hashes or raw provider status.
            let mut query = db.prepare(
                "SELECT n.node_id, COALESCE(n.name,n.node_id), n.platform, n.role, n.last_seen_at,
                     EXISTS (SELECT 1 FROM node_credentials c
                             WHERE c.node_id=n.node_id AND c.user_id=n.user_id)
                 FROM nodes n WHERE n.user_id=?1 AND n.node_id <> 'gateway'
                 ORDER BY n.node_id LIMIT 4097"
            )?;
            let mut rows = query.query([&owner])?;
            let credentials = NodeCredentialsService::new(Some(db));
            let grants = NodePermissionsService::new(Some(db));
            let allow_files = ProjectSourceRestrictions::load(db, &owner)
                .is_ok_and(|rules| rules.is_empty());
            let mut devices = Vec::new();
            while let Some(row) = rows.next()? {
                let id: String = row.get(0)?;
                let (node, hash) = {
                    let registry = registry.lock().map_err(|_| "node registry lock poisoned")?;
                    let hash = registry.filesystem_socket(&id, &owner).map(|(_, hash)| hash.to_owned());
                    (registry.get_node(&id).cloned(), hash)
                };
                let paired: bool = row.get(5)?;
                let registered = match &hash {
                    Some(hash) => credentials.resolve_active_hash(hash)?
                        .is_some_and(|identity| identity.user_id == owner && identity.node_id == id),
                    None => false,
                };
                let live = node.as_ref().filter(|node| paired && node.lifecycle == NodeLifecycle::Ready
                    && (hash.is_none() || registered));
                let mut device = json!({
                    "id":id, "name":row.get::<_, String>(1)?, "platform":row.get::<_, Option<String>>(2)?,
                    "role":row.get::<_, Option<String>>(3)?, "lastSeen":row.get::<_, String>(4)?,
                    "online":live.is_some(), "accessMethods":[], "providers":[],
                });
                if let Some(node) = live {
                    device["accessMethods"] = json!(access_methods(node, registered && allow_files, &grants));
                    device["providers"] = json!(node.capabilities.providers);
                    device["version"] = json!(node.app_version);
                    device["registeredAt"] = json!(node.connected_at);
                    device["lastSeen"] = json!(node.last_seen_at);
                }
                devices.push(device);
            }
            Ok(devices)
        }).await.map_err(|error| error.to_string())
    }
}

fn access_methods(
    node: &NodeState,
    filesystem: bool,
    grants: &NodePermissionsService<'_>,
) -> Vec<&'static str> {
    let capabilities = &node.capabilities;
    let surfaces = &capabilities.surfaces;
    [
        // A terminal surface alone may only stream output on older clients.
        (NodeCapability::Terminal, capabilities.interactive_terminal),
        (NodeCapability::Filesystem, filesystem),
        (NodeCapability::Agent, !capabilities.providers.is_empty()),
        (
            NodeCapability::Browser,
            surfaces.contains(&NodeSurfaceType::Browser),
        ),
        (NodeCapability::Screen, capabilities.screen_share),
        (
            NodeCapability::Input,
            surfaces.contains(&NodeSurfaceType::Computer)
                && capabilities.tools.iter().any(|tool| tool == "computer.act"),
        ),
        (NodeCapability::Voice, capabilities.voice),
        (
            NodeCapability::Update,
            capabilities.gateway_update && node.app_version.as_ref().is_some_and(|v| !v.is_empty()),
        ),
    ]
    .into_iter()
    .filter_map(|(capability, supported)| {
        (supported && grants.is_granted(&node.id, capability)).then_some(capability.as_str())
    })
    .collect()
}

fn gateway_ip(interfaces: &[NetworkInterface]) -> &str {
    interfaces
        .iter()
        .filter(|i| !i.internal && !i.ip.starts_with("169.254."))
        .min_by_key(|i| {
            ["docker", "veth", "br-", "virbr"]
                .iter()
                .any(|prefix| i.name.starts_with(prefix))
        })
        .map_or("127.0.0.1", |i| i.ip.as_str())
}

// getifaddrs reads the kernel's interface table. It sends no traffic and
// requires neither a shell nor a route to an external service.
#[cfg(unix)]
fn local_interfaces() -> (Vec<NetworkInterface>, Vec<String>) {
    use std::{
        ffi::CStr,
        net::{Ipv4Addr, Ipv6Addr},
    };
    let mut interfaces = Vec::new();
    let mut addresses = Vec::new();
    let mut first = std::ptr::null_mut();
    // SAFETY: on success the OS owns a linked list until freeifaddrs. Every
    // pointer is checked before dereference and each address is read only as
    // its reported family. Only owned strings leave this block.
    unsafe {
        if libc::getifaddrs(&mut first) != 0 || first.is_null() {
            return (interfaces, addresses);
        }
        let mut current = first;
        while !current.is_null() && addresses.len() <= 4096 {
            let record = &*current;
            current = record.ifa_next;
            if record.ifa_addr.is_null() || record.ifa_name.is_null() {
                continue;
            }
            match i32::from((*record.ifa_addr).sa_family) {
                libc::AF_INET => {
                    let ipv4 = |addr: *const libc::sockaddr| {
                        Ipv4Addr::from(
                            (*addr.cast::<libc::sockaddr_in>())
                                .sin_addr
                                .s_addr
                                .to_ne_bytes(),
                        )
                    };
                    let ip = ipv4(record.ifa_addr);
                    let netmask = if !record.ifa_netmask.is_null()
                        && i32::from((*record.ifa_netmask).sa_family) == libc::AF_INET
                    {
                        ipv4(record.ifa_netmask).to_string()
                    } else {
                        String::new()
                    };
                    addresses.push(ip.to_string());
                    interfaces.push(NetworkInterface {
                        name: CStr::from_ptr(record.ifa_name)
                            .to_string_lossy()
                            .into_owned(),
                        ip: ip.to_string(),
                        mac: String::new(),
                        netmask,
                        internal: ip.is_loopback(),
                    });
                }
                libc::AF_INET6 => {
                    let ip = (*record.ifa_addr.cast::<libc::sockaddr_in6>())
                        .sin6_addr
                        .s6_addr;
                    addresses.push(Ipv6Addr::from(ip).to_string());
                }
                _ => {}
            }
        }
        libc::freeifaddrs(first);
    }
    (interfaces, addresses)
}

#[cfg(not(unix))]
fn local_interfaces() -> (Vec<NetworkInterface>, Vec<String>) {
    (vec![], vec!["127.0.0.1".into(), "::1".into()])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefer_a_lan_address_over_bridges_and_loopback() {
        let interface = |name: &str, ip: &str| NetworkInterface {
            name: name.into(),
            ip: ip.into(),
            internal: name == "lo",
            netmask: String::new(),
            mac: String::new(),
        };
        let interfaces = [
            interface("lo", "127.0.0.1"),
            interface("docker0", "172.17.0.1"),
            interface("eth0", "169.254.0.1"),
            interface("eth1", "192.0.2.1"),
        ];
        assert_eq!(gateway_ip(&interfaces), "192.0.2.1");
        assert_eq!(gateway_ip(&[]), "127.0.0.1");
    }
}
