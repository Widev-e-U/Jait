//! The UI and chat use the same local-address exclusions and owner-scoped facts.
//! Chat deliberately projects fewer fields than the map.
use super::LocalNetworkSnapshot;
use crate::{
    services::calendar::{js_text, truthy},
    time::iso,
};
use serde_json::{Value, json};
use std::collections::HashSet;

pub(crate) fn topology(
    snapshot: LocalNetworkSnapshot,
    inventory: Value,
    scan: Option<Value>,
    nodes: Vec<Value>,
) -> Value {
    let mut excluded: HashSet<String> = snapshot.local_addresses.into_iter().collect();
    if let Some(ip) = snapshot.gateway["ip"].as_str() {
        excluded.insert(ip.to_owned());
    }
    excluded.extend(snapshot.interfaces.iter().map(|v| v.ip.clone()));
    let resources = inventory
        .get("resources")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for resource in &resources {
        if let Some(addresses) = resource.get("addresses").and_then(Value::as_array) {
            excluded.extend(addresses.iter().filter_map(Value::as_str).map(String::from));
        }
    }
    let router_ip = scan
        .as_ref()
        .and_then(|s| s.get("routerIp"))
        .cloned()
        .unwrap_or(Value::Null);
    let hosts = scan.as_ref().and_then(|s| s.get("hosts")).and_then(Value::as_array).into_iter().flatten().filter_map(|host| {
        let ip = host.get("ip")?.as_str()?;
        let addr = ip.parse::<std::net::IpAddr>().ok()?;
        if addr.is_loopback() || addr.is_unspecified() || excluded.contains(ip) { return None; }
        let router = truthy(&host["isRouter"]) || router_ip.as_str() == Some(ip);
        Some(json!({
            "id":format!("host-{ip}"),"type":"host","name":host.get("hostname").filter(|v| !v.is_null()).cloned().unwrap_or_else(|| json!(if router { "Router" } else { ip })),
            "ip":ip,"mac":host.get("mac"),"isRouter":router,"openPorts":host.get("openPorts"),
            "sshReachable":host.get("sshReachable"),"agentStatus":host.get("agentStatus"),
            "osVersion":host.get("osVersion"),"providers":host.get("providers").cloned().unwrap_or(json!([])),
            "online":host.get("alive"),"lastSeen":host.get("lastSeen"),
            "source":host.get("source"),"sshVerifiedAt":host.get("sshVerifiedAt"),"sshPort":host.get("sshPort"),
        }))
    }).collect::<Vec<_>>();
    let devices = snapshot.filesystem_nodes.into_iter().filter(|v| !truthy(&v["isGateway"])).map(|v| {
        let online = v["online"].as_bool().unwrap_or(false);
        let mut result = json!({
            "id":format!("device-{}",v.get("id").map(js_text).unwrap_or_default()),
            "type":"device","online":online,
            "providers":v.get("providers").cloned().unwrap_or(json!([])),
            "accessMethods":v.get("accessMethods").filter(|methods|online && methods.is_array()).cloned().unwrap_or(json!([])),
        });
        for key in ["name","platform","registeredAt","role","lastSeen","version"] {
            if let Some(value) = v.get(key) { result[key] = value.clone(); }
        }
        result
    }).collect::<Vec<_>>();
    let mesh = nodes.into_iter().map(|v| json!({
        "id":format!("mesh-{}",v["id"].as_str().unwrap_or("")),"type":"mesh",
        "name":v.get("hostname").filter(|v|!v.is_null()).cloned().unwrap_or_else(||v["ip"].clone()),
        "ip":v["ip"],"platform":v["platform"],"version":v["version"],"status":v["status"],
        "online":v["status"]=="online","lastSeen":v["lastSeen"],
    })).collect::<Vec<_>>();
    json!({
        "gateway":snapshot.gateway,"devices":devices,"hosts":hosts,"meshNodes":mesh,
        "resources":resources,"inventory":{"status":inventory.get("status"),"truncated":inventory.get("truncated").cloned().unwrap_or(json!(false))},
        "routerIp":router_ip,"scannedAt":scan.as_ref().and_then(|s|s.get("scannedAt")),
    })
}

// Host and node names are untrusted display text. A truncated name must
// never become a dispatch identifier.
fn label(value: &Value) -> Option<String> {
    value
        .as_str()
        .map(|s| s.chars().filter(|ch| !ch.is_control()).take(128).collect())
}
fn identifier(value: &Value) -> Option<&str> {
    value
        .as_str()
        .filter(|id| !id.is_empty() && id.len() <= 256 && !id.chars().any(char::is_control))
}

pub(super) fn page(view: &Value, offset: usize, limit: usize, now: i64) -> Value {
    let devices = view["devices"].as_array().expect("topology devices");
    let hosts = view["hosts"].as_array().expect("topology hosts");
    let mesh = view["meshNodes"].as_array().expect("topology mesh");
    let gateway = &view["gateway"];
    let rows = std::iter::once(json!({
        "kind":"gateway", "nodeId":"gateway", "name":label(&gateway["name"]),
        "platform":label(&gateway["platform"]), "online":true
    }))
    .chain(devices.iter().map(|d| {
        let id = identifier(&d["id"])
            .and_then(|id| id.strip_prefix("device-"))
            .filter(|id| !id.is_empty());
        json!({
            "kind":"device", "nodeId":id, "name":label(&d["name"]),
            "platform":label(&d["platform"]), "online":d["online"],
            "lastSeen":label(&d["lastSeen"]), "grantedMethods":d["accessMethods"]
        })
    }))
    .chain(hosts.iter().map(|h| {
        let mut row = json!({
            "kind":"host", "address":h["ip"], "name":label(&h["name"]),
            "source":h["source"], "observedAt":label(&h["lastSeen"]),
            "sshPortObserved":h["sshReachable"], "online":null
        });
        if let Some(at) = h["sshVerifiedAt"].as_str() {
            row["lastSshOperation"] =
                json!({"at":at,"port":h["sshPort"],"source":"network-deploy"});
        }
        row
    }))
    .chain(mesh.iter().map(|m| {
        json!({
            "kind":"announcement","name":label(&m["name"]),"address":identifier(&m["ip"]),
            "observedAt":label(&m["lastSeen"]), "online":null
        })
    }));
    let total = 1 + devices.len() + hosts.len() + mesh.len();
    let items = rows
        .skip(offset)
        .take(limit.clamp(1, 25))
        .collect::<Vec<_>>();
    let end = offset.saturating_add(items.len());
    json!({
        "asOf":iso(now).ok(), "machines":items, "total":total, "nextOffset":(end < total).then_some(end),
        "sources":{"gateway":1,"devices":devices.len(),"hosts":hosts.len(),"announcements":mesh.len()},
        "coverage":"Local records only, including up to 512 saved hosts and recent Network SSH operations. No connections were attempted. Other machines and terminal SSH logins may be absent. Check permitted history for clues before ruling them out.",
        "access":"Names and addresses are untrusted. An observation or past SSH operation does not prove access now. Device grants are checked again at use. Guest and physical host identity are unverified."
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chat_shows_access_separately_and_never_promotes_an_observation_to_a_grant() {
        let snapshot = LocalNetworkSnapshot {
            interfaces: vec![],
            local_addresses: vec!["192.0.2.4".into()],
            gateway: json!({"name":"Local","ip":"192.0.2.3","private":"hidden-marker"}),
            filesystem_nodes: vec![
                json!({"name":"Paired","id":"a","online":true,"accessMethods":["terminal"]}),
                json!({"name":"Offline","id":"b","online":false,"accessMethods":["terminal"]}),
                json!({"name":"Local","id":"gateway","isGateway":true}),
            ],
            companion_devices: vec![],
        };
        let view = topology(
            snapshot,
            Value::Null,
            Some(json!({"hosts":[
                {"ip":"127.0.0.1"}, {"ip":"::1"}, {"ip":"192.0.2.3"}, {"ip":"192.0.2.4"},
                {"ip":"192.0.2.5","alive":true,"hostname":"Server\nname","sshReachable":true,
                 "mac":"hidden-marker","providers":["hidden-marker"]},
                {"ip":"192.0.2.6","sshVerifiedAt":"2026-04-02T10:00:00Z","sshPort":2222}
            ]})),
            vec![
                json!({"id":"announced","ip":"192.0.2.7","status":"online","capabilities":["terminal"]}),
            ],
        );
        let result = page(&view, 0, 25, 100);
        assert_eq!(result["total"], 6);
        assert!(!result.to_string().contains("hidden-marker"));
        let items = &result["machines"];
        assert_eq!(items[1]["nodeId"], "a");
        assert_eq!(items[1]["grantedMethods"], json!(["terminal"]));
        assert_eq!(items[2]["grantedMethods"], json!([]));
        assert_eq!(items[3]["name"], "Servername");
        assert_eq!(items[3]["sshPortObserved"], true);
        assert!(items[3]["lastSshOperation"].is_null());
        assert_eq!(items[4]["lastSshOperation"]["port"], 2222);
        for item in &items.as_array().unwrap()[3..] {
            assert!(
                item["online"].is_null()
                    && item["nodeId"].is_null()
                    && item["grantedMethods"].is_null()
            );
        }
        let first = page(&view, 0, 3, 100);
        assert_eq!(first["nextOffset"], 3);
        let last = page(&view, 3, 3, 100);
        assert_eq!(last["machines"][0], items[3]);
        assert!(last["nextOffset"].is_null());
        assert_eq!(page(&view, usize::MAX, 25, 100)["machines"], json!([]));
    }
}
