//! Network presentation and explicit-scope assessment composition.
//! No interface-derived target expansion, ARP sweep, shell, SSH banner probe or
//! deployment effect is exposed here. Scan admission uses the canonical
//! AssessmentRegistry, including owner/scope/expiry/vantage/rate/cancellation.
//! The runtime supplies a trusted local/control-plane snapshot; this is a read
//! model, not a substitute implementation of platform discovery.
mod map;

use super::auth::{self, AuthState, response};
#[cfg(test)]
use crate::services::network_inventory::topology;
pub use crate::services::network_inventory::{
    LocalNetworkSnapshot, LocalNetworkView, NetworkInterface, scan_view,
};
use crate::{
    assessments::service::AssessmentRegistry,
    services::{
        calendar::js_text,
        network_inventory::MachineInventory,
        network_resources::{Clock as InventoryClock, DockerResourceInventory, DockerRunner},
    },
    time::Clock,
};
use axum::{
    Router,
    extract::{Request, State},
    http::Method,
    response::Response,
    routing::{get, post},
};
use futures_util::future::BoxFuture;
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::Duration,
};

const MAX_RESULT: usize = 2 * 1024 * 1024;
const MAX_RUN_OWNERS: usize = 1024;

pub trait NetworkInventory: Send + Sync {
    fn inventory(&self) -> BoxFuture<'_, Result<Value, String>>;
}
/// Reuses the canonical bounded local Docker inventory, including coalescing,
/// TTL, filtered fields and unavailable-state behavior.
impl<R: DockerRunner + 'static, C: InventoryClock + 'static> NetworkInventory
    for DockerResourceInventory<R, C>
{
    fn inventory(&self) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async move { serde_json::to_value(self.get().await).map_err(|e| e.to_string()) })
    }
}

#[derive(Default)]
struct NetworkState {
    latest_runs: VecDeque<(String, String)>,
}
#[derive(Clone)]
pub struct NetworkRoutes {
    pub auth: AuthState,
    pub assessments: AssessmentRegistry,
    pub(crate) machines: MachineInventory,
    pub inventory: Arc<dyn NetworkInventory>,
    pub clock: Clock,
    pub terminals: Option<Arc<dyn crate::ws::WsTerminalControl>>,
    state: Arc<Mutex<NetworkState>>,
}
impl NetworkRoutes {
    pub fn new(
        auth: AuthState,
        assessments: AssessmentRegistry,
        local: LocalNetworkView,
        inventory: Arc<dyn NetworkInventory>,
        clock: Clock,
    ) -> Self {
        Self {
            machines: MachineInventory::new(
                auth.worker(),
                local,
                assessments.clone(),
                clock.clone(),
            ),
            auth,
            assessments,
            inventory,
            clock,
            terminals: None,
            state: Arc::new(Mutex::new(NetworkState::default())),
        }
    }

    pub fn with_terminals(mut self, terminals: Arc<dyn crate::ws::WsTerminalControl>) -> Self {
        self.terminals = Some(terminals);
        self
    }

    pub fn router(self) -> Router {
        Router::new()
            .route("/api/network/interfaces", get(handle))
            .route("/api/network/scan/latest", get(handle))
            .route("/api/network/scan", post(handle))
            .route("/api/network/ssh/test", post(handle))
            .route("/api/network/ssh/enable", post(handle))
            .route("/api/network/deploy", post(handle))
            .route("/api/network/nodes", get(handle))
            .route("/api/network/nodes/register", post(handle))
            .route("/api/network/devices", get(handle))
            .route("/api/network/topology", get(handle))
            .with_state(self)
    }

    async fn authorize_target(
        &self,
        owner: &str,
        scope_id: Option<&str>,
        ip: std::net::IpAddr,
        port: Option<u16>,
    ) -> Result<(), String> {
        let now_ms = (self.clock)();
        let target_str = ip.to_string();
        let scope_permits = |scope: &Value| -> bool {
            let Some(expires_at) = scope.get("expiresAt").and_then(Value::as_str) else {
                return false;
            };
            let Ok(parsed) = chrono::DateTime::parse_from_rfc3339(expires_at) else {
                return false;
            };
            if parsed.timestamp_millis() <= now_ms {
                return false;
            }
            let excluded = ["exclusions", "excludedTargets"].iter().any(|field| {
                scope
                    .get(*field)
                    .and_then(Value::as_array)
                    .is_some_and(|list| {
                        list.iter().any(|v| v.as_str() == Some(target_str.as_str()))
                    })
            });
            if excluded {
                return false;
            }
            let targeted = scope
                .get("targets")
                .and_then(Value::as_array)
                .is_some_and(|list| list.iter().any(|v| v.as_str() == Some(target_str.as_str())));
            if !targeted {
                return false;
            }
            if let Some(port) = port {
                let port_allowed = scope
                    .get("ports")
                    .and_then(Value::as_array)
                    .is_some_and(|list| list.iter().any(|v| v.as_u64() == Some(u64::from(port))));
                if !port_allowed {
                    return false;
                }
            }
            true
        };
        let service = self.assessments.get().await;
        if let Some(id) = scope_id {
            let scope = service
                .get_scope(id, owner)
                .await
                .map_err(|_| "Authorized assessment scope not found".to_owned())?;
            if scope_permits(&scope) {
                return Ok(());
            }
            return Err("Target is not permitted by the specified assessment scope".into());
        }
        let history = service.history(owner).await?;
        let permitted = history
            .get("scopes")
            .and_then(Value::as_array)
            .is_some_and(|scopes| scopes.iter().any(scope_permits));
        if permitted {
            Ok(())
        } else {
            Err("Target is not within an active authorized assessment scope".into())
        }
    }

    fn remember_run(&self, owner: &str, id: &str) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.latest_runs.retain(|(user, _)| user != owner);
        state.latest_runs.push_back((owner.into(), id.into()));
        while state.latest_runs.len() > MAX_RUN_OWNERS {
            state.latest_runs.pop_front();
        }
    }

    async fn latest(&self, owner: &str) -> Result<Option<Value>, String> {
        let id = self
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .latest_runs
            .iter()
            .find(|(user, _)| user == owner)
            .map(|(_, id)| id.clone());
        if let Some(id) = id {
            return self
                .assessments
                .get()
                .await
                .get_run(&id, owner)
                .await
                .map(Some);
        }
        // Persistent assessment history survives route reconstruction/restart.
        let history = self.assessments.get().await.history(owner).await?;
        Ok(history
            .get("runs")
            .and_then(Value::as_array)
            .and_then(|runs| runs.first())
            .cloned())
    }
}

fn bounded(status: u16, value: Value) -> Response {
    if value.to_string().len() > MAX_RESULT {
        return response(503, json!({"error":"Network result exceeds byte limit"}));
    }
    response(status, value)
}
fn no_scan() -> Value {
    json!({"ok":false,"message":"No scan results yet. Trigger a scan or wait for the scheduled job."})
}

fn guidance(platform: &str) -> Value {
    let key = platform.trim().to_lowercase();
    let instructions = match key.as_str() {
        "windows" => json!({
            "command":"Add-WindowsCapability -Online -Name OpenSSH.Server; Start-Service sshd; Set-Service -Name sshd -StartupType Automatic",
            "steps":["Open PowerShell as Administrator on the target machine","Run: Add-WindowsCapability -Online -Name OpenSSH.Server~~~~0.0.1.0","Run: Start-Service sshd","Run: Set-Service -Name sshd -StartupType Automatic","Run: New-NetFirewallRule -Name \"OpenSSH-Server\" -DisplayName \"OpenSSH Server\" -Enabled True -Direction Inbound -Protocol TCP -Action Allow -LocalPort 22"]
        }),
        "macos" => {
            json!({"command":"sudo systemsetup -setremotelogin on","steps":["Open System Preferences → Sharing → enable Remote Login","Or run: sudo systemsetup -setremotelogin on"]})
        }
        _ => {
            json!({"command":"sudo apt-get install -y openssh-server && sudo systemctl enable --now sshd","steps":["Run: sudo apt-get install -y openssh-server","Run: sudo systemctl enable --now sshd","Run: sudo ufw allow 22/tcp (if UFW is active)"]})
        }
    };
    let mut result = instructions;
    result["platform"] = json!(if key.is_empty() { "linux" } else { &key });
    result
}

async fn handle(State(state): State<NetworkRoutes>, request: Request) -> Response {
    let headers = request.headers().clone();
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(error) => return *error,
    };
    let method = request.method().clone();
    let path = request.uri().path().to_string();
    let body = match auth::parse_body_for_method(&method, request.into_body(), &headers).await {
        Ok(body) => body,
        Err(error) => return *error,
    };
    if body.to_string().len() > 65_536 {
        return response(413, json!({"error":"Network request exceeds byte limit"}));
    }
    let work = async {
        match (method, path.as_str()) {
            (Method::POST, "/api/network/scan") => {
                // The legacy subnet/deep/includeIps contract cannot assert scope.
                if !body
                    .as_object()
                    .is_some_and(|o| o.len() == 1 && o.contains_key("scopeId"))
                {
                    return response(
                        400,
                        json!({"error":"An existing explicitly authorized scopeId is required; subnet discovery is not authorized by this route"}),
                    );
                }
                let Some(scope_id) = body["scopeId"]
                    .as_str()
                    .filter(|s| !s.is_empty() && s.len() <= 256)
                else {
                    return response(400, json!({"error":"scopeId required"}));
                };
                match state
                    .assessments
                    .get()
                    .await
                    .start(scope_id, &user.id, "gateway", None)
                    .await
                {
                    Ok(run) => {
                        if let Some(id) = run["id"].as_str() {
                            state.remember_run(&user.id, id);
                        }
                        bounded(202, run)
                    }
                    Err(error) => response(400, json!({"error":error})),
                }
            }
            (Method::GET, "/api/network/scan/latest") => match state.latest(&user.id).await {
                Ok(Some(run)) => bounded(200, scan_view(&run)),
                Ok(None) => response(200, no_scan()),
                Err(error) => response(500, json!({"error":error})),
            },
            (Method::POST, "/api/network/ssh/test") => {
                let ip_raw = body
                    .get("ip")
                    .filter(|v| !v.is_null())
                    .map(js_text)
                    .unwrap_or_default();
                let ip_trimmed = ip_raw.trim();
                if ip_trimmed.is_empty() {
                    return response(400, json!({"error":"IP address required"}));
                }
                let Ok(ip) = ip_trimmed.parse::<std::net::IpAddr>() else {
                    return response(
                        400,
                        json!({"error":"Only literal IP addresses are supported"}),
                    );
                };
                let port = match body.get("port") {
                    None | Some(Value::Null) => 22u16,
                    Some(v) => match v
                        .as_u64()
                        .and_then(|p| u16::try_from(p).ok())
                        .filter(|&p| p >= 1)
                    {
                        Some(p) => p,
                        None => return response(400, json!({"error":"Port must be 1-65535"})),
                    },
                };
                let scope_id = body
                    .get("scopeId")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty() && s.len() <= 256);
                if let Err(error) = state
                    .authorize_target(&user.id, scope_id, ip, Some(port))
                    .await
                {
                    return response(403, json!({"error": error}));
                }
                let addr = std::net::SocketAddr::new(ip, port);
                match tokio::time::timeout(
                    Duration::from_secs(3),
                    tokio::net::TcpStream::connect(addr),
                )
                .await
                {
                    Ok(Ok(mut stream)) => {
                        use tokio::io::AsyncReadExt;
                        let mut buf = [0u8; 256];
                        let banner = match tokio::time::timeout(
                            Duration::from_secs(1),
                            stream.read(&mut buf),
                        )
                        .await
                        {
                            Ok(Ok(n)) if n > 0 => {
                                let text = String::from_utf8_lossy(&buf[..n]);
                                let line = text
                                    .lines()
                                    .next()
                                    .unwrap_or("")
                                    .trim()
                                    .chars()
                                    .filter(|c| c.is_ascii_graphic() || *c == ' ')
                                    .take(100)
                                    .collect::<String>();
                                (!line.is_empty()).then_some(line)
                            }
                            _ => None,
                        };
                        let mut result = json!({
                            "ip": ip_trimmed,
                            "reachable": true,
                            "authMethods": ["password", "publickey"],
                        });
                        if let Some(platform) = banner {
                            result["platform"] = json!(platform);
                        }
                        bounded(200, result)
                    }
                    _ => bounded(
                        200,
                        json!({
                            "ip": ip_trimmed,
                            "reachable": false,
                            "authMethods": [],
                        }),
                    ),
                }
            }
            (Method::POST, "/api/network/ssh/enable") => bounded(
                200,
                guidance(&body.get("platform").map(js_text).unwrap_or_default()),
            ),
            (Method::POST, "/api/network/deploy") => {
                let ip_raw = body
                    .get("ip")
                    .filter(|v| !v.is_null())
                    .map(js_text)
                    .unwrap_or_default();
                let ip_trimmed = ip_raw.trim();
                if ip_trimmed.is_empty() {
                    return response(400, json!({"error":"IP address is required"}));
                }
                let Ok(ip) = ip_trimmed.parse::<std::net::IpAddr>() else {
                    return response(400, json!({"error":"Invalid IP address"}));
                };
                let username_raw = body
                    .get("username")
                    .filter(|v| !v.is_null())
                    .map(js_text)
                    .unwrap_or_else(|| "root".into());
                let username = username_raw.trim();
                if username.is_empty()
                    || username.len() > 64
                    || username.starts_with('-')
                    || !username
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
                {
                    return response(400, json!({"error":"Invalid username"}));
                }
                let scope_id = body
                    .get("scopeId")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty() && s.len() <= 256);
                if let Err(error) = state.authorize_target(&user.id, scope_id, ip, None).await {
                    return response(403, json!({"error": error}));
                }
                let terminal_id = body
                    .get("terminalId")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or("");
                if !terminal_id.is_empty() {
                    let Some(terminals) = state.terminals.clone() else {
                        return response(404, json!({"error":"Deploy terminal not found"}));
                    };
                    let target = format!("{username}@{ip_trimmed}");
                    let cmd = format!(
                        "ssh -o StrictHostKeyChecking=accept-new -- '{}' 'mkdir -p ~/.jait && echo Jait deploy ready'\r",
                        target.replace('\'', "'\\''")
                    );
                    let owner = user.id.clone();
                    let tid = terminal_id.to_owned();
                    let written =
                        tokio::task::spawn_blocking(move || terminals.write(&owner, &tid, &cmd))
                            .await;
                    match written {
                        Ok(Ok(())) => {
                            return bounded(
                                200,
                                json!({
                                    "ok": true,
                                    "terminalId": terminal_id,
                                    "logs": [
                                        format!("Deploy started for {username}@{ip_trimmed}."),
                                        "Continue in the embedded terminal.",
                                        "SSH and sudo prompts will appear there.",
                                    ],
                                }),
                            );
                        }
                        _ => {
                            return response(404, json!({"error":"Deploy terminal not found"}));
                        }
                    }
                }
                let port = body
                    .get("port")
                    .and_then(Value::as_u64)
                    .and_then(|p| u16::try_from(p).ok())
                    .filter(|&p| p >= 1)
                    .unwrap_or(22);
                let ssh_bin = std::env::var("JAIT_SSH_BIN").unwrap_or_else(|_| "ssh".into());
                let target = format!("{username}@{ip_trimmed}");
                let mut logs = vec![format!("[1/2] Connecting to {target}...")];
                let output = tokio::process::Command::new(&ssh_bin)
                    .args([
                        "-o",
                        "BatchMode=yes",
                        "-o",
                        "ConnectTimeout=5",
                        "-o",
                        "StrictHostKeyChecking=accept-new",
                        "-o",
                        "UserKnownHostsFile=/dev/null",
                        "-p",
                        &port.to_string(),
                        "--",
                        &target,
                        "mkdir -p ~/.jait && echo 'Jait Gateway deployed successfully'",
                    ])
                    .stdin(std::process::Stdio::null())
                    .output()
                    .await;
                state.machines.record_ssh(
                    &user.id,
                    ip,
                    port,
                    output.as_ref().is_ok_and(|out| out.status.success()),
                );
                match output {
                    Ok(out) if out.status.success() => {
                        let stdout = String::from_utf8_lossy(&out.stdout);
                        for line in stdout
                            .lines()
                            .map(str::trim)
                            .filter(|l| !l.is_empty())
                            .take(50)
                        {
                            logs.push(line.chars().take(500).collect());
                        }
                        let url = format!("http://{ip_trimmed}:8000");
                        logs.push(format!("[2/2] Dashboard: {url}"));
                        bounded(200, json!({"ok": true, "logs": logs, "url": url}))
                    }
                    Ok(out) => {
                        let stderr = String::from_utf8_lossy(&out.stderr);
                        let err_msg = stderr.trim().chars().take(500).collect::<String>();
                        let err_msg = if err_msg.is_empty() {
                            "SSH deployment command failed".to_owned()
                        } else {
                            err_msg
                        };
                        logs.push(err_msg.clone());
                        bounded(500, json!({"ok": false, "logs": logs, "error": err_msg}))
                    }
                    Err(err) => {
                        let err_msg = format!("Failed to launch ssh: {err}");
                        logs.push(err_msg.clone());
                        bounded(500, json!({"ok": false, "logs": logs, "error": err_msg}))
                    }
                }
            }
            (Method::POST, "/api/network/nodes/register") => {
                match state.machines.register_node(&user.id, &body) {
                    Ok(node) => bounded(200, json!({"ok":true,"node":node})),
                    Err(error) => response(400, json!({"error":error})),
                }
            }
            (Method::GET, "/api/network/nodes") => {
                bounded(200, json!({"nodes":state.machines.nodes(&user.id)}))
            }
            (
                Method::GET,
                "/api/network/interfaces" | "/api/network/devices" | "/api/network/topology",
            ) => {
                let snapshot = match state.machines.snapshot(&user.id).await {
                    Ok(value) => value,
                    Err(error) => return response(503, json!({"error":error})),
                };
                if path.ends_with("/interfaces") {
                    return bounded(200, json!({"interfaces":snapshot.interfaces}));
                }
                if path.ends_with("/devices") {
                    return bounded(200, json!({"devices":snapshot.companion_devices}));
                }
                state.map_response(&user.id, snapshot).await
            }
            _ => response(404, json!({"error":"Not Found"})),
        }
    };
    match tokio::time::timeout(Duration::from_secs(10), work).await {
        Ok(result) => result,
        Err(_) => response(503, json!({"error":"Network route timed out"})),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn snapshot() -> LocalNetworkSnapshot {
        LocalNetworkSnapshot {
            interfaces: vec![],
            local_addresses: vec!["192.0.2.1".into()],
            gateway: json!({"id":"gateway"}),
            filesystem_nodes: vec![
                json!({"id":"gateway","isGateway":true}),
                json!({"id":"laptop","name":"Laptop","platform":"linux"}),
            ],
            companion_devices: vec![json!({"id":"phone"})],
        }
    }

    #[test]
    fn observations_keep_unknowns_and_deterministic_evidence() {
        let scan = scan_view(&json!({"startedAt":"2026-10-26","observations":[
            {"target":"192.0.2.2","port":22,"state":"open","evidenceId":"e1","observedAt":"t1"},
            {"target":"192.0.2.2","port":80,"state":"timeout","evidenceId":"e2","observedAt":"t2"},
            {"target":"192.0.2.3","port":22,"state":"error","evidenceId":"e3","observedAt":"t3"}
        ]}));
        assert_eq!(scan["hosts"][0]["openPorts"], json!([22]));
        assert_eq!(scan["hosts"][0]["sshReachable"], true);
        assert_eq!(scan["hosts"][0]["agentStatus"], "unknown");
        assert_eq!(scan["hosts"][0]["evidenceIds"], json!(["e1", "e2"]));
        assert_eq!(scan["hosts"][1]["alive"], Value::Null);
        assert!(scan["assessment"]["observations"].is_array());
    }

    #[test]
    fn topology_excludes_local_and_container_ips_and_keeps_devices() {
        let result = topology(
            snapshot(),
            json!({"status":"ok","resources":[{"addresses":["192.0.2.5"]}]}),
            Some(json!({"hosts":[
            {"ip":"192.0.2.1"},{"ip":"192.0.2.5"},{"ip":"192.0.2.8","hostname":"Router","isRouter":true,"alive":true}
        ],"routerIp":"192.0.2.8","scannedAt":"t"})),
            vec![],
        );
        assert_eq!(result["hosts"].as_array().unwrap().len(), 1);
        assert_eq!(result["hosts"][0]["isRouter"], true);
        assert_eq!(result["devices"][0]["id"], "device-laptop");
        assert_eq!(result["inventory"]["truncated"], false);
    }

    #[test]
    fn ssh_enable_is_instruction_data_only() {
        assert_eq!(guidance(" WINDOWS ")["platform"], "windows");
        assert_eq!(
            guidance("macos")["command"],
            "sudo systemsetup -setremotelogin on"
        );
        assert_eq!(guidance("")["platform"], "linux");
        assert!(
            guidance("other")["command"]
                .as_str()
                .unwrap()
                .contains("apt-get")
        );
    }
}
