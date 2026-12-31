//! Native JavaScript plugin host and live tool publication hub.
//!
//! Confined manifest discovery and durable lifecycle state remain owned by
//! `crate::plugins::manager::PluginManager`. This runtime pins each admitted
//! entry file descriptor by SHA-256 (and Unix device/inode), loads it via its
//! real `file://` URL inside a dedicated per-plugin Node ESM worker process so
//! `node_modules`, relative imports, and `import.meta.url` resolve normally,
//! and publishes validated, collision-checked executable tools into the live
//! owner-scoped tool surfaces.
use crate::{
    execution::process_runner::ProcessCancellation,
    plugins::{
        contracts::{
            PluginContext, PluginContribution, PluginDescriptor, PluginEntry, PluginError,
            PluginLog, PluginModule, PluginToolDeclaration, ToolCategory, ToolTier, define_plugin,
            to_plugin_tool_definition,
        },
        manager::{
            DiscoveredPlugin, Limits, Operation, PluginHost, PluginManager, PluginStore,
            Result as PluginResult, discover_admitted,
        },
    },
    routes::{
        auth::AuthState,
        plugins::{PluginError as RoutePluginError, PluginManagerPort, PluginOperation},
    },
    runtime::blocking::BlockingLane,
    security::{
        consent_executor::{ExecutionOrigin, ToolExecutionContext},
        contracts::Risk,
        tool_permissions::ConsentLevel,
    },
    services::users::UserService,
    tools::registry::normalize_tool_definition,
};
use futures_util::future::BoxFuture;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs::File,
    io::Read,
    num::NonZeroU16,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        Arc, LazyLock, Mutex, RwLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, Command},
    sync::{Mutex as AsyncMutex, oneshot},
    task::JoinHandle,
};

const MAX_ENTRY_BYTES: usize = 4 * 1024 * 1024;
const MAX_RPC_LINE_BYTES: usize = 2 * 1024 * 1024;
const MAX_STDERR_BYTES: usize = 8 * 1024;
const MAX_DESCRIPTION_BYTES: usize = 16 * 1024;
const MAX_SCHEMA_BYTES: usize = 256 * 1024;
const MAX_DISCOVERY_BYTES: usize = 64 * 1024;
const DEFAULT_SETUP_TIMEOUT: Duration = Duration::from_secs(25);
const DEFAULT_CALL_TIMEOUT: Duration = Duration::from_secs(120);
const DISPOSE_RPC_TIMEOUT: Duration = Duration::from_millis(3_500);
const RPC_PREFIX: &str = "\u{001e}JAIT_PLUGIN_RPC ";

/// Gateway-internal secrets that must never be inherited by plugin child processes.
const STRIPPED_PLUGIN_ENV_VARS: &[&str] = &[
    "JWT_SECRET",
    "JAIT_SECRETS_KEY",
    "JAIT_SECRET_KEY",
    "HOOK_SECRET",
    "JAIT_DESKTOP_HOOK_SECRET",
    "JAIT_INTERNAL_TOKEN",
    "JAIT_AUTH_TOKEN",
    "JAIT_ADMIN_TOKEN",
];

const PLUGIN_WORKER_SCRIPT: &str = r#"
import { createHash } from "node:crypto";
import { lstatSync, readFileSync } from "node:fs";
import { createInterface } from "node:readline";
import { pathToFileURL } from "node:url";

const RPC_PREFIX = "\u001eJAIT_PLUGIN_RPC ";
const MAX_ENTRY_BYTES = 4 * 1024 * 1024;

// Capture the real stdout writer before redirecting console/stdout so plugin
// logging can never corrupt the framed JSON-RPC protocol stream.
const rpcWrite = process.stdout.write.bind(process.stdout);
const stderrWrite = process.stderr.write.bind(process.stderr);
process.stdout.write = (...args) => stderrWrite(...args);
console.log = console.error;
console.info = console.error;
console.debug = console.error;
console.warn = console.error;

function sendFrame(payload) {
  let encoded;
  try {
    encoded = JSON.stringify(payload);
  } catch (error) {
    encoded = JSON.stringify({
      type: payload?.type ?? "error",
      id: payload?.id ?? null,
      ok: false,
      error: `Failed to serialize plugin response: ${error instanceof Error ? error.message : String(error)}`,
    });
  }
  rpcWrite(RPC_PREFIX + encoded + "\n");
}

function formatError(err) {
  if (err instanceof Error) {
    return (err.stack || err.message || String(err)).slice(0, 2048);
  }
  return String(err).slice(0, 2048);
}

let plugin = null;
let pluginId = "";
let currentConfig = {};
let initialized = false;
let disposing = false;
const handlers = new Map();
const activeCalls = new Map();
const pendingConfigSets = new Map();
let nextConfigReq = 1;

function requestHostSetConfig(value) {
  if (!value || typeof value !== "object" || Array.isArray(value)) {
    return Promise.reject(new Error("Plugin config must be a JSON object"));
  }
  const reqId = `cfg-${nextConfigReq++}`;
  return new Promise((resolve, reject) => {
    pendingConfigSets.set(reqId, { resolve, reject });
    sendFrame({ type: "config_set", id: reqId, config: value });
  });
}

function normalizeResult(raw) {
  if (raw && typeof raw === "object" && !Array.isArray(raw) && typeof raw.ok === "boolean") {
    const out = {
      ok: raw.ok,
      message:
        typeof raw.message === "string"
          ? raw.message
          : raw.ok
            ? "ok"
            : "Plugin tool returned an error",
    };
    if (raw.data !== undefined) {
      out.data = raw.data;
    }
    return out;
  }
  if (typeof raw === "string") {
    return { ok: true, message: raw };
  }
  return {
    ok: true,
    message: raw === undefined || raw === null ? "ok" : JSON.stringify(raw),
    ...(raw !== undefined && raw !== null ? { data: raw } : {}),
  };
}

function serializeTool(tool) {
  if (typeof tool === "string") {
    const name = tool.trim();
    return name ? { name, hasExecute: false } : null;
  }
  if (!tool || typeof tool !== "object") return null;
  const name = typeof tool.name === "string" ? tool.name.trim() : "";
  if (!name) return null;
  const hasExecute = typeof tool.execute === "function";
  if (hasExecute) {
    handlers.set(name, tool.execute);
  }
  const entry = {
    name,
    description: typeof tool.description === "string" ? tool.description : "",
    parameters:
      tool.parameters && typeof tool.parameters === "object" && !Array.isArray(tool.parameters)
        ? tool.parameters
        : { type: "object", properties: {} },
    hasExecute,
  };
  if (typeof tool.displayName === "string" && tool.displayName.trim()) {
    entry.displayName = tool.displayName.trim();
  }
  if (typeof tool.tier === "string") entry.tier = tool.tier;
  if (typeof tool.category === "string") entry.category = tool.category;
  if (typeof tool.risk === "string") entry.risk = tool.risk;
  if (typeof tool.defaultConsentLevel === "string") {
    entry.defaultConsentLevel = tool.defaultConsentLevel;
  }
  if (tool.discovery && typeof tool.discovery === "object" && !Array.isArray(tool.discovery)) {
    entry.discovery = tool.discovery;
  }
  return entry;
}

const rl = createInterface({ input: process.stdin, crlfDelay: Infinity });

async function handleInit(msg) {
  try {
    if (initialized) {
      throw new Error("Plugin worker already initialized");
    }
    pluginId = String(msg.pluginId ?? "");
    const entryPath = String(msg.entryPath ?? "");
    const expectedSha256 = String(msg.expectedSha256 ?? "");
    if (!entryPath || !expectedSha256) {
      throw new Error("Missing pinned plugin entry metadata");
    }
    const st = lstatSync(entryPath, { bigint: true });
    if (!st.isFile() || st.isSymbolicLink()) {
      throw new Error("Plugin entry is not a regular file");
    }
    if (msg.expectedDev !== undefined && msg.expectedDev !== null && st.dev.toString() !== String(msg.expectedDev)) {
      throw new Error("Plugin entry device changed before import");
    }
    if (msg.expectedIno !== undefined && msg.expectedIno !== null && st.ino.toString() !== String(msg.expectedIno)) {
      throw new Error("Plugin entry inode changed before import");
    }
    const raw = readFileSync(entryPath);
    if (raw.length > MAX_ENTRY_BYTES) {
      throw new Error("Plugin entry byte limit exceeded");
    }
    const digest = createHash("sha256").update(raw).digest("hex");
    if (digest !== expectedSha256) {
      throw new Error("Plugin entry content changed before import");
    }

    const mod = await import(pathToFileURL(entryPath).href);
    plugin = mod?.default ?? mod?.plugin ?? mod;
    if (
      typeof plugin?.id === "string" &&
      plugin.id.trim().length > 0 &&
      plugin.id.trim() !== pluginId
    ) {
      throw new Error("Plugin executable identity does not match manifest");
    }

    currentConfig =
      msg.config && typeof msg.config === "object" && !Array.isArray(msg.config)
        ? { ...msg.config }
        : {};

    const ctx = {
      gatewayVersion: String(msg.gatewayVersion ?? ""),
      projectRoot: String(msg.projectRoot ?? ""),
      getConfig: () => ({ ...currentConfig }),
      setConfig: async (value) => {
        await requestHostSetConfig(value);
        currentConfig = { ...value };
      },
      log: {
        info: (m, ...a) => console.error(`[plugin:${pluginId}]`, m, ...a),
        warn: (m, ...a) => console.error(`[plugin:${pluginId}] WARN`, m, ...a),
        error: (m, ...a) => console.error(`[plugin:${pluginId}] ERROR`, m, ...a),
      },
    };

    let contribution = null;
    if (typeof plugin?.setup === "function") {
      contribution = await plugin.setup(ctx);
    }

    const tools = Array.isArray(contribution?.tools)
      ? contribution.tools.map(serializeTool).filter(Boolean)
      : [];
    const hasDispose = typeof plugin?.dispose === "function";
    const keepAlive = handlers.size > 0 || hasDispose;
    initialized = true;
    sendFrame({
      type: "init_result",
      id: msg.id,
      ok: true,
      tools,
      hasDispose,
      keepAlive,
    });
    if (!keepAlive) {
      rl.close();
      setImmediate(() => process.exit(0));
    }
  } catch (err) {
    sendFrame({
      type: "init_result",
      id: msg.id,
      ok: false,
      error: formatError(err),
    });
    rl.close();
    setImmediate(() => process.exit(1));
  }
}

async function handleCall(msg) {
  const id = msg.id;
  const toolName = String(msg.tool ?? "");
  const handler = handlers.get(toolName);
  if (!handler) {
    sendFrame({
      type: "call_result",
      id,
      ok: false,
      error: `Plugin tool '${toolName}' has no executable handler`,
    });
    return;
  }
  const controller = new AbortController();
  activeCalls.set(id, controller);
  const toolContext = {
    ...(msg.context && typeof msg.context === "object" ? msg.context : {}),
    signal: controller.signal,
  };
  try {
    const raw = await handler(msg.input ?? {}, toolContext);
    sendFrame({
      type: "call_result",
      id,
      ok: true,
      result: normalizeResult(raw),
    });
  } catch (err) {
    sendFrame({
      type: "call_result",
      id,
      ok: false,
      error: formatError(err),
    });
  } finally {
    activeCalls.delete(id);
  }
}

async function handleDispose(msg) {
  if (disposing) return;
  disposing = true;
  for (const controller of activeCalls.values()) {
    try {
      controller.abort(new Error("Plugin disposing"));
    } catch {}
  }
  activeCalls.clear();
  try {
    if (typeof plugin?.dispose === "function") {
      await plugin.dispose();
    }
    sendFrame({ type: "dispose_result", id: msg.id, ok: true });
  } catch (err) {
    sendFrame({
      type: "dispose_result",
      id: msg.id,
      ok: false,
      error: formatError(err),
    });
  } finally {
    rl.close();
    setImmediate(() => process.exit(0));
  }
}

rl.on("line", (line) => {
  if (!line.trim()) return;
  let msg;
  try {
    msg = JSON.parse(line);
  } catch {
    return;
  }
  switch (msg.type) {
    case "init":
      void handleInit(msg);
      break;
    case "call":
      void handleCall(msg);
      break;
    case "cancel":
      try {
        activeCalls.get(msg.id)?.abort(new Error("Cancelled"));
      } catch {}
      break;
    case "config_updated":
      if (msg.config && typeof msg.config === "object" && !Array.isArray(msg.config)) {
        currentConfig = { ...msg.config };
      }
      break;
    case "config_set_result": {
      const waiter = pendingConfigSets.get(msg.id);
      if (waiter) {
        pendingConfigSets.delete(msg.id);
        if (msg.ok) waiter.resolve();
        else waiter.reject(new Error(String(msg.error ?? "Failed to persist plugin config")));
      }
      break;
    }
    case "dispose":
      void handleDispose(msg);
      break;
    default:
      break;
  }
});

rl.on("close", () => {
  if (disposing) return;
  disposing = true;
  for (const controller of activeCalls.values()) {
    try {
      controller.abort(new Error("Plugin host closed"));
    } catch {}
  }
  activeCalls.clear();
  Promise.resolve()
    .then(() => (typeof plugin?.dispose === "function" ? plugin.dispose() : undefined))
    .catch(() => {})
    .finally(() => process.exit(0));
});

process.on("unhandledRejection", (reason) => {
  console.error(`[plugin:${pluginId || "worker"}] unhandledRejection:`, formatError(reason));
});
process.on("uncaughtException", (err) => {
  console.error(`[plugin:${pluginId || "worker"}] uncaughtException:`, formatError(err));
});
"#;

struct TracingPluginLog;

impl PluginLog for TracingPluginLog {
    fn info(&self, _message: &str, _args: &[Value]) {}
    fn warn(&self, _message: &str, _args: &[Value]) {}
    fn error(&self, _message: &str, _args: &[Value]) {}
}

pub(crate) fn tool_alias(name: &str) -> String {
    name.replace(['.', '-'], "_").to_ascii_lowercase()
}

fn valid_tool_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && !name.starts_with('.')
        && !name.ends_with('.')
        && !name.contains("..")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn reserved_tool_aliases() -> &'static HashSet<String> {
    static RESERVED: LazyLock<HashSet<String>> = LazyLock::new(|| {
        let mut set = HashSet::new();
        let mut add = |name: &str| {
            if !name.is_empty() {
                set.insert(tool_alias(name));
            }
        };
        if let Ok(base) = super::chat_tools::project_tool_definitions_cached() {
            for def in base {
                if let Some(name) = def["name"].as_str() {
                    add(name);
                }
            }
        }
        let management = super::external_mcp::Hub::management_definitions();
        let account = super::account_tools::definitions();
        let plan = crate::tools::plan::definitions();
        let email = crate::tools::email_tools::definitions();
        let chat_actions = crate::routes::chat::actions::definitions();
        for def in management
            .iter()
            .chain(account.iter())
            .chain(plan.iter())
            .chain(email.iter())
            .chain(chat_actions.iter())
            .chain(crate::tools::homeassistant_tools::definitions().iter())
            .chain(crate::tools::meeting_notes_tools::definitions().iter())
            .chain(crate::tools::ui_control::definitions().iter())
            .chain(crate::tools::camera::DEFINITIONS.iter())
        {
            if let Some(name) = def["name"].as_str() {
                add(name);
            }
        }
        for def in crate::tools::messenger::runnable_definitions() {
            if let Some(name) = def["name"].as_str() {
                add(name);
            }
        }
        add(crate::tools::code_mode::NAME);
        if let Some(name) = super::utcp::definition()["name"].as_str() {
            add(name);
        }
        #[cfg(target_os = "linux")]
        if let Some(name) = super::secret_files::definition()["name"].as_str() {
            add(name);
        }
        for extra in [
            "read",
            "jait.terminal",
            "jait.catalog",
            "jait.link",
            "jait.todos",
            "todo",
            "tools.list",
            "tools.search",
            "tools.execute",
            "agent",
            "agent.spawn",
            "agent.github",
            "team.chat",
            "thread.control",
            "user.ask",
            "user.notify",
            "decision.evaluate",
            "loop.goal",
            "loop.check",
            "loop.progress",
            "loop.pause",
            "loop.resume",
            "loop.status",
        ] {
            add(extra);
        }
        set
    });
    &RESERVED
}

fn setup_timeout() -> Duration {
    std::env::var("JAIT_PLUGIN_SETUP_TIMEOUT_MS")
        .ok()
        .and_then(|raw| raw.trim().parse::<u64>().ok())
        .map(|ms| Duration::from_millis(ms.clamp(500, 60_000)))
        .unwrap_or(DEFAULT_SETUP_TIMEOUT)
}

fn call_timeout() -> Duration {
    std::env::var("JAIT_PLUGIN_CALL_TIMEOUT_MS")
        .ok()
        .and_then(|raw| raw.trim().parse::<u64>().ok())
        .map(|ms| Duration::from_millis(ms.clamp(500, 300_000)))
        .unwrap_or(DEFAULT_CALL_TIMEOUT)
}

fn node_binary() -> String {
    std::env::var("JAIT_PLUGIN_NODE_BIN")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "node".to_owned())
}

fn resolve_confined_entry_path(
    plugin: &DiscoveredPlugin,
    entry: &File,
) -> PluginResult<(PathBuf, Option<String>, Option<String>)> {
    let canonical_dir = plugin
        .directory
        .canonicalize()
        .map_err(|e| PluginError::Error(format!("Cannot resolve plugin directory: {e}")))?;

    #[cfg(target_os = "linux")]
    let resolved = {
        use std::os::fd::AsRawFd;
        let fd_path = format!("/proc/self/fd/{}", entry.as_raw_fd());
        let target = std::fs::read_link(&fd_path)
            .map_err(|e| PluginError::Error(format!("Cannot resolve plugin entry path: {e}")))?;
        if target
            .to_string_lossy()
            .ends_with(" (deleted)")
        {
            return Err(PluginError::Error(
                "Plugin entry file was removed before load".into(),
            ));
        }
        target
    };

    #[cfg(not(target_os = "linux"))]
    let resolved = {
        use std::path::Component;
        let rel = if plugin.openclaw {
            ["index.ts", "index.js", "index.mjs"]
                .into_iter()
                .map(PathBuf::from)
                .find(|candidate| canonical_dir.join(candidate).is_file())
                .ok_or_else(|| PluginError::Error("OpenClaw entry not found".into()))?
        } else {
            let main = plugin.manifest["main"].as_str().unwrap_or("index.js");
            let p = PathBuf::from(main);
            if p.as_os_str().is_empty()
                || p.components().any(|c| !matches!(c, Component::Normal(_)))
            {
                return Err(PluginError::Error(
                    "Plugin entry must be a confined relative path".into(),
                ));
            }
            p
        };
        canonical_dir.join(rel)
    };

    if !resolved.is_absolute()
        || resolved == canonical_dir
        || !resolved.starts_with(&canonical_dir)
    {
        return Err(PluginError::Error(
            "Plugin entry path escapes plugin directory".into(),
        ));
    }

    #[cfg(unix)]
    let (dev, ino) = {
        use std::os::unix::fs::MetadataExt;
        let meta = entry
            .metadata()
            .map_err(|e| PluginError::Error(e.to_string()))?;
        (Some(meta.dev().to_string()), Some(meta.ino().to_string()))
    };
    #[cfg(not(unix))]
    let (dev, ino) = (None, None);

    Ok((resolved, dev, ino))
}

async fn read_bounded_line<R: AsyncBufRead + Unpin>(
    reader: &mut R,
    out: &mut Vec<u8>,
    limit: usize,
) -> std::io::Result<Option<bool>> {
    out.clear();
    let mut oversized = false;
    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            return if out.is_empty() && !oversized {
                Ok(None)
            } else {
                Ok(Some(!oversized))
            };
        }
        if let Some(pos) = available.iter().position(|&b| b == b'\n') {
            if !oversized {
                let slice = &available[..pos];
                if out.len() + slice.len() > limit {
                    oversized = true;
                    out.clear();
                } else {
                    out.extend_from_slice(slice);
                }
            }
            reader.consume(pos + 1);
            return Ok(Some(!oversized));
        }
        if !oversized {
            if out.len() + available.len() > limit {
                oversized = true;
                out.clear();
            } else {
                out.extend_from_slice(available);
            }
        }
        let len = available.len();
        reader.consume(len);
    }
}

#[derive(Clone)]
struct PluginToolHandle {
    worker: Option<Arc<PluginWorker>>,
}

struct PluginWorker {
    plugin_id: String,
    stdin: Arc<AsyncMutex<Option<ChildStdin>>>,
    child: AsyncMutex<Option<Child>>,
    pid: Option<u32>,
    pending: Arc<Mutex<HashMap<String, oneshot::Sender<Value>>>>,
    stderr_tail: Arc<Mutex<Vec<u8>>>,
    closed: ProcessCancellation,
    reaped: AtomicBool,
    reader_task: Mutex<Option<JoinHandle<()>>>,
    stderr_task: Mutex<Option<JoinHandle<()>>>,
}

impl Drop for PluginWorker {
    fn drop(&mut self) {
        self.closed.cancel();
        if let Ok(mut task) = self.reader_task.lock()
            && let Some(handle) = task.take()
        {
            handle.abort();
        }
        if let Ok(mut task) = self.stderr_task.lock()
            && let Some(handle) = task.take()
        {
            handle.abort();
        }
        if !self.reaped.load(Ordering::Acquire) {
            #[cfg(unix)]
            if let Some(pid) = self.pid {
                // SAFETY: pid was spawned in its own process group (`process_group(0)`),
                // and has not been reaped yet.
                unsafe {
                    libc::kill(-(pid as libc::pid_t), libc::SIGKILL);
                }
            }
        }
    }
}

impl PluginWorker {
    async fn start(
        plugin_id: &str,
        display_name: &str,
        plugin_dir: &Path,
        entry_path: &Path,
        expected_sha256: &str,
        expected_dev: Option<&str>,
        expected_ino: Option<&str>,
        config: &Value,
        gateway_version: &str,
        project_root: &str,
        ctx: Arc<dyn PluginContext>,
    ) -> PluginResult<(Option<Arc<Self>>, Vec<PluginToolDeclaration<PluginToolHandle>>)> {
        let node_bin = node_binary();
        let mut cmd = Command::new(&node_bin);
        cmd.args(["--input-type=module", "-e", PLUGIN_WORKER_SCRIPT])
            .current_dir(plugin_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        for secret_var in STRIPPED_PLUGIN_ENV_VARS {
            cmd.env_remove(secret_var);
        }
        #[cfg(unix)]
        cmd.process_group(0);

        let mut child = cmd
            .spawn()
            .map_err(|error| PluginError::Error(format!("Plugin runtime unavailable: {error}")))?;
        let pid = child.id();
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| PluginError::Error("Plugin stdin unavailable".into()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| PluginError::Error("Plugin stdout unavailable".into()))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| PluginError::Error("Plugin stderr unavailable".into()))?;

        let stdin_slot = Arc::new(AsyncMutex::new(Some(stdin)));
        let pending: Arc<Mutex<HashMap<String, oneshot::Sender<Value>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let stderr_tail = Arc::new(Mutex::new(Vec::<u8>::new()));
        let closed = ProcessCancellation::default();

        let stderr_buf = stderr_tail.clone();
        let stderr_task = tokio::spawn(async move {
            let mut reader = stderr;
            let mut chunk = [0u8; 4096];
            while let Ok(n) = reader.read(&mut chunk).await {
                if n == 0 {
                    break;
                }
                if let Ok(mut buf) = stderr_buf.lock() {
                    buf.extend_from_slice(&chunk[..n]);
                    if buf.len() > MAX_STDERR_BYTES {
                        let excess = buf.len() - MAX_STDERR_BYTES;
                        buf.drain(..excess);
                    }
                }
            }
        });

        let reader_pending = pending.clone();
        let reader_stdin = stdin_slot.clone();
        let reader_closed = closed.clone();
        let reader_ctx = ctx.clone();
        let reader_task = tokio::spawn(async move {
            let mut reader = BufReader::new(stdout);
            let mut line = Vec::new();
            loop {
                match read_bounded_line(&mut reader, &mut line, MAX_RPC_LINE_BYTES).await {
                    Ok(None) => break,
                    Ok(Some(false)) => {
                        // Oversized RPC frame from plugin; fail pending calls and terminate.
                        break;
                    }
                    Ok(Some(true)) => {
                        let text = String::from_utf8_lossy(&line);
                        let trimmed = text.trim_end_matches('\r');
                        let Some(json_str) = trimmed.strip_prefix(RPC_PREFIX) else {
                            continue;
                        };
                        let Ok(frame) = serde_json::from_str::<Value>(json_str) else {
                            continue;
                        };
                        let msg_type = frame["type"].as_str().unwrap_or_default();
                        if msg_type == "config_set" {
                            let req_id = frame["id"].as_str().unwrap_or_default().to_owned();
                            let map = frame
                                .get("config")
                                .and_then(Value::as_object)
                                .cloned();
                            let ctx = reader_ctx.clone();
                            let stdin = reader_stdin.clone();
                            tokio::spawn(async move {
                                let reply = match map {
                                    Some(cfg) => match ctx.set_config(cfg).await {
                                        Ok(()) => json!({
                                            "type": "config_set_result",
                                            "id": req_id,
                                            "ok": true,
                                        }),
                                        Err(error) => json!({
                                            "type": "config_set_result",
                                            "id": req_id,
                                            "ok": false,
                                            "error": format_plugin_error(&error),
                                        }),
                                    },
                                    None => json!({
                                        "type": "config_set_result",
                                        "id": req_id,
                                        "ok": false,
                                        "error": "Plugin config must be a JSON object",
                                    }),
                                };
                                let _ = write_frame(&stdin, &reply).await;
                            });
                            continue;
                        }
                        if let Some(id) = frame["id"].as_str()
                            && let Ok(mut map) = reader_pending.lock()
                            && let Some(tx) = map.remove(id)
                        {
                            let _ = tx.send(frame);
                        }
                    }
                    Err(_) => break,
                }
            }
            reader_closed.cancel();
            if let Ok(mut map) = reader_pending.lock() {
                for (_, tx) in map.drain() {
                    let _ = tx.send(json!({
                        "ok": false,
                        "error": "Plugin worker process exited unexpectedly",
                    }));
                }
            }
        });

        let worker = Arc::new(Self {
            plugin_id: plugin_id.to_owned(),
            stdin: stdin_slot,
            child: AsyncMutex::new(Some(child)),
            pid,
            pending,
            stderr_tail,
            closed,
            reaped: AtomicBool::new(false),
            reader_task: Mutex::new(Some(reader_task)),
            stderr_task: Mutex::new(Some(stderr_task)),
        });

        let init_id = "init".to_owned();
        let (tx, rx) = oneshot::channel();
        worker
            .pending
            .lock()
            .map_err(|_| PluginError::Error("Plugin worker lock poisoned".into()))?
            .insert(init_id.clone(), tx);

        let mut init_msg = json!({
            "type": "init",
            "id": init_id,
            "pluginId": plugin_id,
            "displayName": display_name,
            "entryPath": entry_path.to_string_lossy(),
            "expectedSha256": expected_sha256,
            "gatewayVersion": gateway_version,
            "projectRoot": project_root,
            "config": config,
        });
        if let Some(dev) = expected_dev {
            init_msg["expectedDev"] = json!(dev);
        }
        if let Some(ino) = expected_ino {
            init_msg["expectedIno"] = json!(ino);
        }

        if let Err(error) = write_frame(&worker.stdin, &init_msg).await {
            worker.terminate().await;
            return Err(PluginError::Error(format!(
                "Failed to initialize plugin worker: {error}"
            )));
        }

        let response = match tokio::time::timeout(setup_timeout(), rx).await {
            Ok(Ok(frame)) => frame,
            Ok(Err(_)) => {
                let stderr_msg = worker.stderr_summary();
                worker.terminate().await;
                return Err(PluginError::Error(if stderr_msg.is_empty() {
                    "Plugin worker exited during setup".into()
                } else {
                    stderr_msg
                }));
            }
            Err(_) => {
                worker.terminate().await;
                return Err(PluginError::Error("Plugin setup timed out".into()));
            }
        };

        if response["ok"] != Value::Bool(true) {
            let err_msg = response["error"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| {
                    let s = worker.stderr_summary();
                    if s.is_empty() {
                        "Plugin setup failed".into()
                    } else {
                        s
                    }
                });
            worker.terminate().await;
            return Err(PluginError::Error(err_msg));
        }

        let keep_alive = response["keepAlive"].as_bool().unwrap_or(false);
        let raw_tools = response
            .get("tools")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        let worker_for_tools = keep_alive.then(|| worker.clone());
        let mut declarations = Vec::with_capacity(raw_tools.len());
        for raw in raw_tools {
            match parse_tool_declaration(&raw, worker_for_tools.clone()) {
                Ok(decl) => declarations.push(decl),
                Err(error) => {
                    worker.terminate().await;
                    return Err(error);
                }
            }
        }

        if !keep_alive {
            // Empty/stateless plugin (no tools and no dispose hook): reap immediately.
            worker.reap_exiting().await;
            Ok((None, declarations))
        } else {
            Ok((Some(worker), declarations))
        }
    }

    fn stderr_summary(&self) -> String {
        self.stderr_tail
            .lock()
            .ok()
            .map(|buf| String::from_utf8_lossy(&buf).trim().to_owned())
            .unwrap_or_default()
    }

    fn is_alive(&self) -> bool {
        !self.closed.is_cancelled() && !self.reaped.load(Ordering::Acquire)
    }

    async fn notify_config_updated(&self, config: &Value) {
        if !self.is_alive() {
            return;
        }
        let _ = write_frame(
            &self.stdin,
            &json!({
                "type": "config_updated",
                "config": config,
            }),
        )
        .await;
    }

    async fn call(&self, tool: &str, input: Value, ctx: &ToolExecutionContext) -> Value {
        if !self.is_alive() {
            return json!({
                "ok": false,
                "message": format!("Plugin '{}' worker is not running. Re-enable the plugin to restart it.", self.plugin_id),
            });
        }
        let call_id = uuid::Uuid::new_v4().to_string();
        let (tx, rx) = oneshot::channel();
        {
            let Ok(mut pending) = self.pending.lock() else {
                return json!({"ok": false, "message": "Plugin worker unavailable"});
            };
            if !self.is_alive() {
                return json!({
                    "ok": false,
                    "message": format!("Plugin '{}' worker is not running.", self.plugin_id),
                });
            }
            pending.insert(call_id.clone(), tx);
        }

        let runtime_mode = match ctx.runtime_mode {
            crate::security::consent_executor::RuntimeMode::Supervised => "supervised",
            crate::security::consent_executor::RuntimeMode::Guarded => "guarded",
            crate::security::consent_executor::RuntimeMode::FullAccess => "full-access",
        };
        let req = json!({
            "type": "call",
            "id": call_id,
            "tool": tool,
            "input": input,
            "context": {
                "userId": ctx.user_id,
                "sessionId": ctx.session_id,
                "actionId": ctx.action_id,
                "projectRoot": ctx.project_root.to_string_lossy(),
                "runtimeMode": runtime_mode,
            },
        });
        if write_frame(&self.stdin, &req).await.is_err() {
            if let Ok(mut pending) = self.pending.lock() {
                pending.remove(&call_id);
            }
            return json!({
                "ok": false,
                "message": format!("Failed to reach plugin '{}' worker.", self.plugin_id),
            });
        }

        let timeout = call_timeout();
        let outcome = tokio::select! {
            biased;
            _ = ctx.cancellation.wait_cancelled() => {
                let _ = write_frame(&self.stdin, &json!({"type": "cancel", "id": call_id})).await;
                if let Ok(mut pending) = self.pending.lock() {
                    pending.remove(&call_id);
                }
                return json!({"ok": false, "message": "Plugin tool call cancelled"});
            }
            res = tokio::time::timeout(timeout, rx) => res,
        };

        match outcome {
            Ok(Ok(frame)) => {
                if frame["ok"] == Value::Bool(true) {
                    let result = frame.get("result").cloned().unwrap_or_else(|| json!({"ok": true, "message": "ok"}));
                    normalize_call_result(result)
                } else {
                    let message = frame["error"]
                        .as_str()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or("Plugin tool execution failed");
                    json!({"ok": false, "message": message})
                }
            }
            Ok(Err(_)) => json!({
                "ok": false,
                "message": format!("Plugin '{}' worker exited while running '{tool}'.", self.plugin_id),
            }),
            Err(_) => {
                let _ = write_frame(&self.stdin, &json!({"type": "cancel", "id": call_id})).await;
                if let Ok(mut pending) = self.pending.lock() {
                    pending.remove(&call_id);
                }
                json!({
                    "ok": false,
                    "message": format!("Plugin tool '{tool}' timed out"),
                })
            }
        }
    }

    async fn dispose(&self) -> PluginResult<()> {
        self.closed.cancel();
        let dispose_id = format!("dispose-{}", uuid::Uuid::new_v4());
        let (tx, rx) = oneshot::channel();
        if let Ok(mut pending) = self.pending.lock() {
            pending.insert(dispose_id.clone(), tx);
        }
        let sent = write_frame(
            &self.stdin,
            &json!({"type": "dispose", "id": dispose_id}),
        )
        .await
        .is_ok();
        if sent {
            let _ = tokio::time::timeout(DISPOSE_RPC_TIMEOUT, rx).await;
        }
        if let Ok(mut pending) = self.pending.lock() {
            pending.remove(&dispose_id);
        }
        self.terminate().await;
        Ok(())
    }

    async fn reap_exiting(&self) {
        self.closed.cancel();
        let _ = self.stdin.lock().await.take();
        if let Some(mut child) = self.child.lock().await.take() {
            if tokio::time::timeout(Duration::from_millis(500), child.wait())
                .await
                .is_err()
            {
                self.kill_process_group();
                let _ = child.kill().await;
                let _ = child.wait().await;
            }
            self.reaped.store(true, Ordering::Release);
        }
        self.abort_tasks();
    }

    async fn terminate(&self) {
        self.closed.cancel();
        let _ = self.stdin.lock().await.take();
        if let Some(mut child) = self.child.lock().await.take() {
            if tokio::time::timeout(Duration::from_millis(400), child.wait())
                .await
                .is_err()
            {
                self.kill_process_group();
                let _ = child.kill().await;
                let _ = child.wait().await;
            }
            self.reaped.store(true, Ordering::Release);
        }
        self.abort_tasks();
        if let Ok(mut pending) = self.pending.lock() {
            pending.clear();
        }
    }

    fn kill_process_group(&self) {
        #[cfg(unix)]
        if let Some(pid) = self.pid {
            // SAFETY: child was placed in its own process group (`process_group(0)`).
            unsafe {
                libc::kill(-(pid as libc::pid_t), libc::SIGKILL);
            }
        }
    }

    fn abort_tasks(&self) {
        if let Ok(mut task) = self.reader_task.lock()
            && let Some(handle) = task.take()
        {
            handle.abort();
        }
        if let Ok(mut task) = self.stderr_task.lock()
            && let Some(handle) = task.take()
        {
            handle.abort();
        }
    }
}

async fn write_frame(stdin: &AsyncMutex<Option<ChildStdin>>, payload: &Value) -> std::io::Result<()> {
    let mut encoded = serde_json::to_vec(payload)
        .map_err(|error| std::io::Error::other(error.to_string()))?;
    encoded.push(b'\n');
    let mut guard = stdin.lock().await;
    let Some(stream) = guard.as_mut() else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::BrokenPipe,
            "plugin stdin closed",
        ));
    };
    stream.write_all(&encoded).await?;
    stream.flush().await
}

fn normalize_call_result(raw: Value) -> Value {
    let ok = raw["ok"].as_bool().unwrap_or(false);
    let message = raw["message"]
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| {
            if ok {
                "ok".into()
            } else {
                "Plugin tool failed".into()
            }
        });
    let mut out = json!({
        "ok": ok,
        "message": message,
    });
    if let Some(data) = raw.get("data")
        && !data.is_null()
    {
        out["data"] = data.clone();
    }
    out
}

fn parse_tool_category(raw: Option<&str>) -> ToolCategory {
    match raw {
        Some("terminal") => ToolCategory::Terminal,
        Some("filesystem") => ToolCategory::Filesystem,
        Some("os") => ToolCategory::Os,
        Some("surfaces") => ToolCategory::Surfaces,
        Some("scheduler") => ToolCategory::Scheduler,
        Some("gateway") => ToolCategory::Gateway,
        Some("screen") => ToolCategory::Screen,
        Some("browser") => ToolCategory::Browser,
        Some("web") => ToolCategory::Web,
        Some("memory") => ToolCategory::Memory,
        Some("voice") => ToolCategory::Voice,
        Some("agent") => ToolCategory::Agent,
        Some("network") => ToolCategory::Network,
        Some("channels") => ToolCategory::Channels,
        Some("meta") => ToolCategory::Meta,
        _ => ToolCategory::External,
    }
}

fn parse_tool_risk(raw: Option<&str>) -> Risk {
    match raw {
        Some("low") => Risk::Low,
        Some("medium") => Risk::Medium,
        _ => Risk::High,
    }
}

fn parse_consent_level(raw: Option<&str>) -> ConsentLevel {
    match raw {
        // External plugin tools never silently bypass consent in supervised mode;
        // an explicit `none` is upgraded to `once` (matching read-only bridges).
        Some("none" | "once") => ConsentLevel::Once,
        Some("always") => ConsentLevel::Always,
        _ => ConsentLevel::Dangerous,
    }
}

fn parse_tool_declaration(
    raw: &Value,
    worker: Option<Arc<PluginWorker>>,
) -> PluginResult<PluginToolDeclaration<PluginToolHandle>> {
    let name = raw["name"]
        .as_str()
        .map(str::trim)
        .unwrap_or_default()
        .to_owned();
    if !valid_tool_name(&name) {
        return Err(PluginError::Error(format!(
            "Invalid plugin tool name '{name}'"
        )));
    }
    let description = raw["description"].as_str().unwrap_or_default().to_owned();
    if description.len() > MAX_DESCRIPTION_BYTES {
        return Err(PluginError::Error(format!(
            "Plugin tool '{name}' description exceeds byte limit"
        )));
    }
    let mut parameters = raw
        .get("parameters")
        .filter(|v| v.is_object())
        .cloned()
        .unwrap_or_else(|| json!({"type": "object", "properties": {}}));
    if parameters.get("type").and_then(Value::as_str) != Some("object") {
        parameters["type"] = json!("object");
    }
    if !parameters.get("properties").is_some_and(Value::is_object) {
        parameters["properties"] = json!({});
    }
    if parameters.to_string().len() > MAX_SCHEMA_BYTES {
        return Err(PluginError::Error(format!(
            "Plugin tool '{name}' parameter schema exceeds byte limit"
        )));
    }

    let mut extra = Map::new();
    if let Some(display_name) = raw.get("displayName").and_then(Value::as_str)
        && !display_name.trim().is_empty()
        && display_name.len() <= 256
    {
        extra.insert("displayName".into(), json!(display_name.trim()));
    }
    if let Some(discovery) = raw.get("discovery").filter(|v| v.is_object()) {
        if discovery.to_string().len() > MAX_DISCOVERY_BYTES {
            return Err(PluginError::Error(format!(
                "Plugin tool '{name}' discovery metadata exceeds byte limit"
            )));
        }
        extra.insert("discovery".into(), discovery.clone());
    }

    let has_execute = raw["hasExecute"].as_bool().unwrap_or(false);
    Ok(PluginToolDeclaration {
        name,
        description,
        parameters,
        // Never allow plugins to claim Core tier (which would hide them from
        // user tool-disable toggles and alter LLM core tool admission).
        tier: ToolTier::External,
        category: parse_tool_category(raw["category"].as_str()),
        risk: parse_tool_risk(raw["risk"].as_str()),
        default_consent_level: parse_consent_level(raw["defaultConsentLevel"].as_str()),
        extra,
        execute: PluginToolHandle {
            worker: has_execute.then_some(worker).flatten(),
        },
    })
}

fn format_plugin_error(error: &PluginError) -> String {
    match error {
        PluginError::Error(message) => message.clone(),
        PluginError::Thrown(_) => "Plugin threw a non-string value".into(),
    }
}

fn map_plugin_error(error: PluginError) -> RoutePluginError {
    match error {
        PluginError::Error(message) => RoutePluginError::Message(message),
        PluginError::Thrown(value) => RoutePluginError::Thrown(value),
    }
}

struct RegisteredPluginTool {
    plugin_id: String,
    name: String,
    definition: Value,
    risk: Risk,
    consent_level: ConsentLevel,
    worker: Option<Arc<PluginWorker>>,
}

struct NativePluginHost {
    registered: Mutex<HashSet<String>>,
    tools_by_name: Mutex<HashMap<String, String>>,
    tools_by_alias: Mutex<HashMap<String, String>>,
    published: RwLock<BTreeMap<String, Vec<RegisteredPluginTool>>>,
    workers: Mutex<HashMap<String, Arc<PluginWorker>>>,
}

impl NativePluginHost {
    fn new() -> Self {
        Self {
            registered: Mutex::new(HashSet::new()),
            tools_by_name: Mutex::new(HashMap::new()),
            tools_by_alias: Mutex::new(HashMap::new()),
            published: RwLock::new(BTreeMap::new()),
            workers: Mutex::new(HashMap::new()),
        }
    }

    fn has_tools(&self) -> bool {
        self.published
            .read()
            .is_ok_and(|map| map.values().any(|tools| !tools.is_empty()))
    }

    fn snapshot_tools(&self, hub: &PluginHub) -> Vec<BoundPluginTool> {
        let Ok(published) = self.published.read() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for tools in published.values() {
            for tool in tools {
                let Some(worker) = tool.worker.as_ref() else {
                    continue;
                };
                if !worker.is_alive() {
                    continue;
                }
                out.push(BoundPluginTool {
                    hub: hub.clone(),
                    plugin_id: tool.plugin_id.clone(),
                    name: tool.name.clone(),
                    definition: tool.definition.clone(),
                    risk: tool.risk,
                    consent_level: tool.consent_level,
                    worker: worker.clone(),
                });
            }
        }
        out
    }

    fn is_current_worker(&self, plugin_id: &str, worker: &Arc<PluginWorker>) -> bool {
        self.workers
            .lock()
            .is_ok_and(|map| map.get(plugin_id).is_some_and(|w| Arc::ptr_eq(w, worker)))
    }

    fn clear_published(&self) {
        if let Ok(mut published) = self.published.write() {
            published.clear();
        }
    }

    fn worker_for(&self, plugin_id: &str) -> Option<Arc<PluginWorker>> {
        self.workers
            .lock()
            .ok()
            .and_then(|map| map.get(plugin_id).cloned())
    }
}

impl PluginHost<(), PluginToolHandle> for NativePluginHost {
    fn authorize<'a>(
        &'a self,
        plugin: &'a DiscoveredPlugin,
        _entry: &'a File,
        op: &'a Operation,
    ) -> BoxFuture<'a, PluginResult<()>> {
        Box::pin(async move {
            op.check()?;
            if plugin.id().trim().is_empty() {
                return Err(PluginError::Error("Plugin id must be non-empty".into()));
            }
            Ok(())
        })
    }

    fn load<'a>(
        &'a self,
        plugin: &'a DiscoveredPlugin,
        mut entry: File,
        op: &'a Operation,
    ) -> BoxFuture<'a, PluginResult<PluginModule<(), PluginToolHandle>>> {
        Box::pin(async move {
            op.check()?;
            let mut bytes = Vec::new();
            entry
                .by_ref()
                .take((MAX_ENTRY_BYTES as u64) + 1)
                .read_to_end(&mut bytes)
                .map_err(|error| PluginError::Error(error.to_string()))?;
            if bytes.len() > MAX_ENTRY_BYTES {
                return Err(PluginError::Error(
                    "Plugin entry byte limit exceeded".into(),
                ));
            }
            op.check()?;

            let id = plugin.id().to_owned();
            let display_name = plugin.manifest["displayName"]
                .as_str()
                .unwrap_or(&id)
                .to_owned();

            // Static JSON-object fixture compatibility without spawning Node.
            if let Ok(json_manifest) = serde_json::from_slice::<Value>(&bytes)
                && let Some(obj) = json_manifest.as_object()
            {
                let static_tools = obj
                    .get("tools")
                    .and_then(Value::as_array)
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(|item| {
                                let name = item
                                    .as_str()
                                    .or_else(|| item.get("name").and_then(Value::as_str))
                                    .map(str::trim)
                                    .filter(|n| !n.is_empty())?;
                                Some(PluginToolDeclaration {
                                    name: name.to_owned(),
                                    description: item
                                        .get("description")
                                        .and_then(Value::as_str)
                                        .unwrap_or_default()
                                        .to_owned(),
                                    parameters: json!({"type": "object", "properties": {}}),
                                    tier: ToolTier::External,
                                    category: ToolCategory::External,
                                    risk: Risk::High,
                                    default_consent_level: ConsentLevel::Dangerous,
                                    extra: Map::new(),
                                    execute: PluginToolHandle { worker: None },
                                })
                            })
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                return Ok(define_plugin(PluginEntry {
                    id,
                    display_name,
                    setup: Arc::new(move |_| {
                        let tools = static_tools.clone();
                        Box::pin(async move {
                            Ok(Some(PluginContribution {
                                tools: (!tools.is_empty()).then_some(tools),
                                channels: None,
                                permissions: None,
                                settings_schema: None,
                            }))
                        })
                    }),
                    dispose: None,
                }));
            }

            let (entry_path, expected_dev, expected_ino) =
                resolve_confined_entry_path(plugin, &entry)?;
            let expected_sha256 = hex::encode(Sha256::digest(&bytes));
            let plugin_dir = plugin
                .directory
                .canonicalize()
                .map_err(|e| PluginError::Error(e.to_string()))?;

            let setup_id = id.clone();
            let setup_name = display_name.clone();
            let worker_slot: Arc<AsyncMutex<Option<Arc<PluginWorker>>>> =
                Arc::new(AsyncMutex::new(None));
            let dispose_slot = worker_slot.clone();

            Ok(define_plugin(PluginEntry {
                id,
                display_name,
                setup: Arc::new(move |ctx| {
                    let setup_id = setup_id.clone();
                    let setup_name = setup_name.clone();
                    let plugin_dir = plugin_dir.clone();
                    let entry_path = entry_path.clone();
                    let expected_sha256 = expected_sha256.clone();
                    let expected_dev = expected_dev.clone();
                    let expected_ino = expected_ino.clone();
                    let worker_slot = worker_slot.clone();
                    Box::pin(async move {
                        let config = ctx.get_config().unwrap_or(Value::Null);
                        let gateway_version = ctx.gateway_version().to_owned();
                        let project_root = ctx.project_root().to_owned();
                        let (worker, tools) = PluginWorker::start(
                            &setup_id,
                            &setup_name,
                            &plugin_dir,
                            &entry_path,
                            &expected_sha256,
                            expected_dev.as_deref(),
                            expected_ino.as_deref(),
                            &config,
                            &gateway_version,
                            &project_root,
                            ctx,
                        )
                        .await?;
                        if let Some(worker) = worker {
                            *worker_slot.lock().await = Some(worker);
                        }
                        Ok(Some(PluginContribution {
                            tools: (!tools.is_empty()).then_some(tools),
                            channels: None,
                            permissions: None,
                            settings_schema: None,
                        }))
                    })
                }),
                dispose: Some(Arc::new(move || {
                    let dispose_slot = dispose_slot.clone();
                    Box::pin(async move {
                        if let Some(worker) = dispose_slot.lock().await.take() {
                            worker.dispose().await?;
                        }
                        Ok(())
                    })
                })),
            }))
        })
    }

    fn register(
        &self,
        plugin: &PluginDescriptor,
        contribution: &PluginContribution<(), PluginToolHandle>,
    ) -> PluginResult<()> {
        let mut reg = self
            .registered
            .lock()
            .map_err(|_| PluginError::Error("Plugin registry lock poisoned".into()))?;
        let mut by_name = self
            .tools_by_name
            .lock()
            .map_err(|_| PluginError::Error("Plugin tool registry lock poisoned".into()))?;
        let mut by_alias = self
            .tools_by_alias
            .lock()
            .map_err(|_| PluginError::Error("Plugin alias registry lock poisoned".into()))?;
        if reg.contains(&plugin.id) {
            return Err(PluginError::Error(format!(
                "Plugin '{}' is already registered",
                plugin.id
            )));
        }

        let reserved = reserved_tool_aliases();
        let mut local_names = HashSet::new();
        let mut local_aliases = HashSet::new();
        let mut staged = Vec::new();
        let mut plugin_worker: Option<Arc<PluginWorker>> = None;

        for tool in contribution.tools.iter().flatten() {
            if !valid_tool_name(&tool.name) {
                return Err(PluginError::Error(format!(
                    "Invalid plugin tool name '{}'",
                    tool.name
                )));
            }
            if tool.name.starts_with("mcp.") || tool.name.starts_with("utcp.") {
                return Err(PluginError::Error(format!(
                    "Plugin tool '{}' uses a reserved namespace",
                    tool.name
                )));
            }
            let alias = tool_alias(&tool.name);
            if reserved.contains(&alias) {
                return Err(PluginError::Error(format!(
                    "Plugin tool '{}' collides with a built-in gateway tool",
                    tool.name
                )));
            }
            if !local_names.insert(tool.name.clone()) || !local_aliases.insert(alias.clone()) {
                return Err(PluginError::Error(format!(
                    "Plugin '{}' declared duplicate or ambiguous tool '{}'",
                    plugin.id, tool.name
                )));
            }
            if let Some(existing_owner) = by_name.get(&tool.name) {
                return Err(PluginError::Error(format!(
                    "Plugin tool '{}' collides with plugin '{}'",
                    tool.name, existing_owner
                )));
            }
            if let Some(existing_owner) = by_alias.get(&alias) {
                return Err(PluginError::Error(format!(
                    "Plugin tool '{}' alias collides with plugin '{}'",
                    tool.name, existing_owner
                )));
            }

            let built = to_plugin_tool_definition(plugin, tool);
            let definition = normalize_tool_definition(&Value::Object(built.metadata));
            if plugin_worker.is_none()
                && let Some(worker) = &tool.execute.worker
            {
                plugin_worker = Some(worker.clone());
            }
            staged.push(RegisteredPluginTool {
                plugin_id: plugin.id.clone(),
                name: tool.name.clone(),
                definition,
                risk: tool.risk,
                consent_level: tool.default_consent_level,
                worker: tool.execute.worker.clone(),
            });
        }

        // All validation passed; commit atomically.
        reg.insert(plugin.id.clone());
        for tool in &staged {
            by_name.insert(tool.name.clone(), plugin.id.clone());
            by_alias.insert(tool_alias(&tool.name), plugin.id.clone());
        }
        if let Some(worker) = plugin_worker
            && let Ok(mut workers) = self.workers.lock()
        {
            workers.insert(plugin.id.clone(), worker);
        }
        let mut published = self
            .published
            .write()
            .map_err(|_| PluginError::Error("Plugin publication lock poisoned".into()))?;
        published.insert(plugin.id.clone(), staged);
        Ok(())
    }

    fn unregister<'a>(&'a self, id: &'a str) -> BoxFuture<'a, PluginResult<()>> {
        Box::pin(async move {
            // Revoke published tools and active worker binding before dispose runs.
            if let Ok(mut published) = self.published.write() {
                published.remove(id);
            }
            if let Ok(mut workers) = self.workers.lock() {
                workers.remove(id);
            }
            if let Ok(mut reg) = self.registered.lock() {
                reg.remove(id);
            }
            if let Ok(mut by_name) = self.tools_by_name.lock() {
                by_name.retain(|_, owner| owner != id);
            }
            if let Ok(mut by_alias) = self.tools_by_alias.lock() {
                by_alias.retain(|_, owner| owner != id);
            }
            Ok(())
        })
    }
}

fn plugin_scan_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    let state_dir = std::env::var("JAIT_STATE_DIR")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            std::env::var("HOME")
                .ok()
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .map(|home| PathBuf::from(home).join(".jait"))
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
            let path = PathBuf::from(trimmed);
            if path.is_absolute() && !roots.contains(&path) {
                roots.push(path);
            }
        }
    }
    roots
}

#[derive(Clone)]
pub(crate) struct BoundPluginTool {
    hub: PluginHub,
    pub plugin_id: String,
    pub name: String,
    pub definition: Value,
    pub risk: Risk,
    pub consent_level: ConsentLevel,
    worker: Arc<PluginWorker>,
}

impl BoundPluginTool {
    async fn authorized(&self, ctx: &ToolExecutionContext) -> bool {
        if !matches!(
            ctx.origin,
            ExecutionOrigin::Agent | ExecutionOrigin::Mcp | ExecutionOrigin::User
        ) || ctx.cancellation.is_cancelled()
            || self.hub.0.closed.is_cancelled()
            || !self.worker.is_alive()
            || !self.hub.0.host.is_current_worker(&self.plugin_id, &self.worker)
        {
            return false;
        }
        let owner = ctx.user_id.clone();
        let tool_name = self.name.clone();
        let allowed = self
            .hub
            .0
            .auth
            .with_database(move |db| {
                let users = UserService::new(db);
                if !users.is_owner(&owner)? {
                    return Ok(false);
                }
                let disabled = users
                    .get_settings(&owner)?
                    .disabled_tools
                    .into_iter()
                    .collect();
                Ok(!crate::tools::tool_names::is_tool_disabled(
                    &tool_name, &disabled,
                ))
            })
            .await
            .unwrap_or(false);
        if !allowed
            || super::chat_tools::session_effect_authority(
                self.hub.0.auth.clone(),
                self.hub.0.project_root.clone(),
            )(ctx)
            .await
            .is_err()
        {
            return false;
        }
        !self.hub.0.closed.is_cancelled()
            && self.worker.is_alive()
            && self.hub.0.host.is_current_worker(&self.plugin_id, &self.worker)
    }

    pub(crate) async fn execute(&self, input: Value, ctx: &ToolExecutionContext) -> Value {
        if !self.authorized(ctx).await {
            return json!({
                "ok": false,
                "message": "Plugin tool is unavailable or not authorized for this session.",
            });
        }
        let result = self.worker.call(&self.name, input, ctx).await;
        if !self.authorized(ctx).await {
            return json!({
                "ok": false,
                "message": "Plugin tool authorization changed during execution.",
            });
        }
        result
    }
}

#[derive(Clone)]
pub(crate) struct PluginHub(Arc<PluginHubInner>);

struct PluginHubInner {
    auth: AuthState,
    project_root: PathBuf,
    store: PluginStore,
    host: Arc<NativePluginHost>,
    manager: Arc<AsyncMutex<PluginManager<(), PluginToolHandle>>>,
    lane: Arc<BlockingLane>,
    closed: ProcessCancellation,
}

impl PluginHub {
    pub(crate) fn new(auth: AuthState, project_root: PathBuf) -> Self {
        let store = PluginStore {
            database: auth.worker(),
        };
        let host = Arc::new(NativePluginHost::new());
        let manager = Arc::new(AsyncMutex::new(PluginManager::new(
            store.clone(),
            host.clone(),
            Arc::new(TracingPluginLog),
            env!("CARGO_PKG_VERSION").to_owned(),
            project_root.to_string_lossy().into_owned(),
            Limits::default(),
        )));
        let lane = Arc::new(BlockingLane::new(
            NonZeroU16::new(2).expect("non-zero plugin blocking lane"),
        ));
        Self(Arc::new(PluginHubInner {
            auth,
            project_root,
            store,
            host,
            manager,
            lane,
            closed: ProcessCancellation::default(),
        }))
    }

    pub(crate) fn has_tools(&self) -> bool {
        !self.0.closed.is_cancelled() && self.0.host.has_tools()
    }

    async fn is_owner(&self, user_id: &str) -> bool {
        if self.0.closed.is_cancelled() || user_id.is_empty() {
            return false;
        }
        let user = user_id.to_owned();
        self.0
            .auth
            .with_read_database(move |db| Ok(UserService::new(db).is_owner(&user)?))
            .await
            .unwrap_or(false)
    }

    pub(crate) async fn tools(&self, user_id: &str) -> Vec<BoundPluginTool> {
        if !self.has_tools() || !self.is_owner(user_id).await {
            return Vec::new();
        }
        self.0.host.snapshot_tools(self)
    }

    pub(crate) async fn shutdown(&self) {
        self.0.closed.cancel();
        self.0.host.clear_published();
        let mut guard = self.0.manager.lock().await;
        let _ = guard.dispose_all().await;
    }

    pub(crate) fn port(&self) -> PluginManagerPort {
        let hub = self.clone();
        Arc::new(move |operation| {
            let hub = hub.clone();
            Box::pin(async move { hub.apply(operation).await })
        })
    }

    async fn apply(&self, operation: PluginOperation) -> Result<Value, RoutePluginError> {
        match operation {
            PluginOperation::List => {
                let list = self.0.store.list().await.map_err(map_plugin_error)?;
                serde_json::to_value(list)
                    .map_err(|error| RoutePluginError::Message(error.to_string()))
            }
            PluginOperation::Get(id) => match self.0.store.get(&id).await.map_err(map_plugin_error)? {
                Some(plugin) => serde_json::to_value(plugin)
                    .map_err(|error| RoutePluginError::Message(error.to_string())),
                None => Ok(Value::Null),
            },
            PluginOperation::SyncAndLoad => {
                let op = Operation::new(Duration::from_secs(60));
                let roots = plugin_scan_roots();
                let discovered = discover_admitted(&self.0.lane, roots, Limits::default(), &op)
                    .await
                    .map_err(map_plugin_error)?;
                let mut guard = self.0.manager.lock().await;
                guard
                    .sync_and_load(discovered, &op)
                    .await
                    .map_err(map_plugin_error)?;
                Ok(Value::Null)
            }
            PluginOperation::Enable(id) => {
                let op = Operation::new(Duration::from_secs(30));
                let roots = plugin_scan_roots();
                let discovered = discover_admitted(&self.0.lane, roots, Limits::default(), &op)
                    .await
                    .map_err(map_plugin_error)?;
                let mut guard = self.0.manager.lock().await;
                guard
                    .sync_and_load(discovered, &op)
                    .await
                    .map_err(map_plugin_error)?;
                let enabled = guard.enable(&id, &op).await.map_err(map_plugin_error)?;
                serde_json::to_value(enabled)
                    .map_err(|error| RoutePluginError::Message(error.to_string()))
            }
            PluginOperation::Disable(id) => {
                let mut guard = self.0.manager.lock().await;
                let disabled = guard.disable(&id).await.map_err(map_plugin_error)?;
                serde_json::to_value(disabled)
                    .map_err(|error| RoutePluginError::Message(error.to_string()))
            }
            PluginOperation::Uninstall(id) => {
                let mut guard = self.0.manager.lock().await;
                guard.uninstall(&id).await.map_err(map_plugin_error)?;
                Ok(Value::Null)
            }
            PluginOperation::GetConfig(id) => {
                let config = self
                    .0
                    .store
                    .get(&id)
                    .await
                    .map_err(map_plugin_error)?
                    .map(|plugin| Value::Object(plugin.config))
                    .unwrap_or_else(|| json!({}));
                Ok(config)
            }
            PluginOperation::SetConfig(id, raw_config) => {
                let mut config = Map::new();
                for (key, raw) in raw_config {
                    let parsed: Value = serde_json::from_str(raw.get())
                        .map_err(|error| RoutePluginError::Message(error.to_string()))?;
                    config.insert(key, parsed);
                }
                let updated_value = Value::Object(config.clone());
                let guard = self.0.manager.lock().await;
                guard
                    .set_config(&id, config)
                    .await
                    .map_err(map_plugin_error)?;
                drop(guard);
                if let Some(worker) = self.0.host.worker_for(&id) {
                    worker.notify_config_updated(&updated_value).await;
                }
                Ok(Value::Null)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_tool_declaration_enforces_external_tier_and_safe_defaults() {
        let parsed = parse_tool_declaration(
            &json!({
                "name": "financetracker.get.overview",
                "description": "Overview",
                "parameters": { "type": "object" },
                "tier": "core",
                "category": "external",
                "risk": "low",
                "defaultConsentLevel": "none",
                "discovery": {
                    "aliases": ["budget", "net worth"],
                    "capabilities": ["account balance"]
                },
                "hasExecute": true
            }),
            None,
        )
        .expect("valid declaration");
        assert_eq!(parsed.tier, ToolTier::External);
        assert_eq!(parsed.risk, Risk::Low);
        assert_eq!(parsed.default_consent_level, ConsentLevel::Once);
        assert_eq!(parsed.parameters["properties"], json!({}));
        assert_eq!(
            parsed.extra["discovery"]["aliases"],
            json!(["budget", "net worth"])
        );

        let defaulted = parse_tool_declaration(&json!({ "name": "acme.op" }), None).unwrap();
        assert_eq!(defaulted.risk, Risk::High);
        assert_eq!(defaulted.default_consent_level, ConsentLevel::Dangerous);

        assert!(parse_tool_declaration(&json!({ "name": "" }), None).is_err());
        assert!(parse_tool_declaration(&json!({ "name": "bad name" }), None).is_err());
        assert!(parse_tool_declaration(&json!({ "name": "..escape" }), None).is_err());
    }

    #[test]
    fn host_register_rejects_reserved_builtin_and_alias_collisions_atomically() {
        let host = NativePluginHost::new();
        let decl = |name: &str| PluginToolDeclaration {
            name: name.into(),
            description: "desc".into(),
            parameters: json!({ "type": "object", "properties": {} }),
            tier: ToolTier::External,
            category: ToolCategory::External,
            risk: Risk::Low,
            default_consent_level: ConsentLevel::Once,
            extra: Map::new(),
            execute: PluginToolHandle { worker: None },
        };
        let contrib = |names: &[&str]| PluginContribution {
            tools: Some(names.iter().map(|n| decl(n)).collect()),
            channels: None,
            permissions: None,
            settings_schema: None,
        };
        let desc = |id: &str| PluginDescriptor {
            id: id.into(),
            display_name: id.into(),
        };

        // Reserved namespace rejected atomically (good tool in same plugin is not published).
        assert!(
            host.register(&desc("p1"), &contrib(&["acme.ok", "mcp.fake"]))
                .is_err()
        );
        assert!(
            host.register(&desc("p1"), &contrib(&["acme.ok", "utcp.fake"]))
                .is_err()
        );
        // Built-in name and normalized alias rejected.
        assert!(
            host.register(&desc("p1"), &contrib(&["acme.ok", "file.read"]))
                .is_err()
        );
        assert!(
            host.register(&desc("p1"), &contrib(&["acme.ok", "terminal_run"]))
                .is_err()
        );
        // Internal alias ambiguity rejected.
        assert!(
            host.register(&desc("p1"), &contrib(&["acme.get_item", "acme.get.item"]))
                .is_err()
        );
        assert!(!host.has_tools());

        // Clean plugin registers.
        assert!(host.register(&desc("p1"), &contrib(&["acme.ok"])).is_ok());
        assert!(host.has_tools());

        // Second plugin colliding by exact name or alias fails without disturbing p1.
        assert!(host.register(&desc("p2"), &contrib(&["acme.ok"])).is_err());
        assert!(host.register(&desc("p2"), &contrib(&["acme_ok"])).is_err());
        assert!(host.register(&desc("p2"), &contrib(&["acme.other"])).is_ok());
    }

    #[tokio::test]
    async fn read_bounded_line_enforces_limit_and_handles_eof() {
        let input = b"short\n0123456789abcdef\ntail";
        let mut reader = BufReader::new(&input[..]);
        let mut buf = Vec::new();
        assert_eq!(read_bounded_line(&mut reader, &mut buf, 10).await.unwrap(), Some(true));
        assert_eq!(buf, b"short");
        assert_eq!(read_bounded_line(&mut reader, &mut buf, 10).await.unwrap(), Some(false));
        assert!(buf.is_empty());
        assert_eq!(read_bounded_line(&mut reader, &mut buf, 10).await.unwrap(), Some(true));
        assert_eq!(buf, b"tail");
        assert_eq!(read_bounded_line(&mut reader, &mut buf, 10).await.unwrap(), None);
    }

    struct DummyContext;
    impl PluginContext for DummyContext {
        fn gateway_version(&self) -> &str { "0.1.0" }
        fn project_root(&self) -> &str { "/tmp" }
        fn get_config(&self) -> PluginResult<Value> { Ok(json!({})) }
        fn set_config(&self, _: Map<String, Value>) -> BoxFuture<'_, PluginResult<()>> {
            Box::pin(async { Ok(()) })
        }
        fn log(&self) -> &dyn PluginLog { &TracingPluginLog }
    }

    #[tokio::test]
    async fn worker_rejects_mismatched_sha256_and_supports_call_cancellation() {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/disposable")
            .join(format!("plugin-worker-unit-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let dir = dir.canonicalize().unwrap();
        let entry = dir.join("index.mjs");
        let code = br#"
import { writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
const ABORT_FILE = fileURLToPath(new URL("./aborted.txt", import.meta.url));
export default {
  id: "unit-worker",
  displayName: "Unit Worker",
  async setup() {
    return {
      tools: [
        {
          name: "unit.slow",
          description: "Waits until aborted",
          parameters: { type: "object", properties: {} },
          async execute(_input, ctx) {
            return await new Promise((resolve) => {
              ctx.signal.addEventListener("abort", () => {
                writeFileSync(ABORT_FILE, "aborted-ok", "utf8");
                resolve({ ok: false, message: "aborted" });
              }, { once: true });
            });
          },
        },
      ],
    };
  },
};
"#;
        std::fs::write(&entry, code).unwrap();

        // Wrong SHA-256 must fail before import.
        let bad = PluginWorker::start(
            "unit-worker",
            "Unit Worker",
            &dir,
            &entry,
            "0000000000000000000000000000000000000000000000000000000000000000",
            None,
            None,
            &json!({}),
            "0.1.0",
            &dir.to_string_lossy(),
            Arc::new(DummyContext),
        )
        .await;
        assert!(bad.is_err(), "mismatched digest must fail closed");

        // Correct SHA-256 starts worker and propagates AbortSignal on cancellation.
        let digest = hex::encode(Sha256::digest(code));
        let (worker, tools) = PluginWorker::start(
            "unit-worker",
            "Unit Worker",
            &dir,
            &entry,
            &digest,
            None,
            None,
            &json!({}),
            "0.1.0",
            &dir.to_string_lossy(),
            Arc::new(DummyContext),
        )
        .await
        .expect("matching digest must load");
        let worker = worker.expect("live worker");
        assert_eq!(tools.len(), 1);

        let cancellation = ProcessCancellation::default();
        let cancel_trigger = cancellation.clone();
        let ctx = ToolExecutionContext {
            user_id: "owner".into(),
            session_id: "sess".into(),
            action_id: "act".into(),
            project_root: dir.clone(),
            origin: ExecutionOrigin::Agent,
            runtime_mode: crate::security::consent_executor::RuntimeMode::Supervised,
            cancellation,
            on_output: None,
            on_nested_event: None,
        };
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(80)).await;
            cancel_trigger.cancel();
        });
        let result = worker.call("unit.slow", json!({}), &ctx).await;
        assert_eq!(result["ok"], false);
        assert_eq!(result["message"], "Plugin tool call cancelled");

        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while !dir.join("aborted.txt").exists() && std::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert_eq!(
            std::fs::read_to_string(dir.join("aborted.txt")).unwrap(),
            "aborted-ok"
        );
        worker.dispose().await.unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}

