//! Composed startup and maintenance background services:
//! - `graphifyBootstrap` (`ensure_graphify_runtime_on_boot`)
//! - `sandboxMaintenance` (`sweep_stale_sandboxes`)
//! - `mcpConfiguredConnections` (`connect_configured_mcp_servers`)
//!
//! All network and process effects are bounded by timeouts and cancelled on shutdown.
use crate::{
    execution::process_runner::ProcessCancellation,
    services::code_graph::{
        engine::{ExecOutput, ExecRequest, Executor, GraphError},
        runtime::{GraphifyRuntime, PACKAGE_NAME, PACKAGE_VERSION},
    },
};
use serde_json::json;
use std::{
    collections::BTreeMap,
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
        if (has_expired_marker || is_old) && tokio::fs::remove_dir_all(&path).await.is_ok() {
            removed += 1;
        }
    }
    removed
}

/// Reuse the same live sessions that supply reviewed tools to interactive
/// chat, HTTP and MCP callers. Boot shutdown cancels outstanding handshakes.
pub(crate) async fn connect_configured_mcp_servers(
    hub: super::external_mcp::Hub,
    stop: ProcessCancellation,
) {
    hub.bootstrap(stop).await;
}
