//! Native execution host for the `jait` CLI.
//!
//! [`crate::cli_doctor`] owns the pure routing (`parse_cli`) and the doctor
//! planner. This module supplies the effects side: environment discovery,
//! `.env` loading, pid/health inspection, native process and systemd
//! execution, and the exit-code/output contract of `packages/gateway/bin/jait.mjs`.
//!
//! The host is deterministic and testable: all process, network and stdin
//! effects go through [`CliRuntime`], and all paths derive from a [`HostEnv`]
//! snapshot instead of global process state.

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::cli_doctor::{CliCommand, CliFlags, CliParseError, DaemonCommand, parse_cli};

#[cfg(target_os = "linux")]
pub mod npm_inventory;

/// Service name used for the systemd user unit.
pub const SERVICE_NAME: &str = "jait-gateway";

/// Version advertised by `jait --version`, read from the shared gateway
/// package so the TypeScript and native CLIs cannot drift.
pub fn version() -> &'static str {
    static VERSION: OnceLock<String> = OnceLock::new();
    VERSION
        .get_or_init(|| {
            let raw = include_str!("../../gateway/package.json");
            let parsed: serde_json::Value =
                serde_json::from_str(raw).unwrap_or(serde_json::Value::Null);
            parsed
                .get("version")
                .and_then(serde_json::Value::as_str)
                .unwrap_or(env!("CARGO_PKG_VERSION"))
                .to_owned()
        })
        .as_str()
}

/// Leading-newline banner printed before help and by the server entry point.
pub fn banner() -> String {
    format!(
        "\n     ██╗ █████╗ ██╗████████╗\n     ██║██╔══██╗██║╚══██╔══╝\n     ██║███████║██║   ██║\n██   ██║██╔══██║██║   ██║\n╚█████╔╝██║  ██║██║   ██║\n ╚════╝ ╚═╝  ╚═╝╚═╝   ╚═╝   v{}\n",
        version()
    )
}

/// Exact `jait --help` body (printed after the banner).
pub const CLI_HELP: &str =
    "Usage: jait                         Open terminal chat in an interactive shell
       jait [options]
       jait <command> [options]

Commands:
  node [gateway-url] Connect this computer as a headless node
  chat               Chat in the terminal
  start              Start the supervised daemon (Linux systemd)
  stop               Stop the background gateway
  status             Check if the gateway is running
  doctor             Run local diagnostics
  update [version]   Update the gateway (default: latest)
  reset              Wipe all data (~/.jait)
  daemon <cmd>       Manage systemd service (Linux only)

Options:
  start --foreground Run without a daemon (development/containers)
  --port <number>    Port to listen on            (default: 8000, env: PORT)
  --host <address>   Address to bind to           (default: 0.0.0.0, env: HOST)
  --env  <path>      Path to .env file            (auto-detected)
  --version, -v      Show version number
  --help, -h         Show this help message

Daemon commands (Linux systemd):
  daemon install     Install systemd user service (auto-starts on boot)
  daemon uninstall   Remove systemd user service
  daemon start       Start the service
  daemon stop        Stop the service
  daemon restart     Restart the service
  daemon status      Show service status + health check
  daemon logs        Tail service logs (journalctl)

Environment files are loaded in order (first found wins):
  1. --env flag path
  2. ./.env  (current directory)
  3. ~/.jait/.env

All configuration can also be set via environment variables.
See https://github.com/Widev-e-U/Jait for full documentation.
";

/// Port used when neither `--port` nor `PORT` is set.
pub const DEFAULT_PORT: &str = "8000";
/// Bind host used when neither `--host` nor `HOST` is set.
pub const DEFAULT_HOST: &str = "0.0.0.0";

/// Snapshot of the caller environment; keeps tests independent of globals.
#[derive(Clone, Debug)]
pub struct HostEnv {
    pub home: PathBuf,
    pub cwd: PathBuf,
    pub vars: BTreeMap<String, String>,
    pub platform: String,
}

impl HostEnv {
    /// Capture the live process environment.
    pub fn from_process() -> Self {
        let vars = std::env::vars().collect();
        let home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/"));
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        Self {
            home,
            cwd,
            vars,
            platform: std::env::consts::OS.to_owned(),
        }
    }

    /// Explicit environment, primarily for unit tests.
    pub fn new(
        home: impl Into<PathBuf>,
        cwd: impl Into<PathBuf>,
        vars: BTreeMap<String, String>,
    ) -> Self {
        Self {
            home: home.into(),
            cwd: cwd.into(),
            vars,
            platform: std::env::consts::OS.to_owned(),
        }
    }

    pub fn var(&self, key: &str) -> Option<&str> {
        self.vars.get(key).map(String::as_str)
    }

    /// All values currently visible to the host, including loaded `.env` keys.
    pub fn env_vars(&self) -> impl Iterator<Item = (&str, &str)> {
        self.vars
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
    }

    pub fn is_linux(&self) -> bool {
        self.platform == "linux"
    }

    pub fn jait_dir(&self) -> PathBuf {
        self.home.join(".jait")
    }

    pub fn env_path(&self) -> PathBuf {
        self.jait_dir().join(".env")
    }

    pub fn log_path(&self) -> PathBuf {
        self.jait_dir().join("gateway.log")
    }

    pub fn err_log_path(&self) -> PathBuf {
        self.jait_dir().join("gateway.err.log")
    }

    pub fn pid_path(&self) -> PathBuf {
        self.jait_dir().join("jait.pid")
    }

    pub fn legacy_pid_path(&self) -> PathBuf {
        self.jait_dir().join("gateway.pid")
    }

    pub fn systemd_unit_dir(&self) -> PathBuf {
        self.home.join(".config").join("systemd").join("user")
    }

    pub fn systemd_unit_path(&self) -> PathBuf {
        self.systemd_unit_dir()
            .join(format!("{SERVICE_NAME}.service"))
    }

    /// `.env` candidates in precedence order: explicit flag, cwd, home.
    pub fn env_candidates(&self, flag: Option<&str>) -> Vec<PathBuf> {
        let mut out = Vec::new();
        if let Some(path) = flag.filter(|value| !value.is_empty()) {
            out.push(PathBuf::from(path));
        }
        out.push(self.cwd.join(".env"));
        out.push(self.env_path());
        out
    }

    /// First existing `.env` candidate.
    pub fn resolve_env_file(&self, flag: Option<&str>) -> Option<PathBuf> {
        self.env_candidates(flag)
            .into_iter()
            .find(|path| path.is_file())
    }
}

/// Parse dotenv text the way the JS loader does: trimmed lines, `#` comments,
/// optional `export` prefix, first `=` split, and quote stripping.
pub fn parse_env_text(text: &str) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").map(str::trim).unwrap_or(line);
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        if key.is_empty() {
            continue;
        }
        let value = value.trim();
        let value = if value.len() >= 2
            && ((value.starts_with('"') && value.ends_with('"'))
                || (value.starts_with('\'') && value.ends_with('\'')))
        {
            &value[1..value.len() - 1]
        } else {
            value
        };
        pairs.push((key.to_owned(), value.to_owned()));
    }
    pairs
}

/// Load a dotenv file into `env.vars` without overriding already-set keys.
pub fn load_env_file(env: &mut HostEnv, path: &Path) -> io::Result<bool> {
    if !path.is_file() {
        return Ok(false);
    }
    let text = fs::read_to_string(path)?;
    for (key, value) in parse_env_text(&text) {
        env.vars.entry(key).or_insert(value);
    }
    Ok(true)
}

/// Load the first available `.env` candidate (flag, cwd, home).
pub fn load_env(env: &mut HostEnv, flag: Option<&str>) -> Option<PathBuf> {
    let path = env.resolve_env_file(flag)?;
    load_env_file(env, &path).ok()?;
    Some(path)
}

/// Result of an external command invocation.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RunOutput {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

impl RunOutput {
    pub fn success(&self) -> bool {
        self.code == Some(0)
    }
}

/// Minimal HTTP response used by health checks and update metadata lookups.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    pub body: String,
}

/// Side-effecting operations needed by the CLI host.
pub trait CliRuntime: Send + Sync {
    fn run(&self, program: &str, args: &[String]) -> io::Result<RunOutput> {
        self.run_with_env(program, args, &[])
    }

    fn run_with_env(
        &self,
        program: &str,
        args: &[String],
        envs: &[(String, String)],
    ) -> io::Result<RunOutput>;

    /// Launch a detached background process with output appended to `log`.
    fn spawn_detached(
        &self,
        program: &str,
        args: &[String],
        envs: &[(String, String)],
        stdout_log: &Path,
        stderr_log: &Path,
    ) -> io::Result<u32>;

    fn process_alive(&self, pid: u32) -> bool;

    fn read_stdin_line(&self) -> io::Result<Option<String>>;

    fn is_tty(&self) -> bool;

    fn http_get(
        &self,
        host: &str,
        port: u16,
        path: &str,
        timeout: Duration,
    ) -> Option<HttpResponse>;

    fn port_open(&self, host: &str, port: u16, timeout: Duration) -> bool;

    fn sleep(&self, duration: Duration);

    fn now_ms(&self) -> u128;
}

/// Runtime backed by the real operating system.
#[derive(Clone, Copy, Debug, Default)]
pub struct NativeRuntime;

impl NativeRuntime {
    pub fn new() -> Self {
        Self
    }
}

fn command_output(mut command: Command) -> io::Result<RunOutput> {
    let output = command.stdin(Stdio::null()).output()?;
    Ok(RunOutput {
        code: output.status.code(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

impl CliRuntime for NativeRuntime {
    fn run_with_env(
        &self,
        program: &str,
        args: &[String],
        envs: &[(String, String)],
    ) -> io::Result<RunOutput> {
        let mut command = Command::new(program);
        command.args(args);
        for (key, value) in envs {
            command.env(key, value);
        }
        command_output(command)
    }

    fn spawn_detached(
        &self,
        program: &str,
        args: &[String],
        envs: &[(String, String)],
        stdout_log: &Path,
        stderr_log: &Path,
    ) -> io::Result<u32> {
        if let Some(parent) = stdout_log.parent() {
            fs::create_dir_all(parent)?;
        }
        if let Some(parent) = stderr_log.parent() {
            fs::create_dir_all(parent)?;
        }
        let stdout = OpenOptions::new()
            .create(true)
            .append(true)
            .open(stdout_log)?;
        let stderr = OpenOptions::new()
            .create(true)
            .append(true)
            .open(stderr_log)?;
        let mut command = Command::new(program);
        command
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::from(stdout))
            .stderr(Stdio::from(stderr));
        for (key, value) in envs {
            command.env(key, value);
        }
        let child = command.spawn()?;
        Ok(child.id())
    }

    fn process_alive(&self, pid: u32) -> bool {
        if pid == 0 {
            return false;
        }
        let proc_path = PathBuf::from(format!("/proc/{pid}"));
        if proc_path.exists() {
            return true;
        }
        // Fallback for non-proc platforms: signal 0 through `kill`.
        Command::new("kill")
            .arg("-0")
            .arg(pid.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
    }

    fn read_stdin_line(&self) -> io::Result<Option<String>> {
        let mut line = String::new();
        let read = io::stdin().read_line(&mut line)?;
        if read == 0 {
            Ok(None)
        } else {
            Ok(Some(line.trim_end_matches(['\r', '\n']).to_owned()))
        }
    }

    fn is_tty(&self) -> bool {
        use std::io::IsTerminal;
        io::stdin().is_terminal() && io::stdout().is_terminal()
    }

    fn http_get(
        &self,
        host: &str,
        port: u16,
        path: &str,
        timeout: Duration,
    ) -> Option<HttpResponse> {
        let address = format!("{host}:{port}").to_socket_addrs().ok()?.next()?;
        let mut stream = TcpStream::connect_timeout(&address, timeout).ok()?;
        let _ = stream.set_read_timeout(Some(timeout));
        let _ = stream.set_write_timeout(Some(timeout));
        let request = format!(
            "GET {path} HTTP/1.1\r\nHost: {host}:{port}\r\nConnection: close\r\nAccept: application/json\r\n\r\n"
        );
        stream.write_all(request.as_bytes()).ok()?;
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).ok()?;
        parse_http_response(&raw)
    }

    fn port_open(&self, host: &str, port: u16, timeout: Duration) -> bool {
        let Ok(mut addresses) = format!("{host}:{port}").to_socket_addrs() else {
            return false;
        };
        addresses.any(|address| TcpStream::connect_timeout(&address, timeout).is_ok())
    }

    fn sleep(&self, duration: Duration) {
        std::thread::sleep(duration);
    }

    fn now_ms(&self) -> u128 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_millis())
            .unwrap_or(0)
    }
}

fn parse_http_response(raw: &[u8]) -> Option<HttpResponse> {
    let text = String::from_utf8_lossy(raw);
    let (head, body) = text
        .split_once("\r\n\r\n")
        .or_else(|| text.split_once("\n\n"))?;
    let status_line = head.lines().next()?;
    let status = status_line.split_whitespace().nth(1)?.parse().ok()?;
    Some(HttpResponse {
        status,
        body: body.to_owned(),
    })
}

/// Monotonic helper for bounded polling loops.
pub fn started_at() -> Instant {
    Instant::now()
}

/// Convenience for timeouts used by health checks.
pub const HEALTH_TIMEOUT: Duration = Duration::from_secs(1);
/// Default wait budget for background start readiness.
pub const START_WAIT: Duration = Duration::from_secs(20);
/// Default poll interval while waiting for readiness.
pub const START_POLL: Duration = Duration::from_millis(200);

/// Output for a command that finished during routing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finished {
    pub code: i32,
}

/// What `main` must still do after CLI routing.
#[derive(Clone, Debug)]
pub enum CliOutcome {
    /// Command completed; exit with this status.
    Exit(i32),
    /// Start the gateway in-process using these resolved settings.
    Serve(ServeConfig),
    /// Run the asynchronous doctor with these flags.
    Doctor(DoctorRequest),
    /// Run the asynchronous self-update.
    Update(UpdateRequest),
}

/// Resolved in-process server configuration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServeConfig {
    pub port: String,
    pub host: String,
    pub env_file: Option<PathBuf>,
    pub foreground: bool,
}

/// Deferred doctor request (executed asynchronously by the binary host).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DoctorRequest {
    pub flags: CliFlags,
    pub env_file: Option<PathBuf>,
    pub help: bool,
}

/// Deferred update request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateRequest {
    pub version: String,
    pub port: Option<String>,
    pub env_file: Option<PathBuf>,
}

impl From<Finished> for CliOutcome {
    fn from(value: Finished) -> Self {
        Self::Exit(value.code)
    }
}

/// Writes helper used by all host functions.
pub fn write_line(out: &mut dyn Write, text: &str) {
    let _ = writeln!(out, "{text}");
}

/// Parse error rendering + exit code, matching `CliParseError`.
pub fn render_parse_error(error: &CliParseError) -> (String, i32) {
    (error.message(), error.exit_code())
}

/// Start-specific help exactly as printed by `jait start --help`.
pub const START_HELP: &str =
    "Usage: jait start [--port <number>] [--host <address>] [--env <path>] [--foreground]
Starts the systemd user daemon on Linux, installing it if needed.
Use --foreground for development, containers, or platforms without systemd.";

/// Update-specific help exactly as printed by `jait update --help`.
pub const UPDATE_HELP: &str = "Usage: jait update [version] [--port <number>]

Updates @jait/gateway globally and restarts a CLI-managed gateway.";

/// Resolve the port from a flag, `PORT`, or the JS default.
pub fn resolve_port(env: &HostEnv, flag: Option<&str>) -> String {
    flag.map(str::to_owned)
        .or_else(|| env.var("PORT").map(str::to_owned))
        .unwrap_or_else(|| DEFAULT_PORT.to_owned())
}

/// Resolve the bind host from a flag, `HOST`, or the JS default.
pub fn resolve_host(env: &HostEnv, flag: Option<&str>) -> String {
    flag.map(str::to_owned)
        .or_else(|| env.var("HOST").map(str::to_owned))
        .unwrap_or_else(|| DEFAULT_HOST.to_owned())
}

/// Resolve the port for health checks: local loopback always.
pub fn local_probe_host(host: &str) -> &str {
    match host {
        "0.0.0.0" | "::" | "" => "127.0.0.1",
        other => other,
    }
}

fn js_bool(value: bool) -> &'static str {
    if value { "true" } else { "false" }
}

fn js_field<'a>(value: &'a serde_json::Value, key: &str) -> Option<&'a serde_json::Value> {
    value.get(key).filter(|v| !v.is_null())
}

fn js_display_field(value: &serde_json::Value, key: &str) -> String {
    match js_field(value, key) {
        Some(serde_json::Value::String(text)) => text.clone(),
        Some(serde_json::Value::Bool(flag)) => js_bool(*flag).to_owned(),
        Some(serde_json::Value::Number(number)) => number.to_string(),
        Some(other) => other.to_string(),
        None => "undefined".to_owned(),
    }
}

fn parse_health_body(body: &str) -> Option<serde_json::Value> {
    serde_json::from_str(body).ok()
}

/// Result of probing `/health` on a port.
pub fn probe_health(
    rt: &dyn CliRuntime,
    port: &str,
    timeout: Duration,
) -> Option<serde_json::Value> {
    let port_number: u16 = port.parse().ok()?;
    let response = rt.http_get("127.0.0.1", port_number, "/health", timeout)?;
    parse_health_body(&response.body)
}

/// Whether the port accepts TCP connections.
pub fn port_reachable(rt: &dyn CliRuntime, port: &str, timeout: Duration) -> bool {
    port.parse::<u16>()
        .ok()
        .is_some_and(|number| rt.port_open("127.0.0.1", number, timeout))
}

/// Read and validate the tracked pid. Dead PIDs are removed, matching JS.
pub fn read_live_pid(env: &HostEnv, rt: &dyn CliRuntime) -> Option<String> {
    for path in [env.pid_path(), env.legacy_pid_path()] {
        let Ok(contents) = fs::read_to_string(&path) else {
            continue;
        };
        let pid = contents.trim().to_owned();
        if pid.is_empty() {
            let _ = fs::remove_file(&path);
            continue;
        }
        let alive = pid
            .parse::<u32>()
            .ok()
            .is_some_and(|number| rt.process_alive(number));
        if alive {
            return Some(pid);
        }
        let _ = fs::remove_file(&path);
    }
    None
}

/// Render `jait status` and return its exit code.
pub fn command_status(
    flags: &CliFlags,
    env: &HostEnv,
    rt: &dyn CliRuntime,
    out: &mut dyn Write,
) -> i32 {
    writeln!(out, "{}", banner()).ok();
    let port = resolve_port(env, flags.port.as_deref());
    let pid = read_live_pid(env, rt);
    let health = probe_health(rt, &port, HEALTH_TIMEOUT);
    if let Some(value) = health {
        write_line(out, "  Status:   running");
        if let Some(pid) = pid.as_deref() {
            write_line(out, &format!("  PID:      {pid}"));
        }
        write_line(out, &format!("  Port:     {port}"));
        write_line(
            out,
            &format!("  Version:  {}", js_display_field(&value, "version")),
        );
        let healthy = match js_field(&value, "healthy") {
            Some(serde_json::Value::Bool(flag)) => *flag,
            Some(serde_json::Value::Number(n)) => n.as_f64().is_some_and(|n| n != 0.0),
            Some(serde_json::Value::String(text)) => !text.is_empty(),
            Some(serde_json::Value::Array(_) | serde_json::Value::Object(_)) => true,
            _ => false,
        };
        write_line(
            out,
            &format!("  Healthy:  {}", if healthy { "yes" } else { "no" }),
        );
        write_line(
            out,
            &format!("  Uptime:   {}s", js_display_field(&value, "uptime")),
        );
    } else {
        let reachable = port_reachable(rt, &port, Duration::from_secs(1));
        write_line(out, "  Status:   not running");
        write_line(out, &format!("  Port:     {port} (checked)"));
        if let Some(pid) = pid.as_deref() {
            write_line(
                out,
                &format!("  PID:      {pid} (process exists but not responding)"),
            );
        } else if reachable {
            write_line(out, "  Health:   timed out on /health");
            write_line(
                out,
                &format!("  Note:     another process is listening on port {port}"),
            );
        }
    }
    write_line(out, "");
    0
}

/// Render `jait reset` prompt/wipe and return exit code.
pub fn command_reset(env: &HostEnv, rt: &dyn CliRuntime, out: &mut dyn Write) -> i32 {
    write!(out, "{}", banner()).ok();
    let dir = env.jait_dir();
    if !dir.exists() {
        write_line(
            out,
            &format!("  Nothing to reset — {} does not exist.", dir.display()),
        );
        write_line(out, "");
        return 0;
    }
    let size = dir_size(&dir);
    write_line(out, "  This will permanently delete ALL Jait data:");
    write_line(out, "");
    write_line(
        out,
        &format!("    {}  ({})", dir.display(), format_bytes(size)),
    );
    write_line(out, "");
    write_line(out, "  This includes:");
    write_line(
        out,
        "    • Database (accounts, sessions, threads, messages)",
    );
    write_line(out, "    • Configuration (.env, settings)");
    write_line(out, "    • Logs");
    write_line(out, "    • PID files");
    write_line(out, "");

    write!(out, "  Are you sure? Type 'yes' to continue: ").ok();
    let _ = out.flush();
    let first = rt.read_stdin_line().ok().flatten().unwrap_or_default();
    if first.to_lowercase() != "yes" {
        write_line(out, "  Aborted.");
        write_line(out, "");
        return 0;
    }
    write!(
        out,
        "  This cannot be undone. Type 'delete everything' to confirm: "
    )
    .ok();
    let _ = out.flush();
    let second = rt.read_stdin_line().ok().flatten().unwrap_or_default();
    if second.to_lowercase() != "delete everything" {
        write_line(out, "  Aborted.");
        write_line(out, "");
        return 0;
    }
    if let Ok(contents) = fs::read_to_string(env.pid_path()) {
        let pid = contents.trim();
        if !pid.is_empty()
            && pid
                .parse::<u32>()
                .ok()
                .is_some_and(|number| rt.process_alive(number))
        {
            write_line(out, &format!("  Stopping running instance (PID {pid})..."));
            if env.platform == "windows" {
                let _ = rt.run(
                    "taskkill",
                    &[
                        "/PID".to_owned(),
                        pid.to_owned(),
                        "/T".to_owned(),
                        "/F".to_owned(),
                    ],
                );
            } else if let Ok(number) = pid.parse::<i32>() {
                let _ = rt.run("kill", &[number.to_string()]);
            }
        }
    }
    match fs::remove_dir_all(&dir) {
        Ok(()) => {
            write_line(out, "");
            write_line(
                out,
                &format!("  Done. All data in {} has been deleted.", dir.display()),
            );
            write_line(out, "  Run 'jait' to start fresh.");
            write_line(out, "");
            0
        }
        Err(_) => 1,
    }
}

fn format_bytes(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

fn dir_size(path: &Path) -> u64 {
    let Ok(meta) = fs::metadata(path) else {
        return 0;
    };
    if meta.is_file() {
        return meta.len();
    }
    let Ok(entries) = fs::read_dir(path) else {
        return 0;
    };
    entries
        .filter_map(Result::ok)
        .map(|entry| dir_size(&entry.path()))
        .sum()
}

/// Systemd user unit contents for the gateway, matching `buildUnit` in
/// `packages/gateway/bin/jait.mjs`.
pub fn build_unit(
    env: &HostEnv,
    exec_path: &Path,
    port_flag: Option<&str>,
    host_flag: Option<&str>,
    env_flag: Option<&str>,
) -> String {
    let env_path = env_flag
        .filter(|path| !path.is_empty() && Path::new(path).is_file())
        .map(PathBuf::from)
        .unwrap_or_else(|| env.env_path());
    let mut exec_args = vec![exec_path.display().to_string()];
    if env_path.is_file() {
        exec_args.push("--env".to_owned());
        exec_args.push(env_path.display().to_string());
    }
    if let Some(port) = port_flag.filter(|value| !value.is_empty()) {
        exec_args.push("--port".to_owned());
        exec_args.push(port.to_owned());
    }
    if let Some(host) = host_flag.filter(|value| !value.is_empty()) {
        exec_args.push("--host".to_owned());
        exec_args.push(host.to_owned());
    }
    let exec_start = exec_args.join(" ");
    let home = env.home.display();
    let extra_paths =
        format!("{home}/.local/bin:{home}/.npm-global/bin:/usr/local/bin:/usr/bin:/bin");
    let uv_threadpool_size = env.var("UV_THREADPOOL_SIZE").unwrap_or("16");
    format!(
        "[Unit]\nDescription=Jait AI Gateway\nAfter=network-online.target\nWants=network-online.target\nStartLimitIntervalSec=0\n\n[Service]\nExecStart={exec_start}\nEnvironment=PATH={extra_paths}\nEnvironment=JAIT_UNIT={SERVICE_NAME}\n# Node ships a 4-thread libuv pool for all async filesystem work. One heavy\n# recursive scan (large project, generated build tree, watch retry loop) can\n# occupy every thread, which stalls unrelated file-backed responses — the UI\n# then hangs while /health still answers. Give the pool headroom.\nEnvironment=UV_THREADPOOL_SIZE={uv_threadpool_size}\nRestart=always\nRestartSec=5\nKillMode=mixed\nTimeoutStopSec=15\nSendSIGKILL=yes\nMemoryHigh=2G\nMemoryMax=4G\nStandardOutput=journal\nStandardError=journal\n\n[Install]\nWantedBy=default.target\n"
    )
}

fn systemctl(rt: &dyn CliRuntime, args: &[&str]) -> io::Result<RunOutput> {
    let owned: Vec<String> = args.iter().map(|s| (*s).to_owned()).collect();
    rt.run("systemctl", &owned)
}

/// Output of a command run to completion.
pub struct HostResult {
    pub code: i32,
}

impl HostResult {
    pub fn exit(code: i32) -> Self {
        Self { code }
    }
}

/// Dispatch `jait` arguments with all filesystem/process/network effects
/// routed through `env` and `rt`.
pub fn run_cli(
    args: &[String],
    env: &mut HostEnv,
    rt: &dyn CliRuntime,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> CliOutcome {
    let command = match parse_cli(args) {
        Ok(command) => command,
        Err(error) => {
            let (message, code) = render_parse_error(&error);
            writeln!(err, "{message}").ok();
            return CliOutcome::Exit(code);
        }
    };

    match &command {
        CliCommand::Help => {
            write!(out, "{}{}", banner(), CLI_HELP).ok();
            return CliOutcome::Exit(0);
        }
        CliCommand::Version => {
            write_line(out, version());
            return CliOutcome::Exit(0);
        }
        CliCommand::StartHelp => {
            write_line(out, START_HELP);
            return CliOutcome::Exit(0);
        }
        CliCommand::UpdateHelp => {
            write_line(out, UPDATE_HELP);
            return CliOutcome::Exit(0);
        }
        _ => {}
    }

    // All remaining commands resolve `.env` before reading PORT/HOST.
    let flag_env = match &command {
        CliCommand::Status(flags)
        | CliCommand::StartManaged(flags)
        | CliCommand::StartForeground(flags)
        | CliCommand::Doctor(flags)
        | CliCommand::Daemon { flags, .. }
        | CliCommand::Serve(flags) => flags.env_path.clone(),
        _ => None,
    };
    let env_file = load_env(env, flag_env.as_deref());

    match command {
        CliCommand::Status(flags) => CliOutcome::Exit(command_status(&flags, env, rt, out)),
        CliCommand::Stop => CliOutcome::Exit(command_stop(env, rt, out, err)),
        CliCommand::Reset => CliOutcome::Exit(command_reset(env, rt, out)),
        CliCommand::Update { version, port } => CliOutcome::Update(UpdateRequest {
            version,
            port,
            env_file,
        }),
        CliCommand::Doctor(flags) => CliOutcome::Doctor(DoctorRequest {
            flags,
            env_file,
            help: false,
        }),
        CliCommand::StartManaged(flags) => {
            CliOutcome::Exit(command_start_managed(&flags, env, rt, out, err))
        }
        CliCommand::StartForeground(flags) | CliCommand::Serve(flags) => {
            CliOutcome::Serve(ServeConfig {
                port: resolve_port(env, flags.port.as_deref()),
                host: resolve_host(env, flags.host.as_deref()),
                env_file,
                foreground: true,
            })
        }
        CliCommand::Daemon { command, flags } => {
            CliOutcome::Exit(command_daemon(command, &flags, env, rt, out, err))
        }
        CliCommand::Help | CliCommand::Version | CliCommand::StartHelp | CliCommand::UpdateHelp => {
            unreachable!("handled above")
        }
    }
}

#[cfg(unix)]
fn process_owned_by_current_user(pid: u32) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Ok(current) = fs::metadata("/proc/self") else {
        return false;
    };
    let Ok(target) = fs::metadata(format!("/proc/{pid}")) else {
        return false;
    };
    current.uid() == target.uid()
}

#[cfg(not(unix))]
fn process_owned_by_current_user(_pid: u32) -> bool {
    false
}

fn process_is_gateway(pid: u32) -> bool {
    let Ok(exe) = fs::read_link(format!("/proc/{pid}/exe")) else {
        return false;
    };
    let text = exe.to_string_lossy();
    text.contains("node") || text.contains("jait")
}

fn parse_pid_output(output: &str) -> Vec<u32> {
    output
        .split_whitespace()
        .filter_map(|token| token.parse::<u32>().ok())
        .filter(|pid| *pid > 0 && *pid != std::process::id())
        .collect()
}

fn listening_pids(env: &HostEnv, rt: &dyn CliRuntime, port: &str) -> Vec<u32> {
    if env.platform == "darwin" {
        return rt
            .run("lsof", &[format!("-ti:{port}")])
            .map(|result| parse_pid_output(&result.stdout))
            .unwrap_or_default();
    }
    if env.is_linux() {
        let mut pids = rt
            .run("lsof", &[format!("-ti:{port}")])
            .map(|result| parse_pid_output(&result.stdout))
            .unwrap_or_default();
        if pids.is_empty() {
            pids = rt
                .run("fuser", &[format!("{port}/tcp")])
                .map(|result| parse_pid_output(&result.stdout))
                .unwrap_or_default();
        }
        return pids;
    }
    let Ok(result) = rt.run("netstat", &["-tlnp".to_owned()]) else {
        return Vec::new();
    };
    let needle = format!(":{port} ");
    let mut pids = Vec::new();
    for line in result.stdout.lines() {
        if !line.contains(&needle) {
            continue;
        }
        if let Some(field) = line.split_whitespace().last()
            && let Some((pid, _)) = field.split_once('/')
            && let Ok(pid) = pid.parse::<u32>()
            && pid > 0
        {
            pids.push(pid);
        }
    }
    pids
}

fn signal_owned_pid(rt: &dyn CliRuntime, pid: u32) -> bool {
    if !process_owned_by_current_user(pid) {
        return false;
    }
    rt.run("kill", &[pid.to_string()])
        .is_ok_and(|result| result.success())
}

/// `jait stop`: pid-based stop, falling back to active systemd, then the
/// gateway answering `/health` on the configured port.
fn command_stop(
    env: &HostEnv,
    rt: &dyn CliRuntime,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    writeln!(out, "{}", banner()).ok();
    let port = resolve_port(env, None);
    if let Some(pid) = read_live_pid(env, rt) {
        let number = pid.parse::<u32>().ok();
        let stopped = number.is_some_and(|pid| {
            rt.run("kill", &[pid.to_string()])
                .is_ok_and(|result| result.success())
        });
        if stopped {
            write_line(out, &format!("  Sent stop signal to PID {pid}."));
        } else {
            write_line(out, &format!("  Failed to stop process {pid}."));
        }
        let _ = fs::remove_file(env.pid_path());
        let _ = fs::remove_file(env.legacy_pid_path());
        write_line(out, "");
        return 0;
    }

    if env.is_linux() {
        let active = rt
            .run(
                "systemctl",
                &[
                    "--user".to_owned(),
                    "is-active".to_owned(),
                    SERVICE_NAME.to_owned(),
                ],
            )
            .is_ok_and(|result| result.stdout.trim() == "active");
        if active {
            write_line(out, "  No PID file found. Stopping via systemd...");
            match systemctl(rt, &["--user", "stop", SERVICE_NAME]) {
                Ok(result) if result.success() => {
                    write_line(out, &format!("  {SERVICE_NAME} stopped."));
                    write_line(out, "");
                    return 0;
                }
                Ok(result) => {
                    let detail = if result.stderr.trim().is_empty() {
                        result.stdout.trim()
                    } else {
                        result.stderr.trim()
                    };
                    write_line(err, &format!("  Failed to stop via systemd: {detail}"));
                    return 0;
                }
                Err(error) => {
                    write_line(err, &format!("  Failed to stop via systemd: {error}"));
                    return 0;
                }
            }
        }

        if probe_health(rt, &port, HEALTH_TIMEOUT).is_some() {
            write_line(
                out,
                &format!("  No PID file found, but gateway is healthy on port {port}."),
            );
            let pids = listening_pids(env, rt, &port);
            let mut stopped = false;
            for pid in &pids {
                if process_is_gateway(*pid) && signal_owned_pid(rt, *pid) {
                    write_line(out, &format!("  Sent stop signal to PID {pid}."));
                    stopped = true;
                }
            }
            if !stopped {
                for pid in &pids {
                    if signal_owned_pid(rt, *pid) {
                        write_line(out, &format!("  Sent stop signal to PID {pid}."));
                        stopped = true;
                    }
                }
            }
            if !stopped {
                write_line(
                    out,
                    &format!(
                        "  Could not find process to stop. Try 'sudo lsof -i :{port}' and kill manually."
                    ),
                );
            } else {
                let _ = fs::remove_file(env.pid_path());
                let _ = fs::remove_file(env.legacy_pid_path());
            }
            write_line(out, "");
            return 0;
        }

        if port_reachable(rt, &port, Duration::from_secs(1)) {
            write_line(
                out,
                &format!("  Port {port} is in use, but health check timed out."),
            );
            write_line(
                out,
                &format!("  Another process may be listening. Run 'lsof -i :{port}' to inspect."),
            );
        } else {
            write_line(out, "  Jait is not running (no PID file found).");
        }
        write_line(out, "");
        return 0;
    }

    if port_reachable(rt, &port, Duration::from_secs(1)) {
        if probe_health(rt, &port, HEALTH_TIMEOUT).is_some() {
            write_line(
                out,
                &format!("  No PID file found, but gateway is healthy on port {port}."),
            );
            for pid in listening_pids(env, rt, &port) {
                if signal_owned_pid(rt, pid) {
                    write_line(out, &format!("  Sent stop signal to PID {pid}."));
                }
            }
        } else {
            write_line(
                out,
                &format!("  Port {port} is in use but not a Jait health endpoint."),
            );
        }
        write_line(out, "");
    } else {
        write_line(out, "  Jait is not running (no PID file found).");
        write_line(out, "");
        return 1;
    }
    0
}

/// `jait start` on Linux: install (if needed) and start the systemd user
/// service, waiting for health before reporting success.
fn command_start_managed(
    flags: &CliFlags,
    env: &HostEnv,
    rt: &dyn CliRuntime,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    if !env.is_linux() {
        write_line(
            err,
            "Start failed: The supervised daemon requires Linux systemd. Use 'jait start --foreground' on this platform.",
        );
        return 1;
    }
    if !systemctl(rt, &["--user", "show-environment"]).is_ok_and(|result| result.success()) {
        write_line(
            err,
            "Start failed: The systemd user manager is unavailable. Use 'jait start --foreground' for containers or development.",
        );
        return 1;
    }
    if let Some(pid) = read_live_pid(env, rt) {
        write_line(
            err,
            &format!(
                "Start failed: An unsupervised gateway is still running (PID {pid}). Run 'jait stop', wait for it to exit, then run 'jait start' again."
            ),
        );
        return 1;
    }
    if !env.systemd_unit_path().exists() {
        if let Err(error) = install_unit(env, flags, rt, out, err) {
            write_line(err, &format!("Start failed: {error}"));
            return 1;
        }
    } else if flags.port.is_some() || flags.host.is_some() || flags.env_path.is_some() {
        write_line(
            err,
            "Start failed: The daemon is already installed. Configure its flags with 'jait daemon install --port/--host/--env ...', then run 'jait daemon restart'.",
        );
        return 1;
    }
    if !systemctl(rt, &["--user", "start", SERVICE_NAME]).is_ok_and(|result| result.success()) {
        write_line(
            err,
            "Start failed: Failed to start jait-gateway via systemd",
        );
        return 1;
    }
    write_line(out, &format!("  {SERVICE_NAME} started"));
    write_line(
        out,
        "  Jait is supervised by systemd. Use 'jait daemon logs' or 'jait status' to inspect it.",
    );
    0
}

/// Install or overwrite the systemd unit and reload the daemon.
fn install_unit(
    env: &HostEnv,
    flags: &CliFlags,
    rt: &dyn CliRuntime,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> io::Result<()> {
    let exe = std::env::current_exe()?;
    fs::create_dir_all(env.systemd_unit_dir())?;
    fs::create_dir_all(env.jait_dir())?;
    let unit = build_unit(
        env,
        &exe,
        flags.port.as_deref(),
        flags.host.as_deref(),
        flags.env_path.as_deref(),
    );
    let unit_path = env.systemd_unit_path();
    fs::write(&unit_path, unit)?;
    write_line(out, &format!("  Wrote {}", unit_path.display()));

    let linger_user = rt
        .run("whoami", &[])
        .ok()
        .filter(|result| result.success())
        .map(|result| result.stdout.trim().to_owned())
        .filter(|user| !user.is_empty());
    let linger_enabled = linger_user.as_ref().is_some_and(|user| {
        rt.run("loginctl", &["enable-linger".to_owned(), user.clone()])
            .ok()
            .is_some_and(|result| result.success())
    });
    if let (true, Some(user)) = (linger_enabled, linger_user.as_ref()) {
        write_line(out, &format!("  Enabled linger for user {user}"));
    } else {
        write_line(
            err,
            "  Warning: could not enable lingering (service may stop on logout)",
        );
    }

    let _ = systemctl(rt, &["--user", "daemon-reload"]);
    let _ = systemctl(rt, &["--user", "enable", SERVICE_NAME]);
    write_line(
        out,
        &format!("  Service {SERVICE_NAME} installed and enabled"),
    );
    write_line(out, "");
    write_line(out, "  Run 'jait daemon start' to start the gateway.");
    Ok(())
}

fn command_daemon(
    command: DaemonCommand,
    flags: &CliFlags,
    env: &HostEnv,
    rt: &dyn CliRuntime,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    if !env.is_linux() {
        writeln!(
            err,
            "Error: daemon commands are only supported on Linux (systemd)."
        )
        .ok();
        return 1;
    }
    match command {
        DaemonCommand::Install => match install_unit(env, flags, rt, out, err) {
            Ok(()) => 0,
            Err(error) => {
                writeln!(err, "Install failed: {error}").ok();
                1
            }
        },
        DaemonCommand::Uninstall => {
            let _ = systemctl(rt, &["--user", "stop", SERVICE_NAME]);
            let _ = systemctl(rt, &["--user", "disable", SERVICE_NAME]);
            let unit_path = env.systemd_unit_path();
            if unit_path.exists() {
                match fs::remove_file(&unit_path) {
                    Ok(()) => {
                        let _ = systemctl(rt, &["--user", "daemon-reload"]);
                        write_line(out, &format!("  Removed {}", unit_path.display()));
                        0
                    }
                    Err(error) => {
                        writeln!(err, "Uninstall failed: {error}").ok();
                        1
                    }
                }
            } else {
                write_line(out, "  Service not installed.");
                0
            }
        }
        DaemonCommand::Start | DaemonCommand::Stop | DaemonCommand::Restart => {
            let verb = match command {
                DaemonCommand::Start => "start",
                DaemonCommand::Stop => "stop",
                _ => "restart",
            };
            match systemctl(rt, &["--user", verb, SERVICE_NAME]) {
                Ok(result) if result.success() => {
                    write_line(out, &format!("  {SERVICE_NAME} {verb}ed"));
                    0
                }
                Ok(result) => {
                    let detail = if result.stderr.trim().is_empty() {
                        result.stdout.trim().to_owned()
                    } else {
                        result.stderr.trim().to_owned()
                    };
                    writeln!(err, "systemctl --user {verb} failed: {detail}").ok();
                    1
                }
                Err(error) => {
                    writeln!(err, "systemctl --user {verb} failed: {error}").ok();
                    1
                }
            }
        }
        DaemonCommand::Status => {
            let mut fields = BTreeMap::new();
            let status = systemctl(
                rt,
                &[
                    "--user",
                    "show",
                    SERVICE_NAME,
                    "-p",
                    "ActiveState,SubState,MainPID",
                    "--no-pager",
                ],
            );
            let text = match status {
                Ok(result) => result.stdout,
                Err(_) => String::new(),
            };
            for line in text.lines() {
                if let Some((key, value)) = line.split_once('=')
                    && !key.is_empty()
                {
                    fields.insert(key.to_owned(), value.to_owned());
                }
            }
            let active = fields
                .get("ActiveState")
                .map(String::as_str)
                .unwrap_or("unknown");
            let sub = fields
                .get("SubState")
                .map(String::as_str)
                .unwrap_or("unknown");
            let pid = fields.get("MainPID").map(String::as_str).unwrap_or("0");
            write_line(out, &format!("  Service:  {SERVICE_NAME}"));
            write_line(out, &format!("  State:    {active} ({sub})"));
            write_line(
                out,
                &format!("  PID:      {}", if pid == "0" { "—" } else { pid }),
            );
            if active == "active" {
                let port = resolve_port(env, flags.port.as_deref());
                match probe_health(rt, &port, HEALTH_TIMEOUT) {
                    Some(value) => {
                        write_line(
                            out,
                            &format!("  Version:  {}", js_display_field(&value, "version")),
                        );
                        let healthy = match js_field(&value, "healthy") {
                            Some(serde_json::Value::Bool(flag)) => *flag,
                            Some(serde_json::Value::Number(number)) => {
                                number.as_f64().is_some_and(|n| n != 0.0)
                            }
                            Some(serde_json::Value::String(text)) => !text.is_empty(),
                            _ => false,
                        };
                        write_line(
                            out,
                            &format!("  Healthy:  {}", if healthy { "yes" } else { "no" }),
                        );
                        write_line(
                            out,
                            &format!("  Uptime:   {}s", js_display_field(&value, "uptime")),
                        );
                    }
                    None => write_line(
                        out,
                        "  Health:   unreachable (gateway may still be starting)",
                    ),
                }
            }
            0
        }
        DaemonCommand::Logs => {
            let args: Vec<String> = [
                "--user",
                "-u",
                SERVICE_NAME,
                "-f",
                "--no-pager",
                "-n",
                "100",
            ]
            .iter()
            .map(|s| (*s).to_owned())
            .collect();
            let _ = rt.run("journalctl", &args);
            0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_ID: AtomicU64 = AtomicU64::new(0);

    struct TempRoot(PathBuf);
    impl TempRoot {
        fn new(label: &str) -> Self {
            let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("jait-cli-host-{label}-{}-{id}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for TempRoot {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[derive(Default)]
    struct MockRuntime {
        commands: Mutex<Vec<(String, Vec<String>)>>,
        alive: Mutex<Vec<u32>>,
        health: Mutex<Option<String>>,
        stdin: Mutex<Vec<String>>,
        responses: Mutex<BTreeMap<String, Vec<(Option<i32>, String, String)>>>,
    }

    impl MockRuntime {
        fn with_health(body: &str) -> Self {
            Self {
                health: Mutex::new(Some(body.to_owned())),
                ..Self::default()
            }
        }

        fn respond(&self, program: &str, code: Option<i32>, stdout: &str, stderr: &str) {
            self.responses
                .lock()
                .unwrap()
                .entry(program.to_owned())
                .or_default()
                .push((code, stdout.to_owned(), stderr.to_owned()));
        }

        fn commands(&self) -> Vec<(String, Vec<String>)> {
            self.commands.lock().unwrap().clone()
        }
    }

    impl CliRuntime for MockRuntime {
        fn run_with_env(
            &self,
            program: &str,
            args: &[String],
            _envs: &[(String, String)],
        ) -> io::Result<RunOutput> {
            self.commands
                .lock()
                .unwrap()
                .push((program.to_owned(), args.to_vec()));
            let response = self
                .responses
                .lock()
                .unwrap()
                .get_mut(program)
                .and_then(|queue| (!queue.is_empty()).then(|| queue.remove(0)))
                .unwrap_or((Some(0), String::new(), String::new()));
            Ok(RunOutput {
                code: response.0,
                stdout: response.1,
                stderr: response.2,
            })
        }

        fn spawn_detached(
            &self,
            _program: &str,
            _args: &[String],
            _envs: &[(String, String)],
            _stdout_log: &Path,
            _stderr_log: &Path,
        ) -> io::Result<u32> {
            Ok(42)
        }

        fn process_alive(&self, pid: u32) -> bool {
            self.alive.lock().unwrap().contains(&pid)
        }

        fn read_stdin_line(&self) -> io::Result<Option<String>> {
            let mut lines = self.stdin.lock().unwrap();
            if lines.is_empty() {
                Ok(None)
            } else {
                Ok(Some(lines.remove(0)))
            }
        }

        fn is_tty(&self) -> bool {
            false
        }

        fn http_get(
            &self,
            _host: &str,
            _port: u16,
            _path: &str,
            _timeout: Duration,
        ) -> Option<HttpResponse> {
            self.health
                .lock()
                .unwrap()
                .as_ref()
                .map(|body| HttpResponse {
                    status: 200,
                    body: body.clone(),
                })
        }

        fn port_open(&self, _host: &str, _port: u16, _timeout: Duration) -> bool {
            self.health.lock().unwrap().is_some()
        }

        fn sleep(&self, _duration: Duration) {}

        fn now_ms(&self) -> u128 {
            0
        }
    }

    fn host(root: &TempRoot, vars: &[(&str, &str)]) -> HostEnv {
        let map = vars
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect::<BTreeMap<_, _>>();
        let env = HostEnv::new(&root.0, &root.0, map);
        fs::create_dir_all(env.jait_dir()).unwrap();
        env
    }

    fn run(args: &[&str], env: &mut HostEnv, rt: &MockRuntime) -> (CliOutcome, String, String) {
        let args: Vec<String> = args.iter().map(|s| (*s).to_owned()).collect();
        let mut out = Vec::new();
        let mut err = Vec::new();
        let outcome = run_cli(&args, env, rt, &mut out, &mut err);
        (
            outcome,
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
        )
    }

    #[test]
    fn help_includes_banner_and_global_help() {
        let root = TempRoot::new("help");
        let mut env = host(&root, &[]);
        let rt = MockRuntime::default();
        let (outcome, out, err) = run(&["--help"], &mut env, &rt);
        assert_eq!(outcome_code(outcome), 0);
        assert!(out.starts_with(&banner()));
        assert!(out.ends_with(CLI_HELP));
        assert!(err.is_empty());
    }

    #[test]
    fn start_and_update_help_match_js_text() {
        let root = TempRoot::new("help2");
        let mut env = host(&root, &[]);
        let rt = MockRuntime::default();
        let (_, out, _) = run(&["start", "--help"], &mut env, &rt);
        assert_eq!(out, format!("{}\n", START_HELP));
        let (_, out, _) = run(&["update", "--help"], &mut env, &rt);
        assert_eq!(out, format!("{}\n", UPDATE_HELP));
    }

    #[test]
    fn parse_errors_use_parser_message_and_exit_one() {
        let root = TempRoot::new("parse");
        let mut env = host(&root, &[]);
        let rt = MockRuntime::default();
        let args = vec!["start".to_owned(), "--bogus".to_owned()];
        let expected = parse_cli(&args).unwrap_err();
        let (outcome, out, err) = run(&["start", "--bogus"], &mut env, &rt);
        assert_eq!(outcome_code(outcome), expected.exit_code());
        assert!(out.is_empty());
        assert_eq!(err, format!("{}\n", expected.message()));
    }

    #[test]
    fn status_not_running_prints_banner_and_exits_zero() {
        let root = TempRoot::new("status");
        let mut env = host(&root, &[]);
        let rt = MockRuntime::default();
        let (outcome, out, err) = run(&["status"], &mut env, &rt);
        assert_eq!(outcome_code(outcome), 0);
        assert!(out.starts_with(&format!("{}\n", banner())));
        assert!(out.contains("  Status:   not running\n"));
        assert!(out.contains("  Port:     8000 (checked)\n"));
        assert!(err.is_empty());
    }

    #[test]
    fn status_reads_live_pid_and_health() {
        let root = TempRoot::new("healthy");
        let mut env = host(&root, &[("PORT", "8123")]);
        let rt = MockRuntime::with_health(r#"{"healthy":true,"version":"1.2.3","uptime":42}"#);
        rt.alive.lock().unwrap().push(99);
        fs::write(env.pid_path(), "99\n").unwrap();
        let (outcome, out, _) = run(&["status"], &mut env, &rt);
        assert_eq!(outcome_code(outcome), 0);
        assert!(out.starts_with(&format!("{}\n", banner())));
        assert!(out.contains("  Status:   running\n"));
        assert!(out.contains("  PID:      99\n"));
        assert!(out.contains("  Port:     8123\n"));
        assert!(out.contains("  Version:  1.2.3\n"));
        assert!(out.contains("  Healthy:  yes\n"));
        assert!(out.contains("  Uptime:   42s\n"));
    }

    #[test]
    fn dead_pid_file_is_removed() {
        let root = TempRoot::new("deadpid");
        let env = host(&root, &[]);
        let rt = MockRuntime::default();
        fs::write(env.pid_path(), "12345").unwrap();
        assert!(read_live_pid(&env, &rt).is_none());
        assert!(!env.pid_path().exists());
    }

    #[test]
    fn dotenv_does_not_override_existing_values() {
        let root = TempRoot::new("dotenv");
        let mut env = host(&root, &[("PORT", "9000")]);
        fs::write(
            env.env_path(),
            "# comment\nexport PORT=7000\nHOST=127.0.0.1\n",
        )
        .unwrap();
        let file = load_env(&mut env, None);
        assert_eq!(file.as_deref(), Some(env.env_path().as_path()));
        assert_eq!(resolve_port(&env, None), "9000");
        assert_eq!(resolve_host(&env, None), "127.0.0.1");
    }

    #[test]
    fn reset_cancel_and_confirm_paths() {
        let root = TempRoot::new("reset");
        let mut env = host(&root, &[]);
        let rt = MockRuntime::default();
        fs::create_dir_all(env.jait_dir()).unwrap();
        fs::write(env.jait_dir().join("data"), "abc").unwrap();
        *rt.stdin.lock().unwrap() = vec!["n".to_owned()];
        let (outcome, out, _) = run(&["reset"], &mut env, &rt);
        assert_eq!(outcome_code(outcome), 0);
        assert!(out.contains("  Are you sure? Type 'yes' to continue: "));
        assert!(out.contains("  Aborted.\n"));
        assert!(env.jait_dir().exists());
        rt.stdin
            .lock()
            .unwrap()
            .extend(["yes".to_owned(), "delete everything".to_owned()]);
        let (outcome, out, _) = run(&["reset"], &mut env, &rt);
        assert_eq!(outcome_code(outcome), 0);
        assert!(out.contains("  This cannot be undone. Type 'delete everything' to confirm: "));
        assert!(out.contains("  Done. All data in "));
        assert!(out.contains("  Run 'jait' to start fresh.\n"));
        assert!(!env.jait_dir().exists());
    }

    #[test]
    fn reset_requires_exact_confirmation_and_windows_uses_taskkill() {
        let root = TempRoot::new("reset-parity");
        let mut env = host(&root, &[]);
        env.platform = "windows".to_owned();
        let rt = MockRuntime::default();
        fs::create_dir_all(env.jait_dir()).unwrap();
        fs::write(env.jait_dir().join("data"), "abc").unwrap();
        rt.alive.lock().unwrap().push(777);
        fs::write(env.pid_path(), "777").unwrap();
        *rt.stdin.lock().unwrap() = vec![" yes".to_owned(), "delete everything".to_owned()];
        let (outcome, out, _) = run(&["reset"], &mut env, &rt);
        assert_eq!(outcome_code(outcome), 0);
        assert!(out.contains("  Aborted.\n"));
        assert!(env.jait_dir().exists());
        assert!(rt.commands().is_empty());
        *rt.stdin.lock().unwrap() = vec!["yes".to_owned(), " delete everything".to_owned()];
        let (outcome, out, _) = run(&["reset"], &mut env, &rt);
        assert_eq!(outcome_code(outcome), 0);
        assert!(out.contains("  Aborted.\n"));
        assert!(env.jait_dir().exists());
        assert!(rt.commands().is_empty());
        *rt.stdin.lock().unwrap() = vec!["YES".to_owned(), "DELETE EVERYTHING".to_owned()];
        let (outcome, out, _) = run(&["reset"], &mut env, &rt);
        assert_eq!(outcome_code(outcome), 0);
        assert!(out.contains("  Done. All data in "));
        assert!(!env.jait_dir().exists());
        let commands = rt.commands();
        assert_eq!(commands.len(), 1);
        assert_eq!(commands[0].0, "taskkill");
        assert_eq!(
            commands[0].1,
            vec!["/PID", "777", "/T", "/F"]
                .into_iter()
                .map(str::to_owned)
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn status_uses_js_truthiness_for_healthy_objects() {
        let root = TempRoot::new("healthy-object");
        let mut env = host(&root, &[]);
        let rt = MockRuntime::with_health(r#"{"healthy":[],"version":null}"#);
        rt.alive.lock().unwrap().push(99);
        fs::write(env.pid_path(), "99\n").unwrap();
        let (outcome, out, _) = run(&["status"], &mut env, &rt);
        assert_eq!(outcome_code(outcome), 0);
        assert!(out.contains("  Healthy:  yes\n"));
    }

    #[test]
    fn stop_uses_tracked_pid_then_kill() {
        let root = TempRoot::new("stop");
        let mut env = host(&root, &[]);
        let rt = MockRuntime::default();
        rt.alive.lock().unwrap().push(777);
        fs::write(env.pid_path(), "777").unwrap();
        let (outcome, out, _) = run(&["stop"], &mut env, &rt);
        assert_eq!(outcome_code(outcome), 0);
        assert!(out.starts_with(&format!("{}\n", banner())));
        assert!(out.contains("  Sent stop signal to PID 777.\n"));
        assert!(!env.pid_path().exists());
        let commands = rt.commands();
        assert_eq!(commands[0].0, "kill");
        assert_eq!(commands[0].1, vec!["777".to_owned()]);
    }

    #[test]
    fn daemon_unit_matches_js_template_and_flag_order() {
        let root = TempRoot::new("unit");
        let env = host(&root, &[("UV_THREADPOOL_SIZE", "8")]);
        fs::create_dir_all(env.jait_dir()).unwrap();
        let env_file = env.env_path();
        fs::write(&env_file, "PORT=1\n").unwrap();
        let unit = build_unit(
            &env,
            Path::new("/opt/jait"),
            Some("9000"),
            Some("127.0.0.1"),
            env_file.to_str(),
        );
        let home = env.home.display();
        let expected = format!(
            "[Unit]\nDescription=Jait AI Gateway\nAfter=network-online.target\nWants=network-online.target\nStartLimitIntervalSec=0\n\n[Service]\nExecStart=/opt/jait --env {} --port 9000 --host 127.0.0.1\nEnvironment=PATH={home}/.local/bin:{home}/.npm-global/bin:/usr/local/bin:/usr/bin:/bin\nEnvironment=JAIT_UNIT=jait-gateway\n# Node ships a 4-thread libuv pool for all async filesystem work. One heavy\n# recursive scan (large project, generated build tree, watch retry loop) can\n# occupy every thread, which stalls unrelated file-backed responses — the UI\n# then hangs while /health still answers. Give the pool headroom.\nEnvironment=UV_THREADPOOL_SIZE=8\nRestart=always\nRestartSec=5\nKillMode=mixed\nTimeoutStopSec=15\nSendSIGKILL=yes\nMemoryHigh=2G\nMemoryMax=4G\nStandardOutput=journal\nStandardError=journal\n\n[Install]\nWantedBy=default.target\n",
            env_file.display()
        );
        assert_eq!(unit, expected);
    }

    #[test]
    fn daemon_status_matches_js_fields_and_health() {
        let root = TempRoot::new("dstatus");
        let mut env = host(&root, &[]);
        env.platform = "linux".to_owned();
        let rt = MockRuntime::with_health(r#"{"healthy":true,"version":"1.2.3","uptime":42}"#);
        rt.respond(
            "systemctl",
            Some(0),
            "ActiveState=active\nSubState=running\nMainPID=4242\n",
            "",
        );
        let (outcome, out, err) = run(&["daemon", "status"], &mut env, &rt);
        assert_eq!(outcome_code(outcome), 0);
        assert!(err.is_empty());
        assert_eq!(
            out,
            "  Service:  jait-gateway\n  State:    active (running)\n  PID:      4242\n  Version:  1.2.3\n  Healthy:  yes\n  Uptime:   42s\n"
        );
        let commands = rt.commands();
        assert_eq!(
            commands[0],
            (
                "systemctl".to_owned(),
                vec![
                    "--user",
                    "show",
                    "jait-gateway",
                    "-p",
                    "ActiveState,SubState,MainPID",
                    "--no-pager"
                ]
                .into_iter()
                .map(str::to_owned)
                .collect()
            )
        );

        let rt = MockRuntime::default();
        rt.respond(
            "systemctl",
            Some(0),
            "ActiveState=active\nSubState=running\nMainPID=0\n",
            "",
        );
        let (outcome, out, _) = run(&["daemon", "status"], &mut env, &rt);
        assert_eq!(outcome_code(outcome), 0);
        assert_eq!(
            out,
            "  Service:  jait-gateway\n  State:    active (running)\n  PID:      —\n  Health:   unreachable (gateway may still be starting)\n"
        );
    }

    #[test]
    fn daemon_install_uninstall_and_start_match_js_messages() {
        let root = TempRoot::new("dinstall");
        let mut env = host(&root, &[]);
        env.platform = "linux".to_owned();
        let rt = MockRuntime::default();
        rt.respond("whoami", Some(0), "jakob\n", "");
        let (outcome, out, err) = run(&["daemon", "install"], &mut env, &rt);
        assert_eq!(outcome_code(outcome), 0);
        assert!(err.is_empty());
        let unit_path = env.systemd_unit_path();
        assert_eq!(
            out,
            format!(
                "  Wrote {}\n  Enabled linger for user jakob\n  Service jait-gateway installed and enabled\n\n  Run 'jait daemon start' to start the gateway.\n",
                unit_path.display()
            )
        );
        let unit = fs::read_to_string(&unit_path).unwrap();
        assert!(unit.starts_with("[Unit]\nDescription=Jait AI Gateway\n"));
        assert!(unit.contains("Environment=JAIT_UNIT=jait-gateway\n"));
        let commands = rt.commands();
        assert_eq!(commands[0].0, "whoami");
        assert_eq!(
            commands[1],
            (
                "loginctl".to_owned(),
                vec!["enable-linger".to_owned(), "jakob".to_owned()]
            )
        );
        assert_eq!(
            commands[2],
            (
                "systemctl".to_owned(),
                vec!["--user".to_owned(), "daemon-reload".to_owned()]
            )
        );
        assert_eq!(
            commands[3],
            (
                "systemctl".to_owned(),
                vec![
                    "--user".to_owned(),
                    "enable".to_owned(),
                    "jait-gateway".to_owned()
                ]
            )
        );

        let rt = MockRuntime::default();
        let (outcome, out, _) = run(&["daemon", "start"], &mut env, &rt);
        assert_eq!(outcome_code(outcome), 0);
        assert_eq!(out, "  jait-gateway started\n");

        let (outcome, out, _) = run(&["daemon", "uninstall"], &mut env, &rt);
        assert_eq!(outcome_code(outcome), 0);
        assert_eq!(out, format!("  Removed {}\n", unit_path.display()));
        assert!(!unit_path.exists());

        let (outcome, out, _) = run(&["daemon", "uninstall"], &mut env, &rt);
        assert_eq!(outcome_code(outcome), 0);
        assert_eq!(out, "  Service not installed.\n");
    }

    #[test]
    fn daemon_start_failure_reports_systemctl_detail() {
        let root = TempRoot::new("dfail");
        let mut env = host(&root, &[]);
        env.platform = "linux".to_owned();
        let rt = MockRuntime::default();
        rt.respond("systemctl", Some(1), "", "Failed to start\n");
        let (outcome, out, err) = run(&["daemon", "start"], &mut env, &rt);
        assert_eq!(outcome_code(outcome), 1);
        assert!(out.is_empty());
        assert_eq!(err, "systemctl --user start failed: Failed to start\n");
    }

    fn outcome_code(outcome: CliOutcome) -> i32 {
        match outcome {
            CliOutcome::Exit(code) => code,
            other => panic!("unexpected outcome: {other:?}"),
        }
    }
}
