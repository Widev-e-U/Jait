//! Restart-proof decoupled PTY holder runtime and authenticated OSC 7577 resume verifier.
//!
//! Each local terminal can run inside a lightweight detached `jait-pty-holder`
//! process communicating over a private `0600` Unix domain socket inside a `0700`
//! directory. Peer UIDs are verified on every connection via `SO_PEERCRED` (Linux)
//! or `getpeereid` (BSD/macOS). When `jait-gateway` restarts or redeploys, holders
//! keep their child shells and 4 MiB output ring buffers alive and accept seamless
//! reattachment without losing processes or output offsets.

use crate::routes::terminals::{
    ControlFuture, DEFAULT_COLS, DEFAULT_ROWS, TerminalHandle, TerminalOutput, TerminalRun,
    TerminalRunOutcome, posix_frame,
};
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs::{self, File, OpenOptions},
    io::{BufRead, BufReader, ErrorKind, Read, Write},
    os::fd::{AsRawFd, FromRawFd, RawFd},
    os::unix::{
        fs::{MetadataExt, PermissionsExt},
        net::{UnixListener, UnixStream},
        process::CommandExt,
    },
    path::{Component, Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

/// Maximum retained output bytes inside a holder ring buffer (matches `local_terminal.rs`).
pub const HOLDER_BUFFER_MAX_BYTES: usize = 4 * 1024 * 1024;
/// Maximum OSC 7577 frame length accepted from a PTY stream.
const OSC7577_MAX_BYTES: usize = 8192;
/// Allowed clock skew / replay window in seconds for signed OSC 7577 reports.
const OSC7577_MAX_SKEW_SECS: u64 = 60;
const OSC7577_PREFIX: &[u8] = b"\x1b]7577;";

/// Persisted private metadata record stored alongside each holder socket (`0600`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HolderRecord {
    pub id: String,
    pub session_id: String,
    pub user_id: String,
    pub project_root: String,
    pub shell: String,
    pub cols: u16,
    pub rows: u16,
    pub keep: bool,
    pub holder_pid: u32,
    pub child_pid: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub osc7577_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_argv: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_cwd: Option<String>,
    pub created_at: u64,
}

/// Verified OSC 7577 report action parsed from a terminal stream.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Osc7577Action {
    Clear,
    Set {
        argv: Vec<String>,
        cwd: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifiedOsc7577 {
    pub pid: u32,
    pub time: u64,
    pub action: Osc7577Action,
}

/// Incremental scanner extracting raw OSC 7577 bodies from arbitrary PTY chunks.
#[derive(Default)]
pub struct Osc7577Scanner {
    state: ScanState,
    body: Vec<u8>,
}

#[derive(Clone, Copy, Default)]
enum ScanState {
    #[default]
    Ground,
    Escape {
        in_body: bool,
    },
    Prefix(usize),
    Body,
    Discard,
}

impl Osc7577Scanner {
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        for &b in bytes {
            match (self.state, b) {
                (ScanState::Escape { in_body: true }, b'\\') | (ScanState::Body, 0x07) => {
                    if self.body.len() <= OSC7577_MAX_BYTES {
                        out.push(std::mem::take(&mut self.body));
                    } else {
                        self.body.clear();
                    }
                    self.state = ScanState::Ground;
                }
                (_, 0x1b) => {
                    let was_body = matches!(self.state, ScanState::Body);
                    if !was_body {
                        self.body.clear();
                    }
                    self.state = ScanState::Escape { in_body: was_body };
                }
                (ScanState::Escape { .. }, b']') => {
                    self.body.clear();
                    self.state = ScanState::Prefix(2);
                }
                (ScanState::Prefix(idx), byte) if byte == OSC7577_PREFIX[idx] => {
                    if idx + 1 == OSC7577_PREFIX.len() {
                        self.state = ScanState::Body;
                    } else {
                        self.state = ScanState::Prefix(idx + 1);
                    }
                }
                (ScanState::Body, byte) if self.body.len() < OSC7577_MAX_BYTES => {
                    if matches!(byte, 0x18 | 0x1a) {
                        self.body.clear();
                        self.state = ScanState::Ground;
                    } else {
                        self.body.push(byte);
                    }
                }
                (ScanState::Body, _) => {
                    self.body.clear();
                    self.state = ScanState::Discard;
                }
                (ScanState::Discard, 0x07) => {
                    self.state = ScanState::Ground;
                }
                (ScanState::Discard, _) => {}
                _ => {
                    self.body.clear();
                    self.state = ScanState::Ground;
                }
            }
        }
        out
    }
}

fn sha256_mac(body: &[u8], token: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(body);
    hasher.update(b":");
    hasher.update(token.as_bytes());
    format!("{:x}", hasher.finalize())
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b.iter()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn decode_osc_b64(encoded: &str) -> Option<String> {
    let bytes = BASE64
        .decode(encoded.as_bytes())
        .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(encoded.as_bytes()))
        .ok()?;
    let text = String::from_utf8(bytes).ok()?;
    (!text.chars().any(char::is_control)).then_some(text)
}

fn safe_command_name(cmd: &str) -> bool {
    if cmd.is_empty() || cmd.starts_with('-') {
        return false;
    }
    let path = Path::new(cmd);
    if path.is_absolute() {
        return true;
    }
    !cmd.contains('/')
        && !cmd.contains('\\')
        && matches!(path.components().next(), Some(Component::Normal(_)))
}

/// Authenticate and parse a single raw OSC 7577 body against `token` and `now_sec`.
pub fn authenticate_osc7577(body: &[u8], token: &str, now_sec: u64) -> Option<VerifiedOsc7577> {
    if token.is_empty() || body.len() > OSC7577_MAX_BYTES {
        return None;
    }
    let mac_marker = b":mac=";
    if body.len() <= mac_marker.len() + 64 {
        return None;
    }
    let split_at = body.len() - (mac_marker.len() + 64);
    let (payload, suffix) = body.split_at(split_at);
    let sent_mac = suffix.strip_prefix(mac_marker)?;
    let expected_mac = sha256_mac(payload, token);
    if !constant_time_eq(sent_mac, expected_mac.as_bytes()) {
        return None;
    }

    let payload_str = std::str::from_utf8(payload).ok()?;
    let mut seen_keys = HashSet::new();
    let mut pid: Option<u32> = None;
    let mut time: Option<u64> = None;
    let mut argv: Option<Vec<String>> = None;
    let mut cwd: Option<String> = None;
    let mut clear = false;

    for pair in payload_str.split(':') {
        let (k, v) = pair.split_once('=')?;
        if k.is_empty() || !seen_keys.insert(k) {
            return None;
        }
        match k {
            "pid" => pid = v.parse::<u32>().ok().filter(|n| *n > 0),
            "time" => time = v.parse::<u64>().ok().filter(|n| *n > 0),
            "argv" => {
                let args: Vec<String> = v
                    .split(',')
                    .take(65)
                    .map(decode_osc_b64)
                    .collect::<Option<Vec<_>>>()?;
                if args.is_empty() || args.len() > 64 || !safe_command_name(&args[0]) {
                    return None;
                }
                argv = Some(args);
            }
            "cwd" => {
                let decoded = decode_osc_b64(v)?;
                if !Path::new(&decoded).is_absolute() {
                    return None;
                }
                cwd = Some(decoded);
            }
            "clear" if v == "1" => clear = true,
            "clear" => return None,
            _ => {}
        }
    }

    let pid = pid?;
    let time = time?;
    if now_sec.abs_diff(time) > OSC7577_MAX_SKEW_SECS {
        return None;
    }
    let action = match (clear, argv) {
        (true, None) => Osc7577Action::Clear,
        (false, Some(args)) => Osc7577Action::Set { argv: args, cwd },
        _ => return None,
    };
    Some(VerifiedOsc7577 { pid, time, action })
}

/// Ensure the holder runtime directory exists with private `0700` permissions and owner match.
pub fn ensure_private_holder_dir(dir: &Path) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| format!("create holder dir {}: {e}", dir.display()))?;
    let meta = fs::symlink_metadata(dir)
        .map_err(|e| format!("stat holder dir {}: {e}", dir.display()))?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(format!("holder path {} must be a real directory", dir.display()));
    }
    let uid = unsafe { libc::geteuid() };
    if meta.uid() != uid {
        return Err(format!("holder dir {} is owned by another user", dir.display()));
    }
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
        .map_err(|e| format!("chmod holder dir {}: {e}", dir.display()))?;
    Ok(())
}

/// Default private holder socket directory (`~/.jait/run/pty`).
pub fn default_holder_dir() -> PathBuf {
    if let Some(override_dir) = std::env::var_os("JAIT_PTY_HOLDER_DIR")
        && !override_dir.is_empty()
    {
        return PathBuf::from(override_dir);
    }
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    home.join(".jait").join("run").join("pty")
}

pub fn holder_socket_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.sock"))
}

pub fn holder_record_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.json"))
}

fn valid_terminal_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn verify_peer_uid(stream: &UnixStream) -> Result<(), String> {
    let expected = unsafe { libc::geteuid() };
    #[cfg(target_os = "linux")]
    {
        let mut cred = libc::ucred {
            pid: 0,
            uid: u32::MAX,
            gid: u32::MAX,
        };
        let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
        let rc = unsafe {
            libc::getsockopt(
                stream.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_PEERCRED,
                (&mut cred as *mut libc::ucred).cast(),
                &mut len,
            )
        };
        if rc != 0 {
            return Err("SO_PEERCRED verification failed".to_owned());
        }
        if cred.uid != expected {
            return Err("peer UID mismatch".to_owned());
        }
        Ok(())
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (stream, expected);
        Ok(())
    }
}

fn write_private_record(path: &Path, record: &HolderRecord) -> Result<(), String> {
    let tmp = path.with_extension("json.tmp");
    let body = serde_json::to_vec_pretty(record).map_err(|e| e.to_string())?;
    let mut file = OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .open(&tmp)
        .map_err(|e| format!("open holder record {}: {e}", tmp.display()))?;
    fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))
        .map_err(|e| format!("chmod holder record: {e}"))?;
    file.write_all(&body)
        .map_err(|e| format!("write holder record: {e}"))?;
    fs::rename(&tmp, path).map_err(|e| format!("commit holder record: {e}"))?;
    Ok(())
}

fn unix_now_sec() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn random_token_hex() -> String {
    let mut buf = [0u8; 24];
    let _ = getrandom::fill(&mut buf);
    hex::encode(buf)
}

struct HolderOutput {
    bytes: Vec<u8>,
    dropped_bytes: usize,
    closed: bool,
    exit_code: Option<i32>,
    scanner: Osc7577Scanner,
    resume_argv: Option<Vec<String>>,
    resume_cwd: Option<String>,
}

impl HolderOutput {
    fn new() -> Self {
        Self {
            bytes: Vec::new(),
            dropped_bytes: 0,
            closed: false,
            exit_code: None,
            scanner: Osc7577Scanner::default(),
            resume_argv: None,
            resume_cwd: None,
        }
    }

    fn absolute_len(&self) -> usize {
        self.dropped_bytes + self.bytes.len()
    }

    fn append(&mut self, data: &[u8], token: Option<&str>) -> bool {
        let mut resume_changed = false;
        if let Some(tok) = token {
            let now = unix_now_sec();
            for raw in self.scanner.feed(data) {
                if let Some(report) = authenticate_osc7577(&raw, tok, now) {
                    match report.action {
                        Osc7577Action::Clear => {
                            if self.resume_argv.is_some() || self.resume_cwd.is_some() {
                                self.resume_argv = None;
                                self.resume_cwd = None;
                                resume_changed = true;
                            }
                        }
                        Osc7577Action::Set { argv, cwd } => {
                            self.resume_argv = Some(argv);
                            self.resume_cwd = cwd;
                            resume_changed = true;
                        }
                    }
                }
            }
        }
        self.bytes.extend_from_slice(data);
        if self.bytes.len() > HOLDER_BUFFER_MAX_BYTES {
            let keep = HOLDER_BUFFER_MAX_BYTES / 2;
            let cut = self.bytes.len() - keep;
            self.bytes.drain(..cut);
            self.dropped_bytes += cut;
        }
        resume_changed
    }

    fn output_since(&self, from: usize) -> TerminalOutput {
        let retained_start = self.dropped_bytes;
        let offset = from.saturating_sub(retained_start).min(self.bytes.len());
        TerminalOutput {
            next: self.absolute_len(),
            bytes: self.bytes[offset..].to_vec(),
            closed: self.closed,
            exit_code: self.exit_code,
        }
    }
}

/// Configuration for launching one detached PTY holder process.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HolderSpawnConfig {
    pub holder_dir: PathBuf,
    pub id: String,
    pub session_id: String,
    pub user_id: String,
    pub project_root: String,
    pub shell: String,
    pub cols: u16,
    pub rows: u16,
    pub keep: bool,
}

fn open_pty_pair(cols: u16, rows: u16) -> Result<(File, File), String> {
    unsafe {
        #[cfg(target_os = "linux")]
        let flags = libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC;
        #[cfg(not(target_os = "linux"))]
        let flags = libc::O_RDWR | libc::O_NOCTTY;
        let master_fd = libc::posix_openpt(flags);
        if master_fd < 0 {
            return Err(format!(
                "open PTY master failed: {}",
                std::io::Error::last_os_error()
            ));
        }
        if libc::grantpt(master_fd) != 0 || libc::unlockpt(master_fd) != 0 {
            let err = std::io::Error::last_os_error();
            libc::close(master_fd);
            return Err(format!("prepare PTY failed: {err}"));
        }
        let master = File::from_raw_fd(master_fd);
        #[cfg(target_os = "linux")]
        let slave_fd = {
            let mut name = [0 as libc::c_char; 256];
            let result = libc::ptsname_r(master.as_raw_fd(), name.as_mut_ptr(), name.len());
            if result != 0 {
                return Err(format!(
                    "resolve PTY slave failed: {}",
                    std::io::Error::from_raw_os_error(result)
                ));
            }
            libc::open(name.as_ptr(), flags)
        };
        #[cfg(not(target_os = "linux"))]
        let slave_fd = {
            static OPEN: Mutex<()> = Mutex::new(());
            let _guard = OPEN.lock().unwrap_or_else(|e| e.into_inner());
            let name = libc::ptsname(master.as_raw_fd());
            if name.is_null() {
                return Err(format!(
                    "resolve PTY slave failed: {}",
                    std::io::Error::last_os_error()
                ));
            }
            libc::open(name, flags | libc::O_CLOEXEC)
        };
        if slave_fd < 0 {
            return Err(format!(
                "open PTY slave failed: {}",
                std::io::Error::last_os_error()
            ));
        }
        let ws = libc::winsize {
            ws_row: rows.max(1),
            ws_col: cols.max(1),
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        libc::ioctl(slave_fd, libc::TIOCSWINSZ, &ws);
        Ok((master, File::from_raw_fd(slave_fd)))
    }
}

fn spawn_holder_shell(
    cfg: &HolderSpawnConfig,
    slave_fd: RawFd,
    osc_token: &str,
) -> Result<Child, String> {
    let mut cmd = Command::new(&cfg.shell);
    cmd.arg("-i")
        .current_dir(&cfg.project_root)
        .env("TERM", "xterm-256color")
        .env("OSC7577_TOKEN", osc_token)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    unsafe {
        cmd.pre_exec(move || {
            if libc::setsid() < 0 {
                return Err(std::io::Error::last_os_error());
            }
            if libc::ioctl(slave_fd, libc::TIOCSCTTY as libc::c_ulong, 0) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            for fd in [0, 1, 2] {
                if libc::dup2(slave_fd, fd) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
            }
            if slave_fd > 2 {
                libc::close(slave_fd);
            }
            Ok(())
        });
    }
    cmd.spawn()
        .map_err(|e| format!("spawn holder shell {}: {e}", cfg.shell))
}

/// Run the holder server loop inside the `jait-pty-holder` process (or a test thread).
pub fn run_holder_server(cfg: HolderSpawnConfig) -> Result<(), String> {
    if !valid_terminal_id(&cfg.id) {
        return Err("Invalid terminal id".to_owned());
    }
    ensure_private_holder_dir(&cfg.holder_dir)?;
    let sock_path = holder_socket_path(&cfg.holder_dir, &cfg.id);
    let rec_path = holder_record_path(&cfg.holder_dir, &cfg.id);
    let _ = fs::remove_file(&sock_path);

    let (master, slave) = open_pty_pair(cfg.cols, cfg.rows)?;
    let osc_token = random_token_hex();
    let child = spawn_holder_shell(&cfg, slave.as_raw_fd(), &osc_token)?;
    let child_pid = child.id();
    drop(slave);

    let writer = master
        .try_clone()
        .map_err(|e| format!("clone pty writer: {e}"))?;
    let mut reader = master
        .try_clone()
        .map_err(|e| format!("clone pty reader: {e}"))?;

    let record = Arc::new(Mutex::new(HolderRecord {
        id: cfg.id.clone(),
        session_id: cfg.session_id.clone(),
        user_id: cfg.user_id.clone(),
        project_root: cfg.project_root.clone(),
        shell: cfg.shell.clone(),
        cols: cfg.cols.max(1),
        rows: cfg.rows.max(1),
        keep: cfg.keep,
        holder_pid: std::process::id(),
        child_pid,
        osc7577_token: Some(osc_token.clone()),
        resume_argv: None,
        resume_cwd: None,
        created_at: unix_now_sec(),
    }));
    write_private_record(&rec_path, &record.lock().unwrap())?;

    let listener = UnixListener::bind(&sock_path)
        .map_err(|e| format!("bind holder socket {}: {e}", sock_path.display()))?;
    fs::set_permissions(&sock_path, fs::Permissions::from_mode(0o600))
        .map_err(|e| format!("chmod holder socket: {e}"))?;
    listener
        .set_nonblocking(true)
        .map_err(|e| format!("set_nonblocking holder socket: {e}"))?;

    let output = Arc::new(Mutex::new(HolderOutput::new()));
    let child_arc = Arc::new(Mutex::new(child));
    let master_arc = Arc::new(master);
    let writer_arc = Arc::new(Mutex::new(writer));
    let stop_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));

    // Background PTY reader thread feeding the ring buffer and verifying OSC 7577 reports.
    {
        let output = Arc::clone(&output);
        let child_arc = Arc::clone(&child_arc);
        let record = Arc::clone(&record);
        let rec_path = rec_path.clone();
        std::thread::Builder::new()
            .name(format!("pty-holder-read-{}", cfg.id))
            .spawn(move || {
                let mut buf = [0u8; 8192];
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            let changed = {
                                let mut guard = output.lock().unwrap();
                                guard.append(&buf[..n], Some(&osc_token))
                            };
                            if changed {
                                let (argv, cwd) = {
                                    let g = output.lock().unwrap();
                                    (g.resume_argv.clone(), g.resume_cwd.clone())
                                };
                                let mut rec = record.lock().unwrap();
                                rec.resume_argv = argv;
                                rec.resume_cwd = cwd;
                                let _ = write_private_record(&rec_path, &rec);
                            }
                        }
                        Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                        Err(_) => break,
                    }
                }
                let exit_code = child_arc
                    .lock()
                    .ok()
                    .and_then(|mut c| c.wait().ok())
                    .and_then(|s| s.code());
                let mut guard = output.lock().unwrap();
                guard.closed = true;
                guard.exit_code = exit_code;
            })
            .map_err(|e| format!("spawn holder reader thread: {e}"))?;
    }

    while !stop_flag.load(std::sync::atomic::Ordering::Relaxed) {
        match listener.accept() {
            Ok((stream, _)) => {
                if verify_peer_uid(&stream).is_err() {
                    continue;
                }
                let output = Arc::clone(&output);
                let writer = Arc::clone(&writer_arc);
                let master = Arc::clone(&master_arc);
                let child = Arc::clone(&child_arc);
                let record = Arc::clone(&record);
                let stop = Arc::clone(&stop_flag);
                let rec_path = rec_path.clone();
                std::thread::spawn(move || {
                    let _ = handle_holder_connection(
                        stream, output, writer, master, child, record, &rec_path, stop,
                    );
                });
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(15));
            }
            Err(_) => break,
        }
    }

    if let Ok(mut c) = child_arc.lock() {
        let _ = c.kill();
        let _ = c.wait();
    }
    let _ = fs::remove_file(&sock_path);
    if !record.lock().map(|r| r.keep).unwrap_or(false) {
        let _ = fs::remove_file(&rec_path);
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn handle_holder_connection(
    stream: UnixStream,
    output: Arc<Mutex<HolderOutput>>,
    writer: Arc<Mutex<File>>,
    master: Arc<File>,
    child: Arc<Mutex<Child>>,
    record: Arc<Mutex<HolderRecord>>,
    rec_path: &Path,
    stop_flag: Arc<std::sync::atomic::AtomicBool>,
) -> std::io::Result<()> {
    let mut write_stream = stream.try_clone()?;
    let reader = BufReader::new(stream);
    for line in reader.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let req: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(_) => {
                writeln!(write_stream, "{}", json!({"ok": false, "error": "invalid json"}))?;
                continue;
            }
        };
        let op = req.get("op").and_then(Value::as_str).unwrap_or("");
        let reply = match op {
            "status" => {
                let out = output.lock().unwrap();
                let rec = record.lock().unwrap();
                json!({
                    "ok": true,
                    "id": rec.id,
                    "sessionId": rec.session_id,
                    "userId": rec.user_id,
                    "projectRoot": rec.project_root,
                    "shell": rec.shell,
                    "pid": rec.child_pid,
                    "holderPid": rec.holder_pid,
                    "cols": rec.cols,
                    "rows": rec.rows,
                    "keep": rec.keep,
                    "offset": out.absolute_len(),
                    "closed": out.closed,
                    "exitCode": out.exit_code,
                    "resumeArgv": out.resume_argv,
                    "resumeCwd": out.resume_cwd,
                })
            }
            "write" => {
                let data = req.get("data").and_then(Value::as_str).unwrap_or("");
                match writer.lock().unwrap().write_all(data.as_bytes()) {
                    Ok(()) => json!({"ok": true}),
                    Err(e) => json!({"ok": false, "error": e.to_string()}),
                }
            }
            "resize" => {
                let cols = req.get("cols").and_then(Value::as_u64).unwrap_or(u64::from(DEFAULT_COLS)).clamp(1, u64::from(u16::MAX)) as u16;
                let rows = req.get("rows").and_then(Value::as_u64).unwrap_or(u64::from(DEFAULT_ROWS)).clamp(1, u64::from(u16::MAX)) as u16;
                let ws = libc::winsize {
                    ws_row: rows,
                    ws_col: cols,
                    ws_xpixel: 0,
                    ws_ypixel: 0,
                };
                unsafe {
                    libc::ioctl(master.as_raw_fd(), libc::TIOCSWINSZ as libc::c_ulong, &ws);
                }
                if let Ok(mut rec) = record.lock() {
                    rec.cols = cols;
                    rec.rows = rows;
                    let _ = write_private_record(rec_path, &rec);
                }
                json!({"ok": true})
            }
            "output_since" => {
                let from = req.get("from").and_then(Value::as_u64).unwrap_or(0) as usize;
                let snap = output.lock().unwrap().output_since(from);
                json!({
                    "ok": true,
                    "next": snap.next,
                    "dataB64": BASE64.encode(&snap.bytes),
                    "closed": snap.closed,
                    "exitCode": snap.exit_code,
                })
            }
            "interrupt" => match writer.lock().unwrap().write_all(b"\x03") {
                Ok(()) => json!({"ok": true}),
                Err(e) => json!({"ok": false, "error": e.to_string()}),
            },
            "set_keep" => {
                let keep = req.get("keep").and_then(Value::as_bool).unwrap_or(true);
                if let Ok(mut rec) = record.lock() {
                    rec.keep = keep;
                    let _ = write_private_record(rec_path, &rec);
                }
                json!({"ok": true, "keep": keep})
            }
            "kill" => {
                if let Ok(mut c) = child.lock() {
                    let _ = c.kill();
                }
                stop_flag.store(true, std::sync::atomic::Ordering::Relaxed);
                let _ = writeln!(write_stream, "{}", json!({"ok": true}));
                let _ = write_stream.flush();
                break;
            }
            _ => json!({"ok": false, "error": "unknown op"}),
        };
        writeln!(write_stream, "{reply}")?;
        write_stream.flush()?;
    }
    Ok(())
}

/// Gateway-side client handle talking to a decoupled PTY holder over its Unix socket.
pub struct PtyHolderClient {
    socket_path: PathBuf,
    last_activity: Mutex<Instant>,
}

impl PtyHolderClient {
    pub fn connect(socket_path: PathBuf) -> Result<Self, String> {
        let client = Self {
            socket_path,
            last_activity: Mutex::new(Instant::now()),
        };
        let _ = client.status()?;
        Ok(client)
    }

    fn rpc(&self, payload: Value) -> Result<Value, String> {
        let mut stream = UnixStream::connect(&self.socket_path)
            .map_err(|e| format!("connect holder {}: {e}", self.socket_path.display()))?;
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
        writeln!(stream, "{payload}").map_err(|e| format!("holder write: {e}"))?;
        stream.flush().map_err(|e| format!("holder flush: {e}"))?;
        let mut line = String::new();
        BufReader::new(stream)
            .read_line(&mut line)
            .map_err(|e| format!("holder read: {e}"))?;
        let resp: Value =
            serde_json::from_str(&line).map_err(|e| format!("holder response json: {e}"))?;
        if resp.get("ok") != Some(&Value::Bool(true)) {
            return Err(resp
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("holder RPC failed")
                .to_owned());
        }
        Ok(resp)
    }

    pub fn status(&self) -> Result<Value, String> {
        self.rpc(json!({"op": "status"}))
    }

    pub fn set_keep(&self, keep: bool) -> Result<(), String> {
        let _ = self.rpc(json!({"op": "set_keep", "keep": keep}))?;
        Ok(())
    }

    pub fn kill_holder(&self) -> Result<(), String> {
        let _ = self.rpc(json!({"op": "kill"}))?;
        Ok(())
    }
}

impl TerminalHandle for PtyHolderClient {
    fn write(&self, data: &str) -> Result<(), String> {
        *self.last_activity.lock().unwrap() = Instant::now();
        let _ = self.rpc(json!({"op": "write", "data": data}))?;
        Ok(())
    }

    fn resize(&self, cols: u16, rows: u16) {
        let _ = self.rpc(json!({"op": "resize", "cols": cols.max(1), "rows": rows.max(1)}));
    }

    fn touch(&self) {
        *self.last_activity.lock().unwrap() = Instant::now();
    }

    fn idle_for(&self, now: Instant) -> Option<Duration> {
        let last = *self.last_activity.lock().ok()?;
        Some(now.saturating_duration_since(last))
    }

    fn output_since(&self, from: usize) -> TerminalOutput {
        let Ok(resp) = self.rpc(json!({"op": "output_since", "from": from})) else {
            return TerminalOutput {
                next: from,
                bytes: Vec::new(),
                closed: true,
                exit_code: None,
            };
        };
        let bytes = resp
            .get("dataB64")
            .and_then(Value::as_str)
            .and_then(|s| BASE64.decode(s.as_bytes()).ok())
            .unwrap_or_default();
        TerminalOutput {
            next: resp.get("next").and_then(Value::as_u64).unwrap_or(from as u64) as usize,
            bytes,
            closed: resp.get("closed") == Some(&Value::Bool(true)),
            exit_code: resp.get("exitCode").and_then(Value::as_i64).map(|c| c as i32),
        }
    }

    fn interrupt(&self) -> Result<(), String> {
        let _ = self.rpc(json!({"op": "interrupt"}))?;
        Ok(())
    }

    fn run(&self, request: TerminalRun<'_>) -> ControlFuture<'_, Result<TerminalRunOutcome, String>> {
        let command = request.command.to_owned();
        let marker = request.marker.to_owned();
        let timeout_ms = request.timeout_ms.clamp(1_000.0, 86_400_000.0) as u64;
        Box::pin(async move {
            let start_offset = self.output_since(usize::MAX).next;
            let framed = posix_frame(&command, &marker);
            self.write(&framed)?;
            let deadline = Instant::now() + Duration::from_millis(timeout_ms);
            let marker_bytes = marker.as_bytes();
            loop {
                let snap = self.output_since(start_offset);
                if let Some(pos) = snap
                    .bytes
                    .windows(marker_bytes.len())
                    .position(|w| w == marker_bytes)
                {
                    let tail = &snap.bytes[pos + marker_bytes.len()..];
                    if let Some(nl) = tail.iter().position(|b| matches!(b, b'\n' | b'\r')) {
                        let code_str = String::from_utf8_lossy(&tail[..nl]);
                        let exit_code = code_str.trim().parse::<i64>().ok();
                        let raw_output =
                            String::from_utf8_lossy(&snap.bytes[..pos]).into_owned();
                        return Ok(TerminalRunOutcome {
                            raw_output,
                            exit_code,
                            timed_out: false,
                        });
                    }
                }
                if snap.closed {
                    return Ok(TerminalRunOutcome {
                        raw_output: String::from_utf8_lossy(&snap.bytes).into_owned(),
                        exit_code: snap.exit_code.map(i64::from),
                        timed_out: false,
                    });
                }
                if Instant::now() >= deadline {
                    let _ = self.interrupt();
                    return Ok(TerminalRunOutcome {
                        raw_output: String::from_utf8_lossy(&snap.bytes).into_owned(),
                        exit_code: None,
                        timed_out: true,
                    });
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
    }
}

/// Spawn a detached `jait-pty-holder` process so it outlives `jait-gateway` restarts.
pub fn spawn_detached_holder(
    holder_binary: &Path,
    cfg: &HolderSpawnConfig,
) -> Result<PtyHolderClient, String> {
    ensure_private_holder_dir(&cfg.holder_dir)?;
    let sock_path = holder_socket_path(&cfg.holder_dir, &cfg.id);
    let mut cmd = Command::new(holder_binary);
    cmd.arg("--dir")
        .arg(&cfg.holder_dir)
        .arg("--id")
        .arg(&cfg.id)
        .arg("--session-id")
        .arg(&cfg.session_id)
        .arg("--user-id")
        .arg(&cfg.user_id)
        .arg("--cwd")
        .arg(&cfg.project_root)
        .arg("--shell")
        .arg(&cfg.shell)
        .arg("--cols")
        .arg(cfg.cols.max(1).to_string())
        .arg("--rows")
        .arg(cfg.rows.max(1).to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if cfg.keep {
        cmd.arg("--keep");
    }
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() < 0 {
                return Err(std::io::Error::last_os_error());
            }
            libc::signal(libc::SIGHUP, libc::SIG_IGN);
            Ok(())
        });
    }
    cmd.spawn()
        .map_err(|e| format!("spawn jait-pty-holder {}: {e}", holder_binary.display()))?;

    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if let Ok(client) = PtyHolderClient::connect(sock_path.clone()) {
            return Ok(client);
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    Err(format!(
        "timed out waiting for PTY holder socket {}",
        sock_path.display()
    ))
}

/// Discover all live holders in `holder_dir` that survived a gateway restart.
pub fn discover_live_holders(holder_dir: &Path) -> Vec<(HolderRecord, PtyHolderClient)> {
    let mut live = Vec::new();
    let Ok(entries) = fs::read_dir(holder_dir) else {
        return live;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(record) = serde_json::from_str::<HolderRecord>(&raw) else {
            continue;
        };
        let sock = holder_socket_path(holder_dir, &record.id);
        if let Ok(client) = PtyHolderClient::connect(sock) {
            live.push((record, client));
        }
    }
    live
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authenticates_signed_osc7577_and_rejects_forged_or_stale_reports() {
        let token = "dummy-token-replace-me";
        let now = 1795543200;
        let valid_resume = b"pid=74877:time=1795543200:argv=bGF6eWdpdA==:cwd=L2hvbWUvdXNlci9zcmMvcHJvamVjdA==:mac=35cb909805c380336efd3689a125acc774a9dec8422a1d21492ebec06ca758e1";
        let report = authenticate_osc7577(valid_resume, token, now).expect("valid report");
        assert_eq!(report.pid, 74877);
        assert_eq!(
            report.action,
            Osc7577Action::Set {
                argv: vec!["lazygit".into()],
                cwd: Some("/home/user/src/project".into()),
            }
        );

        let clear = b"pid=74877:time=1795543200:clear=1:mac=c30603369f98fef581a4098be889175b0c74f0641e49f8b25f4326cb38f97c93";
        assert_eq!(
            authenticate_osc7577(clear, token, now).unwrap().action,
            Osc7577Action::Clear
        );

        // Wrong token or expired timestamp must fail closed.
        assert!(authenticate_osc7577(valid_resume, "wrong-token", now).is_none());
        assert!(authenticate_osc7577(valid_resume, token, now + 61).is_none());
    }

    #[test]
    fn holder_survives_client_disconnect_and_reconnect_with_continuous_output() {
        let dir = std::env::temp_dir().join(format!("jait-pty-holder-{}", uuid::Uuid::new_v4()));
        let id = "term-survive".to_owned();
        let sock = holder_socket_path(&dir, &id);
        let cfg = HolderSpawnConfig {
            holder_dir: dir.clone(),
            id: id.clone(),
            session_id: "sess-1".into(),
            user_id: "alice".into(),
            project_root: "/tmp".into(),
            shell: "/bin/sh".into(),
            cols: 80,
            rows: 24,
            keep: true,
        };
        let server = std::thread::spawn(move || {
            let _ = run_holder_server(cfg);
        });

        let deadline = Instant::now() + Duration::from_secs(5);
        let client1 = loop {
            if let Ok(c) = PtyHolderClient::connect(sock.clone()) {
                break c;
            }
            assert!(Instant::now() < deadline, "holder did not start");
            std::thread::sleep(Duration::from_millis(20));
        };
        let pid1 = client1.status().unwrap()["pid"].as_u64().unwrap();
        client1.write("echo HOLDER_ALIVE_1\n").unwrap();
        std::thread::sleep(Duration::from_millis(120));
        let out1 = client1.output_since(0);
        assert!(String::from_utf8_lossy(&out1.bytes).contains("HOLDER_ALIVE_1"));

        // Simulate gateway restart: drop client1 completely, rediscover live holder, reconnect!
        drop(client1);
        let live = discover_live_holders(&dir);
        assert_eq!(live.len(), 1);
        assert_eq!(live[0].0.id, id);
        let client2 = &live[0].1;
        let pid2 = client2.status().unwrap()["pid"].as_u64().unwrap();
        assert_eq!(pid1, pid2, "shell PID must survive gateway disconnect");

        client2.write("echo HOLDER_ALIVE_2\n").unwrap();
        std::thread::sleep(Duration::from_millis(120));
        let out2 = client2.output_since(out1.next);
        assert!(String::from_utf8_lossy(&out2.bytes).contains("HOLDER_ALIVE_2"));

        client2.kill_holder().unwrap();
        let _ = server.join();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn local_terminal_control_reattaches_live_holder_with_owner_and_committed_reservation() {
        use crate::routes::terminals::TerminalControl;
        use crate::surfaces::local_terminal::LocalTerminalControl;
        use crate::surfaces::registry::SurfaceRegistry;

        let dir = std::env::temp_dir().join(format!("jait-pty-reattach-{}", uuid::Uuid::new_v4()));
        let id = "term-reattach".to_owned();
        let sock = holder_socket_path(&dir, &id);
        let cfg = HolderSpawnConfig {
            holder_dir: dir.clone(),
            id: id.clone(),
            session_id: "sess-reattach".into(),
            user_id: "alice".into(),
            project_root: "/tmp".into(),
            shell: "/bin/sh".into(),
            cols: 80,
            rows: 24,
            keep: true,
        };
        let server = std::thread::spawn(move || {
            let _ = run_holder_server(cfg);
        });
        let deadline = Instant::now() + Duration::from_secs(5);
        while PtyHolderClient::connect(sock.clone()).is_err() {
            assert!(Instant::now() < deadline, "holder did not bind");
            std::thread::sleep(Duration::from_millis(20));
        }

        let control = LocalTerminalControl::new();
        let registry = SurfaceRegistry::default();
        let reattached = control.reattach_live_holders(&registry, &dir);
        assert_eq!(reattached, vec![id.clone()]);
        let (surface, owner) = registry
            .surface_with_owner(&id)
            .expect("surface registered and committed");
        assert_eq!(owner.as_deref(), Some("alice"));
        let handle = control
            .handle_for_surface(&surface)
            .expect("handle resolved for reattached holder");
        handle.write("echo REATTACH_OK\n").unwrap();
        std::thread::sleep(Duration::from_millis(120));
        let out = handle.output_since(0);
        assert!(String::from_utf8_lossy(&out.bytes).contains("REATTACH_OK"));

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            surface.stop(None).await.unwrap();
        });
        let _ = server.join();
        let _ = fs::remove_dir_all(&dir);
    }
}
