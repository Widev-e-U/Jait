//! Keep observation time and authenticated SSH operations separate.
use crate::{services::users::UserService, time::iso};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::collections::{BTreeMap, VecDeque};
use std::net::IpAddr;

const SSH_WINDOW_MS: i64 = 15 * 60 * 1000;
const MAX_CONNECTIONS: usize = 1024;

#[derive(Default)]
pub(super) struct RecentSsh(VecDeque<ConnectionEvidence>);

struct ConnectionEvidence {
    owner: String,
    ip: IpAddr,
    port: u16,
    at: i64,
}

impl RecentSsh {
    // Only the exit of an authenticated SSH operation is evidence. A banner,
    // a listening port and writing a command to a terminal are insufficient.
    pub(super) fn record(&mut self, owner: &str, ip: IpAddr, port: u16, at: i64, success: bool) {
        self.0
            .retain(|entry| entry.owner != owner || entry.ip != ip);
        if success {
            self.0.push_back(ConnectionEvidence {
                owner: owner.to_owned(),
                ip,
                port,
                at,
            });
            while self.0.len() > MAX_CONNECTIONS {
                self.0.pop_front();
            }
        }
    }

    pub(super) fn for_owner(&mut self, owner: &str, now: i64) -> Vec<(String, u16, String)> {
        self.0
            .retain(|entry| (0..SSH_WINDOW_MS).contains(&now.saturating_sub(entry.at)));
        self.0
            .iter()
            .filter(|entry| entry.owner == owner)
            .filter_map(|entry| Some((entry.ip.to_string(), entry.port, iso(entry.at).ok()?)))
            .collect()
    }
}

// Unscoped legacy rows belong to the installation owner. Both the
// environment summary and Network start here, before decoding any row.
pub(crate) struct SavedHost {
    pub ip: String,
    pub mac: Option<String>,
    pub hostname: Option<String>,
    pub os_version: Option<String>,
    pub open_ports: String,
    pub ssh_reachable: bool,
    pub agent_status: String,
    pub providers: Option<String>,
    pub last_seen: String,
    pub scanned_at: String,
}

pub(crate) fn saved_rows(db: &Connection, owner: &str) -> rusqlite::Result<Vec<SavedHost>> {
    if !UserService::new(db).is_owner(owner)? {
        return Ok(vec![]);
    }
    let mut query = db.prepare(
        "SELECT ip,mac,hostname,os_version,open_ports,ssh_reachable,agent_status,
                providers,last_seen_at,scanned_at
         FROM network_hosts ORDER BY last_seen_at DESC LIMIT 512",
    )?;
    query
        .query_map([], |r| {
            Ok(SavedHost {
                ip: r.get(0)?,
                mac: r.get(1)?,
                hostname: r.get(2)?,
                os_version: r.get(3)?,
                open_ports: r.get(4)?,
                ssh_reachable: r.get::<_, i64>(5)? == 1,
                agent_status: r.get(6)?,
                providers: r.get(7)?,
                last_seen: r.get(8)?,
                scanned_at: r.get(9)?,
            })
        })?
        .collect()
}

pub(super) fn saved_hosts(db: &Connection, owner: &str) -> rusqlite::Result<Vec<Value>> {
    Ok(saved_rows(db, owner)?.into_iter().map(|row|{
        let ports = serde_json::from_str::<Vec<u16>>(&row.open_ports).unwrap_or_default();
        let providers = row.providers.and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok()).unwrap_or_default();
        json!({
            "ip":row.ip, "mac":row.mac, "hostname":row.hostname, "osVersion":row.os_version,
            "openPorts":ports, "sshReachable":row.ssh_reachable, "agentStatus":row.agent_status,
            "providers":providers, "lastSeen":row.last_seen, "scannedAt":row.scanned_at,"alive":null,
            "source":"saved"
        })
    }).collect())
}

fn timestamp(value: &Value) -> Option<i64> {
    Some(
        chrono::DateTime::parse_from_rfc3339(value.as_str()?)
            .ok()?
            .timestamp_millis(),
    )
}

pub(super) fn discoveries(
    saved: Vec<Value>,
    history: &Value,
    ssh: Vec<(String, u16, String)>,
) -> Value {
    let mut hosts = BTreeMap::new();
    let mut scanned_at = Value::Null;
    let mut merge = |mut host: Value, when: &Value| {
        let Some(ip) = host["ip"].as_str().and_then(|ip| ip.parse::<IpAddr>().ok()) else {
            return;
        };
        let ip = ip.to_string();
        host["ip"] = json!(ip);
        if timestamp(when) > timestamp(&scanned_at) {
            scanned_at = when.clone();
        }
        let previous = hosts.entry(ip).or_insert(Value::Null);
        if !previous.is_null() {
            if timestamp(&host["lastSeen"]) < timestamp(&previous["lastSeen"]) {
                return;
            }
            // An address can be reassigned. Never carry a name or access
            // claim across a known identity change.
            let conflict = ["mac", "hostname"].iter().any(|key| {
                matches!((host[*key].as_str(), previous[*key].as_str()), (Some(a), Some(b)) if !a.eq_ignore_ascii_case(b))
            });
            if !conflict {
                for field in ["hostname", "mac", "osVersion"] {
                    if host[field].is_null() {
                        host[field] = previous[field].clone();
                    }
                }
            }
        }
        *previous = host;
    };
    for host in saved {
        let when = host["scannedAt"].clone();
        merge(host, &when);
    }
    // A check of one machine mustn't erase every other observed machine.
    for run in history["runs"].as_array().into_iter().flatten().rev() {
        let mut scan = scan_view(run);
        if let Some(items) = scan["hosts"].as_array_mut() {
            for mut host in items.drain(..) {
                host["source"] = json!("observation");
                merge(host, &run["startedAt"]);
            }
        }
    }
    for (ip, port, at) in ssh {
        let host = hosts.entry(ip.clone()).or_insert_with(|| {
            json!({
                "ip":ip,"lastSeen":at,"openPorts":[],"alive":null,"agentStatus":"unknown","source":"ssh",
            })
        });
        // The operation identifies an endpoint at a time, never a durable
        // machine identity. Do not attach it to a newer observation.
        if timestamp(&host["lastSeen"]) > timestamp(&json!(at)) {
            continue;
        }
        host["sshVerifiedAt"] = json!(at);
        host["sshPort"] = json!(port);
    }
    json!({"hosts":hosts.into_values().collect::<Vec<_>>(), "scannedAt":scanned_at})
}

/// Derive only confirmed port observations. Unknown MAC/hostname/OS/router and
/// gateway installation are not inferred from absence of a TCP response.
pub fn scan_view(run: &Value) -> Value {
    let mut hosts: BTreeMap<String, Value> = BTreeMap::new();
    if let Some(observations) = run.get("observations").and_then(Value::as_array) {
        for observation in observations {
            let Some(ip) = observation.get("target").and_then(Value::as_str) else {
                continue;
            };
            let Some(port) = observation
                .get("port")
                .and_then(Value::as_u64)
                .filter(|p| (1..=65535).contains(p))
            else {
                continue;
            };
            let host = hosts.entry(ip.into()).or_insert_with(|| {
                json!({
                    "ip":ip,"mac":null,"hostname":null,"vendor":null,"isRouter":false,
                    "alive":null,"openPorts":[],"sshReachable":false,"agentStatus":"unknown",
                    "osVersion":null,"providers":[],"lastSeen":observation.get("observedAt"),
                    "evidenceIds":[],
                })
            });
            let state = observation.get("state").and_then(Value::as_str);
            if state == Some("open") {
                let ports = host["openPorts"].as_array_mut().expect("created array");
                if !ports.contains(&json!(port)) {
                    ports.push(json!(port));
                }
                if port == 22 {
                    host["sshReachable"] = json!(true);
                }
            }
            if matches!(state, Some("open" | "refused")) {
                host["alive"] = json!(true);
            }
            host["lastSeen"] = observation
                .get("observedAt")
                .cloned()
                .unwrap_or(Value::Null);
            if let Some(id) = observation.get("evidenceId") {
                host["evidenceIds"]
                    .as_array_mut()
                    .expect("created array")
                    .push(id.clone());
            }
        }
    }
    json!({
        "subnet":"","hosts":hosts.into_values().collect::<Vec<_>>(),"routerIp":null,
        "scannedAt":run.get("startedAt"),"durationMs":null,
        "assessment":run,
        "coverageGaps":["Scoped TCP observations only; ARP, reverse DNS, SSH banners, OS detection, gateway status and provider discovery were not performed."],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_inventory_is_private_and_new_observations_replace_only_matching_hosts() {
        let db = Connection::open_in_memory().unwrap();
        crate::db::migrate_database(&db).unwrap();
        db.execute_batch(
            "INSERT INTO users(id,username,password_hash,created_at,updated_at) VALUES
              ('a','a','fixture','2026-01-01','x'),('b','b','fixture','2026-02-01','x');
             INSERT INTO network_hosts(ip,hostname,open_ports,ssh_reachable,providers,first_seen_at,last_seen_at,scanned_at)
             VALUES ('192.0.2.1','Storage','[22]',1,'[]','x','2026-04-01T10:00:00Z','2026-04-01T10:00:00Z'),
                    ('192.0.2.2','Printer','invalid',0,NULL,'x','2026-04-01T10:10:00Z','2026-04-01T10:10:00Z');"
        ).unwrap();
        assert!(saved_hosts(&db, "b").unwrap().is_empty());
        let saved = saved_hosts(&db, "a").unwrap();
        assert_eq!(saved.len(), 2);
        let history = json!({"runs":[
            {"startedAt":"2026-04-02T10:00:00Z","observations":[
                {"target":"192.0.2.1","port":22,"state":"refused","observedAt":"2026-04-02T10:00:01Z"}
            ]},
            {"startedAt":"2026-04-01T10:00:00Z","observations":[
                {"target":"192.0.2.3","port":22,"state":"open","observedAt":"2026-04-01T10:00:02Z"}
            ]},
            {"startedAt":"2026-03-01T10:00:00Z","observations":[
                {"target":"192.0.2.2","port":80,"state":"open","observedAt":"2026-03-01T10:00:03Z"}
            ]}
        ]});
        let view = discoveries(saved, &history, vec![]);
        assert_eq!(view["scannedAt"], "2026-04-02T10:00:00Z");
        let hosts = view["hosts"].as_array().unwrap();
        assert_eq!(hosts.len(), 3);
        assert_eq!(hosts[0]["hostname"], "Storage");
        assert_eq!(hosts[0]["sshReachable"], false);
        assert_eq!(hosts[1]["openPorts"], json!([]));
        assert_eq!(hosts[2]["sshReachable"], true);
        assert!(hosts[2]["sshVerifiedAt"].is_null());
    }

    #[test]
    fn address_reuse_does_not_transfer_an_old_name_or_login() {
        let saved = vec![
            json!({"ip":"192.0.2.1","mac":"00:00:5e:00:53:00","hostname":"Previous","lastSeen":"2026-03-01T10:00:00Z"}),
            json!({"ip":"192.0.2.1","mac":"00:00:5e:00:53:01","lastSeen":"2026-04-01T10:00:00Z"}),
        ];
        let ssh = vec![("192.0.2.1".into(), 22, "2026-03-01T10:01:00Z".into())];
        let result = discoveries(saved, &Value::Null, ssh);
        let host = &result["hosts"][0];
        assert_eq!(host["mac"], "00:00:5e:00:53:01");
        assert!(host["hostname"].is_null() && host["sshVerifiedAt"].is_null());
    }

    #[test]
    fn ssh_evidence_is_temporary_owner_scoped_and_invalidated_on_failure() {
        let mut ssh = RecentSsh::default();
        let ip = "192.0.2.11".parse().unwrap();
        ssh.record("a", ip, 2222, 1_000, true);
        assert!(ssh.for_owner("b", 1_001).is_empty());
        let scan = discoveries(vec![], &Value::Null, ssh.for_owner("a", 1_002));
        assert_eq!(scan["hosts"][0]["ip"], "192.0.2.11");
        assert_eq!(scan["hosts"][0]["sshPort"], 2222);
        assert_eq!(
            scan["hosts"][0]["sshVerifiedAt"],
            "1970-01-01T00:00:01.000Z"
        );
        ssh.record("a", ip, 2222, 2_000, false);
        assert!(ssh.for_owner("a", 2_001).is_empty());
        ssh.record("a", ip, 22, 3_000, true);
        assert!(ssh.for_owner("a", 3_000 + SSH_WINDOW_MS).is_empty());
        ssh.record("a", ip, 22, 4_000, true);
        assert!(ssh.for_owner("a", 3_999).is_empty());
    }
}
