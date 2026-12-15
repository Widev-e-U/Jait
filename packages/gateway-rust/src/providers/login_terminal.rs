//! PTY-backed provider login terminals, mirroring `providers/provider-login-terminal.ts`.
//!
//! `opencode auth login` is a full-screen TUI, so it needs a real terminal rather than
//! piped stdio: the gateway keeps the pty master, buffers the screen bytes for cursor
//! based reads, and forwards keystrokes and resizes from the web UI.
//!
//! Terminals are owned by the user who started the login. A terminal id is only
//! resolvable by its owner, so a leaked id cannot be read, driven or closed by another
//! user. Everything else here (output cap, the absolute login deadline, status
//! transitions) mirrors the reference implementation so the web UI behaves identically.

#[cfg(windows)]
use conpty_oxide::{
    ConPtyBackend, ExitStatus, PtyController, SessionOptions, Size,
    blocking::{Child, Command, OwnedWriteHalf},
};
use std::collections::HashMap;
#[cfg(unix)]
use std::fs::File;
use std::io::{Read, Write};
#[cfg(unix)]
use std::os::fd::{AsRawFd, FromRawFd, RawFd};
#[cfg(unix)]
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::PathBuf;
#[cfg(unix)]
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Screen bytes retained for cursor reads. The reference keeps 64 KiB.
pub const OUTPUT_LIMIT: usize = 64 * 1024;
/// A login is killed this long after it starts. This is an absolute deadline: polling or
/// resizing must not extend it, matching the reference's `setTimeout` at construction.
pub const LOGIN_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const REAPER_INTERVAL: Duration = Duration::from_secs(1);
const CLOSE_MESSAGE: &str = "OpenCode login was closed.";
const TIMEOUT_MESSAGE: &str = "OpenCode login timed out. Start a new login to try again.";

pub const STATUS_RUNNING: &str = "running";
pub const STATUS_COMPLETED: &str = "completed";
pub const STATUS_ERROR: &str = "error";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoginTerminalUpdate {
    pub output: String,
    pub cursor: usize,
    pub status: &'static str,
    pub message: Option<String>,
}

impl LoginTerminalUpdate {
    pub fn to_json(&self) -> serde_json::Value {
        let mut map = serde_json::Map::new();
        map.insert("output".into(), self.output.clone().into());
        map.insert("cursor".into(), self.cursor.into());
        map.insert("status".into(), self.status.into());
        if let Some(message) = &self.message {
            map.insert("message".into(), message.clone().into());
        }
        serde_json::Value::Object(map)
    }
}

/// Spawn inputs for one login terminal.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LoginSpec {
    pub label: String,
    pub command: String,
    pub args: Vec<String>,
    /// Environment entries to apply (`None` removes an inherited variable).
    pub env: Vec<(String, Option<String>)>,
    pub cwd: Option<PathBuf>,
    pub cols: u16,
    pub rows: u16,
}

#[derive(Clone, Debug)]
struct Screen {
    status: &'static str,
    message: Option<String>,
    data: Vec<u8>,
    cursor: usize,
}

impl Screen {
    fn new() -> Self {
        Self {
            status: STATUS_RUNNING,
            message: None,
            data: Vec::new(),
            cursor: 0,
        }
    }

    /// Append pty output, dropping the oldest bytes once the cap is reached. `cursor` is
    /// an absolute write position, so trimming the front has to advance it as well.
    fn append(&mut self, chunk: &[u8]) {
        if chunk.is_empty() || self.status != STATUS_RUNNING {
            return;
        }
        self.data.extend_from_slice(chunk);
        self.cursor += chunk.len();
        if self.data.len() > OUTPUT_LIMIT {
            let drop = self.data.len() - OUTPUT_LIMIT;
            self.data.drain(..drop);
        }
    }

    /// Slice the buffer for a cursor based read. `None` means "everything retained".
    fn slice_from(&self, cursor: Option<usize>) -> String {
        let start = match cursor {
            None => 0,
            Some(cursor) => {
                let base = self.cursor.saturating_sub(self.data.len());
                cursor.saturating_sub(base).min(self.data.len())
            }
        };
        String::from_utf8_lossy(&self.data[start..]).into_owned()
    }

    fn update(&self, cursor: Option<usize>) -> LoginTerminalUpdate {
        LoginTerminalUpdate {
            output: self.slice_from(cursor),
            cursor: self.cursor,
            status: self.status,
            message: self.message.clone(),
        }
    }
}

struct TerminalInput {
    #[cfg(unix)]
    writer: File,
    #[cfg(windows)]
    writer: OwnedWriteHalf,
    #[cfg(windows)]
    controller: PtyController,
}

/// One running login. Cloning the `Arc` is how the route handlers reach it.
pub struct LoginTerminal {
    id: String,
    provider_id: String,
    owner: String,
    label: String,
    input: Mutex<TerminalInput>,
    child: Mutex<Option<Child>>,
    #[cfg(unix)]
    reaped: tokio::sync::watch::Sender<Option<bool>>,
    screen: Mutex<Screen>,
    started_at: Mutex<Instant>,
    settled: Mutex<bool>,
    /// Set once a finished login has been announced over the websocket, so a UI that
    /// polls for the final screen does not trigger repeated `provider.auth.changed`
    /// events (the Node route keeps the same per-terminal flag).
    reported: Mutex<bool>,
}

impl std::fmt::Debug for LoginTerminal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LoginTerminal")
            .field("id", &self.id)
            .field("provider_id", &self.provider_id)
            .field("label", &self.label)
            .finish_non_exhaustive()
    }
}

impl LoginTerminal {
    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn label(&self) -> &str {
        &self.label
    }

    /// Read the buffered screen. `cursor` is the value the caller got last time, so a
    /// completed read-only poll returns just the new bytes. Reading does not extend the
    /// login deadline; the reference timer is fixed when the terminal is created.
    pub fn read(&self, cursor: Option<usize>) -> LoginTerminalUpdate {
        self.screen.lock().unwrap().update(cursor)
    }

    /// Status without reading the screen; used by the cleanup sweep.
    #[cfg(test)]
    fn snapshot(&self) -> LoginTerminalUpdate {
        let screen = self.screen.lock().unwrap();
        LoginTerminalUpdate {
            output: String::new(),
            cursor: screen.cursor,
            status: screen.status,
            message: screen.message.clone(),
        }
    }

    pub fn is_running(&self) -> bool {
        self.screen.lock().unwrap().status == STATUS_RUNNING
    }

    /// Send keystrokes to the login TUI. Input to a finished login is ignored, matching
    /// the reference (`write` returns false once the terminal is no longer running).
    pub fn write(&self, data: &str) -> bool {
        if data.is_empty() || !self.is_running() {
            return false;
        }
        let mut input = self.input.lock().unwrap();
        input.writer.write_all(data.as_bytes()).is_ok() && input.writer.flush().is_ok()
    }

    /// Forward a terminal resize to the pty while the login is still running.
    pub fn resize(&self, cols: u16, rows: u16) -> bool {
        if cols == 0 || rows == 0 || !self.is_running() {
            return false;
        }
        let input = self.input.lock().unwrap();
        #[cfg(unix)]
        {
            set_window_size(input.writer.as_raw_fd(), cols, rows).is_ok()
        }
        #[cfg(windows)]
        {
            Size::try_new(cols, rows)
                .and_then(|size| input.controller.resize(size))
                .is_ok()
        }
    }

    /// Claim the completion announcement. Returns true exactly once per terminal, so the
    /// caller broadcasts `provider.auth.changed` a single time no matter how often the
    /// finished screen is polled.
    pub fn mark_reported(&self) -> bool {
        let mut reported = self.reported.lock().unwrap();
        if *reported {
            false
        } else {
            *reported = true;
            true
        }
    }

    /// Kill the login process (and its process group) and mark the terminal closed.
    pub fn close(self: &Arc<Self>) {
        self.finish(STATUS_ERROR, Some(CLOSE_MESSAGE.into()), true);
        self.clear_output();
    }

    fn clear_output(&self) {
        self.screen.lock().unwrap().data.clear();
    }

    #[cfg(unix)]
    fn wait_after_eof(&self) -> Option<ExitStatus> {
        // A process can close its PTY before exiting. Keep the handle accessible
        // to close() and account removal until wait actually succeeds.
        loop {
            {
                let mut slot = self.child.lock().unwrap();
                let child = slot.as_mut()?;
                match child.try_wait() {
                    Ok(None) => {}
                    Ok(Some(status)) => {
                        slot.take();
                        self.reaped.send_replace(Some(true));
                        return Some(status);
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => {
                        self.reaped.send_replace(Some(false));
                        return None;
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn finish(&self, status: &'static str, message: Option<String>, kill: bool) {
        {
            let mut settled = self.settled.lock().unwrap();
            if *settled {
                return;
            }
            *settled = true;
        }
        if kill && let Some(mut child) = self.child.lock().unwrap().take() {
            #[cfg(unix)]
            {
                kill_process_group(child.id());
                let _ = child.kill();
                self.reaped.send_replace(Some(child.wait().is_ok()));
            }
            #[cfg(windows)]
            if child.kill().is_ok() {
                let _ = child.wait();
            }
        }
        let mut screen = self.screen.lock().unwrap();
        screen.status = status;
        screen.message = message;
    }
}

#[cfg(unix)]
fn kill_process_group(pid: u32) {
    // The login runs in its own session (see `pre_exec`), so a negative pid reaches the
    // whole group and cannot touch the gateway.
    unsafe {
        libc::kill(-(pid as i32), libc::SIGKILL);
        libc::kill(pid as i32, libc::SIGKILL);
    }
}

#[cfg(unix)]
fn set_window_size(fd: RawFd, cols: u16, rows: u16) -> std::io::Result<()> {
    let size = libc::winsize {
        ws_row: rows,
        ws_col: cols,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    let rc = unsafe { libc::ioctl(fd, libc::TIOCSWINSZ, &size) };
    if rc != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(unix)]
fn open_pty(cols: u16, rows: u16) -> Result<(File, File), String> {
    unsafe {
        let master = libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC);
        if master < 0 {
            return Err(format!(
                "open login pty failed: {}",
                std::io::Error::last_os_error()
            ));
        }
        if libc::grantpt(master) != 0 || libc::unlockpt(master) != 0 {
            let err = std::io::Error::last_os_error();
            libc::close(master);
            return Err(format!("prepare login pty failed: {err}"));
        }
        let name = libc::ptsname(master);
        if name.is_null() {
            let err = std::io::Error::last_os_error();
            libc::close(master);
            return Err(format!("resolve login pty slave failed: {err}"));
        }
        let slave = libc::open(name, libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC);
        if slave < 0 {
            let err = std::io::Error::last_os_error();
            libc::close(master);
            return Err(format!("open login pty slave failed: {err}"));
        }
        let master = File::from_raw_fd(master);
        if let Err(err) = set_window_size(master.as_raw_fd(), cols.max(20), rows.max(5)) {
            libc::close(slave);
            return Err(format!("size login pty failed: {err}"));
        }
        Ok((master, File::from_raw_fd(slave)))
    }
}

fn login_command(spec: &LoginSpec) -> Command {
    let mut command = Command::new(&spec.command);
    command.args(&spec.args);
    for (key, value) in &spec.env {
        match value {
            Some(value) => {
                command.env(key, value);
            }
            None => {
                command.env_remove(key);
            }
        }
    }
    if let Some(cwd) = &spec.cwd {
        command.current_dir(cwd);
    }
    command
}

#[cfg(unix)]
fn spawn_login(
    spec: &LoginSpec,
    account_command: Option<Command>,
) -> Result<(TerminalInput, Child, File), String> {
    let (reader, slave) = open_pty(spec.cols, spec.rows)?;
    let writer = reader
        .try_clone()
        .map_err(|err| format!("clone login pty failed: {err}"))?;
    let stdin = slave
        .try_clone()
        .map_err(|err| format!("dup login stdin failed: {err}"))?;
    let stdout = slave
        .try_clone()
        .map_err(|err| format!("dup login stdout failed: {err}"))?;
    let mut command = account_command.unwrap_or_else(|| login_command(spec));
    command
        .stdin(Stdio::from(stdin))
        .stdout(Stdio::from(stdout))
        .stderr(Stdio::from(slave));
    unsafe {
        command.pre_exec(|| {
            // Own session so the pty is the controlling terminal and Ctrl+C or the
            // gateway's own process group cannot reach the login process.
            if libc::setsid() < 0 || libc::ioctl(0, libc::TIOCSCTTY, 0) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let child = command
        .spawn()
        .map_err(|err| format!("failed to start login command: {err}"))?;
    Ok((TerminalInput { writer }, child, reader))
}

#[cfg(windows)]
fn spawn_login(
    spec: &LoginSpec,
) -> Result<(TerminalInput, Child, conpty_oxide::blocking::OwnedReadHalf), String> {
    let size = Size::try_new(spec.cols.max(20), spec.rows.max(5))
        .map_err(|err| format!("size login pty failed: {err}"))?;
    let backend = ConPtyBackend::system().map_err(|err| format!("open login pty failed: {err}"))?;
    // Managed sessions put the child in a kill-on-close Job before it runs.
    let session = login_command(spec)
        .spawn_with(SessionOptions::new().size(size).backend(backend))
        .map_err(|err| format!("failed to start login command: {err}"))?
        .into_parts();
    let input = TerminalInput {
        writer: session.input,
        controller: session.controller,
    };
    Ok((input, session.child, session.output))
}

fn failed_exit_message(status: ExitStatus) -> String {
    #[cfg(unix)]
    {
        match status.code() {
            Some(code) => format!("OpenCode login ended with exit code {code}."),
            None => format!(
                "OpenCode login ended with signal {}.",
                status.signal().unwrap_or(0)
            ),
        }
    }
    #[cfg(windows)]
    {
        format!("OpenCode login ended with exit code {}.", status.code())
    }
}

/// Registry of live login terminals, one per process. Ownership is checked on every
/// lookup, so the store is safe to share with all routes.
pub struct LoginTerminals {
    terminals: Mutex<HashMap<String, Arc<LoginTerminal>>>,
    sequence: AtomicU64,
}

impl Default for LoginTerminals {
    fn default() -> Self {
        Self {
            terminals: Mutex::new(HashMap::new()),
            sequence: AtomicU64::new(0),
        }
    }
}

impl LoginTerminals {
    /// Process-wide store. Providers spawn terminals before the HTTP layer is involved,
    /// so a single registry is simpler and equivalent to the per-provider map in Node.
    pub fn global() -> &'static LoginTerminals {
        static STORE: OnceLock<LoginTerminals> = OnceLock::new();
        let store = STORE.get_or_init(LoginTerminals::default);
        Self::ensure_reaper(store);
        store
    }

    /// One reaper per process. `sweep()` on `start` alone would leave an abandoned login
    /// running forever when nobody opens another login, unlike the reference timer.
    fn ensure_reaper(store: &'static LoginTerminals) {
        static STARTED: OnceLock<()> = OnceLock::new();
        STARTED.get_or_init(|| {
            let _ = std::thread::Builder::new()
                .name("login-timeout".into())
                .spawn(move || {
                    loop {
                        std::thread::sleep(REAPER_INTERVAL);
                        store.sweep();
                    }
                });
        });
    }

    /// Start a login terminal for `owner` and return its id.
    pub fn start(&self, provider_id: &str, owner: &str, spec: LoginSpec) -> Result<String, String> {
        self.start_scoped(provider_id, owner, spec, None)
    }

    pub(super) fn start_scoped(
        &self,
        provider_id: &str,
        owner: &str,
        spec: LoginSpec,
        account: Option<&super::account_process::AccountScope>,
    ) -> Result<String, String> {
        if spec.command.trim().is_empty() {
            return Err("Login command is empty.".into());
        }
        self.sweep();
        #[cfg(unix)]
        let (command, guard) = if let Some(scope) = account {
            let prepared = scope.prepare_auth(
                &spec.command,
                &spec.args,
                &spec.env,
                super::provider_isolation::AgentIsolationKind::Terminal,
            )?;
            (Some(prepared.command.into_std()), Some(prepared.guard))
        } else {
            (None, None)
        };
        #[cfg(unix)]
        let (input, child, mut output) = spawn_login(&spec, command)?;
        #[cfg(windows)]
        if account.is_some() {
            return Err("Private login terminals require an isolated account launcher".into());
        }
        #[cfg(windows)]
        let (input, child, mut output) = spawn_login(&spec)?;

        let id = format!(
            "login-{}-{}",
            provider_id,
            self.sequence.fetch_add(1, Ordering::Relaxed) + 1
        );
        let terminal = Arc::new(LoginTerminal {
            id: id.clone(),
            provider_id: provider_id.to_string(),
            owner: owner.to_string(),
            label: spec.label,
            input: Mutex::new(input),
            child: Mutex::new(Some(child)),
            #[cfg(unix)]
            reaped: tokio::sync::watch::channel(None).0,
            screen: Mutex::new(Screen::new()),
            started_at: Mutex::new(Instant::now()),
            settled: Mutex::new(false),
            reported: Mutex::new(false),
        });
        self.terminals
            .lock()
            .unwrap()
            .insert(id.clone(), Arc::clone(&terminal));

        #[cfg(unix)]
        if let Some(guard) = guard {
            let terminal = terminal.clone();
            let mut reaped = terminal.reaped.subscribe();
            tokio::spawn(async move {
                let closing = guard.closing();
                let close = tokio::select! {
                    _ = closing.wait_cancelled() => true,
                    _ = reaped.wait_for(Option::is_some) => false,
                };
                if close {
                    let _ = tokio::task::spawn_blocking(move || terminal.close()).await;
                }
                let complete = reaped
                    .wait_for(Option::is_some)
                    .await
                    .is_ok_and(|value| *value == Some(true));
                guard.finish(complete).await;
            });
        }

        // Pump pty output into the screen buffer until the login exits.
        let reader = {
            let terminal = Arc::clone(&terminal);
            std::thread::Builder::new()
                .name(format!("login-pty-{id}"))
                .spawn(move || {
                    let mut chunk = [0u8; 8192];
                    loop {
                        match output.read(&mut chunk) {
                            Ok(0) => break,
                            Ok(read) => {
                                let mut screen = terminal.screen.lock().unwrap();
                                screen.append(&chunk[..read]);
                            }
                            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                            Err(_) => break,
                        }
                    }
                    #[cfg(unix)]
                    let exit = terminal.wait_after_eof();
                    #[cfg(windows)]
                    let exit = terminal
                        .child
                        .lock()
                        .unwrap()
                        .as_mut()
                        .and_then(|child| child.wait().ok());
                    let (status, message) = match exit {
                        Some(status) if status.success() => (STATUS_COMPLETED, None),
                        Some(status) => (STATUS_ERROR, Some(failed_exit_message(status))),
                        None => (
                            STATUS_ERROR,
                            Some("OpenCode login ended with exit code unknown.".into()),
                        ),
                    };
                    terminal.finish(status, message, false);
                })
                .map_err(|err| format!("start login reader failed: {err}"))
        };
        if let Err(err) = reader {
            terminal.close();
            self.terminals.lock().unwrap().remove(&id);
            return Err(err);
        }
        Ok(id)
    }

    /// Resolve a terminal for its owner. Another user's id is indistinguishable from a
    /// missing one.
    pub fn get(
        &self,
        provider_id: &str,
        owner: &str,
        terminal_id: &str,
    ) -> Option<Arc<LoginTerminal>> {
        let terminal = self.terminals.lock().unwrap().get(terminal_id).cloned()?;
        if terminal.provider_id != provider_id || terminal.owner != owner {
            return None;
        }
        Some(terminal)
    }

    /// Drop a terminal from the store. The caller closes it first; removing the entry
    /// makes later reads indistinguishable from an unknown id, matching the Node route
    /// deleting its ownership record on `DELETE`.
    pub fn remove(&self, terminal_id: &str) -> Option<Arc<LoginTerminal>> {
        self.terminals.lock().unwrap().remove(terminal_id)
    }

    /// Drop terminals that finished long enough ago, or whose absolute login deadline
    /// has passed.
    pub fn sweep(&self) {
        let expired: Vec<Arc<LoginTerminal>> = {
            let terminals = self.terminals.lock().unwrap();
            terminals
                .values()
                .filter(|terminal| {
                    let started = terminal.started_at.lock().unwrap();
                    terminal.is_running() && started.elapsed() >= LOGIN_TIMEOUT
                })
                .cloned()
                .collect()
        };
        for terminal in expired {
            terminal.finish(STATUS_ERROR, Some(TIMEOUT_MESSAGE.to_string()), true);
            terminal.clear_output();
        }
    }

    /// Remove every terminal that is no longer running. Called after a completion has
    /// been reported so the next login starts clean.
    pub fn retain_running(&self) {
        let mut terminals = self.terminals.lock().unwrap();
        terminals.retain(|_, terminal| terminal.is_running());
    }

    /// Kill every login terminal. Used by shutdown and tests.
    pub fn shutdown_all(&self) {
        let terminals: Vec<Arc<LoginTerminal>> = {
            let terminals = self.terminals.lock().unwrap();
            terminals.values().cloned().collect()
        };
        for terminal in terminals {
            terminal.close();
        }
        self.terminals.lock().unwrap().clear();
    }

    pub fn len(&self) -> usize {
        self.terminals.lock().unwrap().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl Drop for LoginTerminals {
    fn drop(&mut self) {
        let terminals = std::mem::take(&mut *self.terminals.lock().unwrap());
        for terminal in terminals.into_values() {
            terminal.close();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screen_reads_only_bytes_after_the_cursor() {
        let mut screen = Screen::new();
        screen.append(b"hello ");
        let first = screen.update(None);
        assert_eq!(first.output, "hello ");
        assert_eq!(first.cursor, 6);
        assert_eq!(first.status, STATUS_RUNNING);
        screen.append(b"world");
        assert_eq!(screen.update(Some(first.cursor)).output, "world");
        assert_eq!(screen.update(Some(6)).output, "world");
        assert_eq!(screen.update(Some(999)).output, "");
    }

    #[test]
    fn screen_trims_old_output_and_keeps_the_cursor_absolute() {
        let mut screen = Screen::new();
        screen.append(&vec![b'x'; OUTPUT_LIMIT]);
        screen.append(b"tail");
        assert_eq!(screen.data.len(), OUTPUT_LIMIT);
        assert_eq!(screen.cursor, OUTPUT_LIMIT + 4);
        let tail = screen.update(Some(OUTPUT_LIMIT));
        assert_eq!(tail.output, "tail");
        // Four bytes were discarded. Older cursors clamp to the retained start.
        assert_eq!(screen.update(Some(3)).output.len(), OUTPUT_LIMIT);
        assert_eq!(screen.update(Some(10)).output.len(), OUTPUT_LIMIT - 6);
    }

    #[test]
    fn finished_terminal_reports_status_and_message() {
        let mut screen = Screen::new();
        screen.append(b"screen");
        screen.status = STATUS_ERROR;
        screen.message = Some("OpenCode login ended with exit code 1.".into());
        screen.append(b"late");
        let update = screen.update(None);
        assert_eq!(update.status, STATUS_ERROR);
        assert_eq!(update.output, "screen");
        assert_eq!(
            update.message.as_deref(),
            Some("OpenCode login ended with exit code 1.")
        );
    }

    #[test]
    fn update_json_omits_missing_message() {
        let update = LoginTerminalUpdate {
            output: "hi".into(),
            cursor: 2,
            status: STATUS_COMPLETED,
            message: None,
        };
        let json = update.to_json();
        assert_eq!(json["cursor"], 2);
        assert_eq!(json["status"], "completed");
        assert!(json.get("message").is_none());
    }

    fn store() -> LoginTerminals {
        LoginTerminals::default()
    }

    #[cfg(unix)]
    fn spec() -> LoginSpec {
        LoginSpec {
            label: "OpenCode".into(),
            command: "/bin/sh".into(),
            args: vec![
                "-c".into(),
                "read line; printf 'got:%s' \"$line\"; exit 0".into(),
            ],
            env: Vec::new(),
            cwd: None,
            cols: 80,
            rows: 24,
        }
    }

    #[cfg(windows)]
    const LOGIN_CHILD_ENV: &str = "JAIT_TEST_OPENCODE_LOGIN_CHILD";
    #[cfg(windows)]
    const LOGIN_CHILD_READY: &str = "jait-login-ready";

    #[cfg(windows)]
    fn spec() -> LoginSpec {
        let (_, module) = module_path!().split_once("::").unwrap();
        LoginSpec {
            label: "OpenCode".into(),
            command: std::env::current_exe()
                .unwrap()
                .to_string_lossy()
                .into_owned(),
            args: vec![
                "--exact".into(),
                format!("{module}::windows_login_child_fixture"),
                "--nocapture".into(),
            ],
            env: vec![(LOGIN_CHILD_ENV.into(), Some("1".into()))],
            cols: 80,
            rows: 24,
            ..LoginSpec::default()
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_login_child_fixture() {
        if std::env::var(LOGIN_CHILD_ENV).as_deref() != Ok("1") {
            return;
        }
        println!("{LOGIN_CHILD_READY}");
        std::io::stdout().flush().unwrap();
        let mut line = String::new();
        std::io::stdin().read_line(&mut line).unwrap();
        println!("jait-login-received:{}", line.trim_end());
        std::io::stdout().flush().unwrap();
        std::process::exit(7);
    }

    fn wait_for_status(terminal: &Arc<LoginTerminal>, want: &str) {
        for _ in 0..200 {
            if terminal.snapshot().status == want {
                return;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        panic!("terminal never reached {want}: {:?}", terminal.snapshot());
    }

    #[cfg(unix)]
    #[test]
    fn start_write_and_complete_through_a_real_pty() {
        let store = store();
        let id = store.start("opencode", "user-1", spec()).expect("start");
        let terminal = store.get("opencode", "user-1", &id).expect("owned");
        assert!(terminal.is_running());
        assert!(terminal.write("hello\n"));
        wait_for_status(&terminal, STATUS_COMPLETED);
        let update = terminal.read(None);
        assert!(update.output.contains("got:hello"), "{:?}", update);
        assert_eq!(update.message, None);
        store.shutdown_all();
        assert!(store.is_empty());
    }

    #[test]
    fn foreign_users_and_providers_cannot_reach_a_terminal() {
        let store = store();
        let id = store.start("opencode", "user-1", spec()).expect("start");
        assert!(store.get("opencode", "user-2", &id).is_none());
        assert!(store.get("claude", "user-1", &id).is_none());
        assert!(store.get("opencode", "user-1", &id).is_some());
        store.shutdown_all();
    }

    #[cfg(unix)]
    #[test]
    fn close_kills_the_login_and_ignores_later_input() {
        let store = store();
        let id = store
            .start(
                "opencode",
                "user-1",
                LoginSpec {
                    args: vec!["-c".into(), "sleep 30".into()],
                    ..spec()
                },
            )
            .expect("start");
        let terminal = store.get("opencode", "user-1", &id).expect("owned");
        assert!(terminal.is_running());
        terminal.close();
        assert!(!terminal.is_running());
        assert!(!terminal.write("ignored\n"));
        assert!(!terminal.resize(120, 40));
        let update = terminal.read(None);
        assert_eq!(update.output, "");
        assert_eq!(
            update.message.as_deref(),
            Some("OpenCode login was closed.")
        );
        store.shutdown_all();
    }

    #[cfg(unix)]
    #[test]
    fn sweep_times_out_login_after_absolute_deadline() {
        let store = store();
        let id = store
            .start(
                "opencode",
                "user-1",
                LoginSpec {
                    args: vec!["-c".into(), "sleep 30".into()],
                    ..spec()
                },
            )
            .expect("start");
        let terminal = store.get("opencode", "user-1", &id).expect("owned");
        *terminal.started_at.lock().unwrap() = Instant::now() - LOGIN_TIMEOUT;
        // A poll at the deadline must not reset the clock as the old idle timer did.
        assert_eq!(terminal.read(None).status, STATUS_RUNNING);
        store.sweep();
        assert!(!terminal.is_running());
        let update = terminal.read(None);
        assert_eq!(update.output, "");
        assert_eq!(update.message.as_deref(), Some(TIMEOUT_MESSAGE));
        store.shutdown_all();
    }

    #[cfg(unix)]
    #[test]
    fn nonzero_exit_uses_the_reference_message() {
        let store = store();
        let id = store
            .start(
                "opencode",
                "user-1",
                LoginSpec {
                    args: vec!["-c".into(), "exit 7".into()],
                    ..spec()
                },
            )
            .expect("start");
        let terminal = store.get("opencode", "user-1", &id).expect("owned");
        wait_for_status(&terminal, STATUS_ERROR);
        assert_eq!(
            terminal.read(None).message.as_deref(),
            Some("OpenCode login ended with exit code 7.")
        );
        store.shutdown_all();
    }

    #[cfg(windows)]
    #[test]
    fn windows_conpty_forwards_input_resize_and_exit() {
        let store = store();
        let id = store.start("opencode", "user-1", spec()).expect("start");
        let terminal = store.get("opencode", "user-1", &id).expect("owned");
        for _ in 0..200 {
            if terminal.read(None).output.contains(LOGIN_CHILD_READY) || !terminal.is_running() {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        let ready = terminal.read(None);
        assert!(ready.output.contains(LOGIN_CHILD_READY), "{ready:?}");
        assert!(terminal.resize(120, 40));
        assert!(terminal.write("hello\r"));
        wait_for_status(&terminal, STATUS_ERROR);
        let final_update = terminal.read(Some(ready.cursor));
        assert!(
            final_update.output.contains("jait-login-received:hello"),
            "{final_update:?}"
        );
        assert_eq!(
            final_update.message.as_deref(),
            Some("OpenCode login ended with exit code 7.")
        );
    }

    #[test]
    fn empty_command_is_rejected() {
        let store = store();
        let err = store
            .start(
                "opencode",
                "user-1",
                LoginSpec {
                    command: "  ".into(),
                    ..spec()
                },
            )
            .expect_err("rejected");
        assert!(err.contains("empty"), "{err}");
        assert!(store.is_empty());
    }
}
