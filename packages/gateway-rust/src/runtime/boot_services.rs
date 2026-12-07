//! Composed startup and maintenance background services:
//! - `graphifyBootstrap` (`ensure_graphify_runtime_on_boot`)
//! - `sandboxMaintenance` (`sweep_stale_sandboxes`)
//! - `mcpConfiguredConnections` (`connect_configured_mcp_servers`)
//!
//! All network and process effects are bounded by timeouts and cancelled on shutdown.
use crate::{
    execution::process_runner::ProcessCancellation,
    security::ssrf_guard::SsrfGuard,
    services::code_graph::{
        engine::{ExecOutput, ExecRequest, Executor, GraphError},
        runtime::{GraphifyRuntime, PACKAGE_NAME, PACKAGE_VERSION},
    },
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    net::IpAddr,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime},
};
use tokio::process::Command;

/// Local process executor for startup Graphify inspection/provisioning.
fn local_graphify_executor() -> Executor {
    Arc::new(|request: ExecRequest| {
        Box::pin(async move {
            let mut cmd = Command::new(&request.command);
            cmd.args(&request.args);
            if let Some(cwd) = &request.cwd {
                cmd.current_dir(cwd);
            }
            cmd.env_clear();
            cmd.envs(&request.env);
            cmd.kill_on_drop(true);
            let output = tokio::time::timeout(Duration::from_secs(10), cmd.output())
                .await
                .map_err(|_| GraphError::runtime("Graphify probe timed out"))?
                .map_err(|err| GraphError::io(err, "spawn", &request.command))?;
            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
                return Err(GraphError::runtime(if stderr.is_empty() {
                    format!("Graphify exited with status {}", output.status)
                } else {
                    stderr
                }));
            }
            Ok(ExecOutput {
                stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
                stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            })
        })
    })
}

/// Startup Graphify runtime bootstrap (`ensureGraphifyRuntime` parity).
/// Probes the configured or managed Graphify runtime and persists `runtime/graphify/runtime.json`
/// when ready. Avoids spawning network installs unless `JAIT_GRAPHIFY_AUTO_PROVISION=1` is set.
pub async fn ensure_graphify_runtime_on_boot(state_dir: PathBuf, stop: ProcessCancellation) {
    if stop.is_cancelled() {
        return;
    }
    let env: BTreeMap<String, String> = std::env::vars().collect();
    let explicit_cmd = env
        .get("JAIT_GRAPHIFY_COMMAND")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .is_some();
    let auto_provision = env
        .get("JAIT_GRAPHIFY_AUTO_PROVISION")
        .is_some_and(|v| matches!(v.trim(), "1" | "true" | "TRUE" | "yes"));
    let runtime = GraphifyRuntime::new(
        state_dir.to_string_lossy().into_owned(),
        env,
        local_graphify_executor(),
    );
    let paths = runtime.paths();
    let managed_exists = tokio::fs::metadata(&paths.command_path).await.is_ok();
    if !explicit_cmd && !managed_exists && !auto_provision {
        return;
    }
    let status = tokio::select! {
        biased;
        _ = stop.wait_cancelled() => return,
        res = async {
            if explicit_cmd || managed_exists {
                Ok(runtime.inspect().await)
            } else {
                runtime.ensure().await
            }
        } => match res {
            Ok(status) => status,
            Err(_) => return,
        }
    };
    if stop.is_cancelled() {
        return;
    }
    if tokio::fs::create_dir_all(&paths.runtime_dir).await.is_ok() {
        let metadata = json!({
            "packageName": PACKAGE_NAME,
            "packageVersion": PACKAGE_VERSION,
            "command": status.command,
            "version": status.version,
            "ready": status.ready,
            "managed": status.managed,
            "error": status.error,
            "checkedAt": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        });
        if let Ok(bytes) = serde_json::to_vec_pretty(&metadata) {
            let _ = tokio::fs::write(&paths.metadata_path, bytes).await;
        }
    }
}

/// Periodic sandbox maintenance (`sandboxMaintenance` parity).
/// Sweeps expired non-symlink subdirectories directly inside `<state_dir>/sandboxes`.
pub async fn sweep_stale_sandboxes(state_dir: &Path, max_age_secs: u64) -> usize {
    let sandboxes_root = state_dir.join("sandboxes");
    let Ok(mut entries) = tokio::fs::read_dir(&sandboxes_root).await else {
        return 0;
    };
    let now = SystemTime::now();
    let max_age = Duration::from_secs(max_age_secs);
    let mut removed = 0usize;
    while let Ok(Some(entry)) = entries.next_entry().await {
        let Ok(file_type) = entry.file_type().await else {
            continue;
        };
        if file_type.is_symlink() || !file_type.is_dir() {
            continue;
        }
        let path = entry.path();
        let has_expired_marker = tokio::fs::metadata(path.join(".expired")).await.is_ok();
        let is_old = tokio::fs::metadata(&path)
            .await
            .ok()
            .and_then(|meta| meta.modified().ok())
            .and_then(|mtime| now.duration_since(mtime).ok())
            .is_some_and(|age| age >= max_age);
        if has_expired_marker || is_old {
            if tokio::fs::remove_dir_all(&path).await.is_ok() {
                removed += 1;
            }
        }
    }
    removed
}

#[derive(Debug, Deserialize)]
struct McpServersFile {
    #[serde(default)]
    servers: Vec<McpConfiguredServer>,
}

fn default_enabled() -> bool {
    true
}

fn valid_header(name: &str, value: &str) -> bool {
    let name = name.trim();
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+.^_`|~-".contains(&b))
        && !value.bytes().any(|b| matches!(b, b'\r' | b'\n' | b'\0'))
}

#[derive(Debug, Deserialize)]
struct McpConfiguredServer {
    id: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    transport: Option<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    headers: BTreeMap<String, String>,
    #[serde(default = "default_enabled")]
    enabled: bool,
}

fn is_loopback_host(host: &str) -> bool {
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    let trimmed = host.trim_start_matches('[').trim_end_matches(']');
    trimmed.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// Startup external MCP connection bootstrap (`mcpConfiguredConnections` / `mcpManager.connectAll`).
/// Reads `<state_dir>/mcp-servers.json`, connects to configured HTTP MCP servers via bounded
/// JSON-RPC `initialize` + `tools/list`, and writes a non-secret connection status summary.
pub async fn connect_configured_mcp_servers(state_dir: PathBuf, stop: ProcessCancellation) {
    if stop.is_cancelled() {
        return;
    }
    let config_path = state_dir.join("mcp-servers.json");
    let Ok(raw) = tokio::fs::read(&config_path).await else {
        return;
    };
    let Ok(parsed) = serde_json::from_slice::<McpServersFile>(&raw) else {
        return;
    };
    if parsed.servers.is_empty() {
        return;
    }
    let Ok(client) = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(5))
        .build()
    else {
        return;
    };
    let ssrf = SsrfGuard::default();
    let mut snapshots = Vec::new();
    for server in parsed.servers.into_iter().take(32) {
        if stop.is_cancelled() {
            return;
        }
        let id = server.id.trim().to_owned();
        if id.is_empty() || !server.enabled {
            continue;
        }
        let name = server
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&id)
            .to_owned();
        let transport = server.transport.as_deref().unwrap_or("http");
        if transport != "http" {
            snapshots.push(json!({
                "id": id,
                "name": name,
                "status": "skipped",
                "toolCount": 0,
            }));
            continue;
        }
        let Some(url_str) = server
            .url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            snapshots.push(json!({
                "id": id,
                "name": name,
                "status": "error",
                "toolCount": 0,
                "error": "Missing HTTP URL",
            }));
            continue;
        };
        let Ok(url) = reqwest::Url::parse(url_str) else {
            snapshots.push(json!({
                "id": id,
                "name": name,
                "status": "error",
                "toolCount": 0,
                "error": "Invalid HTTP URL",
            }));
            continue;
        };
        if !matches!(url.scheme(), "http" | "https") {
            snapshots.push(json!({
                "id": id,
                "name": name,
                "status": "error",
                "toolCount": 0,
                "error": "Unsupported MCP URL scheme",
            }));
            continue;
        }
        let host = url.host_str().unwrap_or("");
        if !is_loopback_host(host) && ssrf.validate(url_str).is_err() {
            snapshots.push(json!({
                "id": id,
                "name": name,
                "status": "error",
                "toolCount": 0,
                "error": "Blocked by SSRF policy",
            }));
            continue;
        }
        let mut init_req = client
            .post(url.clone())
            .header(
                reqwest::header::ACCEPT,
                "application/json, text/event-stream",
            )
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": {
                    "protocolVersion": "2024-11-05",
                    "capabilities": {},
                    "clientInfo": { "name": "jait-gateway", "version": crate::VERSION },
                }
            }));
        for (k, v) in &server.headers {
            if valid_header(k, v) {
                init_req = init_req.header(k.trim(), v.as_str());
            }
        }
        let outcome = tokio::select! {
            biased;
            _ = stop.wait_cancelled() => return,
            res = init_req.send() => res,
        };
        let Ok(resp) = outcome else {
            snapshots.push(json!({
                "id": id,
                "name": name,
                "status": "error",
                "toolCount": 0,
                "error": "MCP initialize request failed",
            }));
            continue;
        };
        if !resp.status().is_success() {
            snapshots.push(json!({
                "id": id,
                "name": name,
                "status": "error",
                "toolCount": 0,
                "error": format!("MCP initialize HTTP {}", resp.status().as_u16()),
            }));
            continue;
        }
        // Best-effort tools/list probe so connected status includes discovered tool count.
        let mut list_req = client
            .post(url)
            .header(
                reqwest::header::ACCEPT,
                "application/json, text/event-stream",
            )
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/list",
                "params": {}
            }));
        for (k, v) in &server.headers {
            if valid_header(k, v) {
                list_req = list_req.header(k.trim(), v.as_str());
            }
        }
        let list_outcome = tokio::select! {
            biased;
            _ = stop.wait_cancelled() => return,
            res = list_req.send() => res,
        };
        let tool_count = match list_outcome {
            Ok(list_resp) if list_resp.status().is_success() => list_resp
                .json::<Value>()
                .await
                .ok()
                .and_then(|v| {
                    v.pointer("/result/tools")
                        .and_then(Value::as_array)
                        .map(Vec::len)
                })
                .unwrap_or(0),
            _ => 0,
        };
        snapshots.push(json!({
            "id": id,
            "name": name,
            "status": "connected",
            "toolCount": tool_count,
            "connectedAt": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        }));
    }
    let summary = json!({
        "updatedAt": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        "servers": snapshots,
    });
    if let Ok(bytes) = serde_json::to_vec_pretty(&summary) {
        let _ = tokio::fs::write(state_dir.join("mcp-connections-status.json"), bytes).await;
    }
}
