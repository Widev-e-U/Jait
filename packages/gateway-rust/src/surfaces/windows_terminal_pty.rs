//! Blocking transport for one local Windows terminal surface. The caller supplies
//! the authorized command. A separate reader drains output until the shell closes.
use super::registry::{
    Surface, SurfaceFuture, SurfaceRef, SurfaceRegistry, SurfaceResult, SurfaceSnapshot,
    SurfaceStartInput, SurfaceState,
};
use super::remote_terminal::{DEFAULT_PROMPT_TIMEOUT, SHELL_INTEGRATION_PROMPT_MARKER};
use crate::routes::terminals::{
    ControlFuture, DEFAULT_COLS, DEFAULT_ROWS, TERMINAL_KIND, TerminalControl, TerminalHandle,
    TerminalOutput, TerminalRun, TerminalRunOutcome, TerminalShell, TerminalSpawn, posix_frame,
    split_marker,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};
use tokio::sync::{Notify, watch};

use conpty_oxide::{
    ConPtyBackend, ExitStatus, PtyController, SessionOptions, Size,
    blocking::{Child, Command, OwnedWriteHalf},
};

const OUTPUT_BYTES: usize = 4 * 1024 * 1024;

/// Captured by the local terminal host before applying terminal-specific cwd or env.
/// The public selection key and the actual program are kept together so listing
/// and spawning use the same discovery result.
#[derive(Default)]
pub(super) struct WindowsShells(Vec<(crate::routes::terminals::TerminalShell, PathBuf)>);

impl WindowsShells {
    pub(super) fn from_host() -> Self {
        let search = std::env::var_os("PATH").unwrap_or_default();
        let dirs: Vec<_> = std::env::split_paths(&search).collect();
        let root = std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        let programs = std::env::var_os("ProgramFiles")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Program Files"));
        Self::discover(&dirs, &root, &programs, Path::is_file)
    }

    fn discover(
        dirs: &[PathBuf],
        root: &Path,
        programs: &Path,
        is_file: impl Fn(&Path) -> bool,
    ) -> Self {
        use crate::routes::terminals::TerminalShell;
        let mut shells = Vec::new();
        for (name, label, fallback) in [
            (
                "pwsh.exe",
                "pwsh",
                vec![
                    programs.join(r"PowerShell\7"),
                    programs.join(r"PowerShell\6"),
                ],
            ),
            (
                "powershell.exe",
                "powershell",
                vec![root.join(r"System32\WindowsPowerShell\v1.0")],
            ),
            ("cmd.exe", "cmd", vec![root.join("System32")]),
        ] {
            let program = dirs
                .iter()
                .chain(&fallback)
                .filter(|dir| dir.is_absolute())
                .map(|dir| dir.join(name))
                .find(|path| is_file(path));
            if let Some(program) = program {
                shells.push((TerminalShell::new(name, label), program));
            }
        }
        for key in [
            r"C:\Program Files\Git\bin\bash.exe",
            r"C:\Program Files (x86)\Git\bin\bash.exe",
        ] {
            let program = Path::new(key);
            if is_file(program) {
                shells.push((TerminalShell::new(key, "bash (Git)"), program.to_owned()));
                break;
            }
        }
        Self(shells)
    }

    pub(super) fn list(&self) -> Vec<crate::routes::terminals::TerminalShell> {
        self.0.iter().map(|(entry, _)| entry.clone()).collect()
    }

    pub(super) fn resolve(&self, requested: Option<&str>) -> io::Result<&Path> {
        let selected = self.0.iter().find(|(entry, path)| match requested {
            Some(key) => {
                entry.shell.eq_ignore_ascii_case(key)
                    || path.to_str().is_some_and(|p| p.eq_ignore_ascii_case(key))
            }
            None => matches!(entry.shell.as_str(), "pwsh.exe" | "powershell.exe"),
        });
        selected
            .map(|(_, path)| path.as_path())
            .ok_or_else(|| io::Error::other("Windows shell is unavailable on this host"))
    }
}

/// The host supplies its installed package and the executable resolved by the
/// terminal's shell selector. Neither path is taken from the terminal's cwd.
/// The caller configures the command environment before handing it to the PTY.
pub(super) fn powershell_command(shell: &Path, gateway_package: &Path) -> io::Result<Command> {
    let name = shell
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    if !shell.is_absolute()
        || !["powershell.exe", "pwsh.exe"]
            .iter()
            .any(|exe| name.eq_ignore_ascii_case(exe))
    {
        return Err(io::Error::other(
            "expected a resolved PowerShell executable",
        ));
    }
    if !gateway_package.is_absolute() {
        return Err(io::Error::other(
            "expected an absolute gateway package directory",
        ));
    }
    let root = gateway_package.canonicalize()?;
    let mut command = Command::new(shell);
    for tree in ["dist", "src"] {
        let hook = gateway_package
            .join(tree)
            .join("surfaces/shell-integration/pwsh.ps1");
        let resolved = match hook.canonicalize() {
            Ok(path) => path,
            Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
            Err(err) => return Err(err),
        };
        if !resolved.starts_with(&root) || !resolved.metadata()?.is_file() {
            return Err(io::Error::other("invalid gateway PowerShell hook"));
        }
        // Pass the installed file directly so PowerShell applies its normal
        // script policy, including any signature and origin information.
        command.args(["-NoExit", "-File"]).arg(hook);
        return Ok(command);
    }
    command.arg("-NoProfile");
    Ok(command)
}

/// Builds a Git Bash command with the trusted `bash.sh` shell-integration hook
/// when installed under `gateway_package`, keeping path resolution bound to the
/// host package root just like [`powershell_command`].
pub(super) fn git_bash_command(shell: &Path, gateway_package: &Path) -> io::Result<Command> {
    let name = shell
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    if !shell.is_absolute() || !name.eq_ignore_ascii_case("bash.exe") {
        return Err(io::Error::other("expected a resolved Git Bash executable"));
    }
    if !gateway_package.is_absolute() {
        return Err(io::Error::other(
            "expected an absolute gateway package directory",
        ));
    }
    let root = gateway_package.canonicalize()?;
    let mut command = Command::new(shell);
    for tree in ["dist", "src"] {
        let hook = gateway_package
            .join(tree)
            .join("surfaces/shell-integration/bash.sh");
        let resolved = match hook.canonicalize() {
            Ok(path) => path,
            Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
            Err(err) => return Err(err),
        };
        if !resolved.starts_with(&root) || !resolved.metadata()?.is_file() {
            return Err(io::Error::other("invalid gateway Bash hook"));
        }
        command.args(["--rcfile"]).arg(hook).arg("-i");
        return Ok(command);
    }
    command.arg("-i");
    Ok(command)
}

#[derive(Default)]
struct History {
    bytes: VecDeque<u8>,
    next: usize,
}

impl History {
    fn append(&mut self, data: &[u8]) {
        self.next = self.next.saturating_add(data.len());
        let data = &data[data.len().saturating_sub(OUTPUT_BYTES)..];
        let discard = self.bytes.len().saturating_sub(OUTPUT_BYTES - data.len());
        self.bytes.drain(..discard);
        self.bytes.extend(data);
    }

    fn since(&self, from: usize) -> TerminalOutput {
        let count = self.next.saturating_sub(from).min(self.bytes.len());
        TerminalOutput {
            bytes: self
                .bytes
                .range(self.bytes.len() - count..)
                .copied()
                .collect(),
            next: self.next,
            ..TerminalOutput::default()
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ReaderState {
    Starting,
    Ready,
    Eof,
    Failed,
}

impl ReaderState {
    fn closed(self) -> bool {
        matches!(self, Self::Eof | Self::Failed)
    }
}

/// Captures command output until the synthetic exit marker line completes,
/// keeping at most [`OUTPUT_BYTES`] bytes. Dropping the command future drops
/// the capture buffer immediately.
struct WindowsCommandCapture {
    marker: String,
    line_tail: Vec<u8>,
    bytes: VecDeque<u8>,
    code: Option<i64>,
}

impl WindowsCommandCapture {
    fn new(marker: String) -> Self {
        Self {
            marker,
            line_tail: Vec::new(),
            bytes: VecDeque::new(),
            code: None,
        }
    }

    fn append(&mut self, data: &[u8]) {
        if self.code.is_some() {
            return;
        }
        let limit = self.marker.len() + 21;
        let mut used = 0;
        for part in data.split_inclusive(|b| matches!(b, b'\r' | b'\n')) {
            used += part.len();
            let suffix = &part[part.len().saturating_sub(limit)..];
            let discard = self.line_tail.len().saturating_sub(limit - suffix.len());
            self.line_tail.drain(..discard);
            self.line_tail.extend_from_slice(suffix);
            if matches!(part.last(), Some(b'\r' | b'\n')) {
                self.code = complete_windows_marker(&self.line_tail, &self.marker);
                self.line_tail.clear();
                if self.code.is_some() {
                    break;
                }
            }
        }
        let tail = &data[used.saturating_sub(OUTPUT_BYTES)..used];
        let discard = self.bytes.len().saturating_sub(OUTPUT_BYTES - tail.len());
        self.bytes.drain(..discard);
        self.bytes.extend(tail);
    }

    fn outcome(&mut self, deadline_expired: bool) -> TerminalRunOutcome {
        TerminalRunOutcome {
            raw_output: String::from_utf8_lossy(self.bytes.make_contiguous()).into_owned(),
            exit_code: self.code,
            timed_out: deadline_expired && self.code.is_none(),
        }
    }
}

fn complete_windows_marker(raw: &[u8], marker: &str) -> Option<i64> {
    let needle = marker.as_bytes();
    if needle.is_empty() {
        return None;
    }
    let start = raw.windows(needle.len()).rposition(|w| w == needle)? + needle.len();
    let tail = &raw[start..];
    let end = tail.iter().position(|b| matches!(*b, b'\r' | b'\n'))?;
    std::str::from_utf8(&tail[..end]).ok()?.parse().ok()
}

fn frame_windows_command(shell: &str, command: &str, marker: &str) -> Result<String, String> {
    if crate::execution::shell_prompt::is_powershell_shell(shell) {
        let (first, last) = split_marker(marker);
        let body = STANDARD.encode(command.as_bytes());
        return Ok(format!(
            "$__jait_m='{first}'+'{last}'; . ([scriptblock]::Create([Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('{body}')))); $__jait_s=if ($?) {{0}} elseif ($null -ne $LASTEXITCODE) {{$LASTEXITCODE}} else {{1}}; Write-Output (\"`n\" + $__jait_m + $__jait_s)\r"
        ));
    }
    let file = shell.rsplit(['/', '\\']).next().unwrap_or_default();
    if matches!(
        file.to_ascii_lowercase().as_str(),
        "cmd" | "cmd.exe" | "fish" | "nu" | "nu.exe"
    ) {
        return Err("This shell supports interactive input but not command capture".into());
    }
    Ok(posix_frame(command, marker))
}

fn drain_output(
    mut reader: impl Read,
    history: Arc<Mutex<History>>,
    state: watch::Sender<ReaderState>,
    changed: Arc<Notify>,
    capture: Arc<Mutex<Weak<Mutex<WindowsCommandCapture>>>>,
) {
    let mut buffer = [0; 8192];
    let marker = SHELL_INTEGRATION_PROMPT_MARKER.as_bytes();
    let mut matched = 0;
    let terminal_state = loop {
        let count = match reader.read(&mut buffer) {
            Ok(0) => break ReaderState::Eof,
            Ok(count) => count,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break ReaderState::Failed,
        };
        let bytes = &buffer[..count];
        history
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .append(bytes);
        let active_capture = capture
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .upgrade();
        if let Some(active) = active_capture {
            active
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .append(bytes);
        }
        changed.notify_waiters();
        if matched < marker.len() {
            for &byte in bytes {
                // ESC appears only at the beginning of the prompt marker.
                if byte == marker[matched] {
                    matched += 1;
                } else {
                    matched = usize::from(byte == marker[0]);
                }
                if matched == marker.len() {
                    state.send_replace(ReaderState::Ready);
                    break;
                }
            }
        }
    };
    state.send_replace(terminal_state);
    changed.notify_waiters();
}

pub(super) struct WindowsTerminalPty {
    // Dropping the owner, including after a lost surface reservation, closes the Job.
    child: Mutex<Child>,
    input: Arc<Mutex<OwnedWriteHalf>>,
    controller: PtyController,
    dimensions: Mutex<(u16, u16)>,
    history: Arc<Mutex<History>>,
    reader_state: watch::Receiver<ReaderState>,
    changed: Arc<Notify>,
    command_capture: Arc<Mutex<Weak<Mutex<WindowsCommandCapture>>>>,
}

enum CommandFrame {
    Queued(Vec<u8>),
    Withdrawn,
    Submitted,
}

/// The execution owns this ticket until command cleanup. Dropping it also
/// withdraws a frame whose worker has not acquired the writer yet.
pub(super) struct CommandWriteTicket(Arc<Mutex<CommandFrame>>);

impl CommandWriteTicket {
    /// True means the worker can no longer deliver any of this frame. Once it
    /// has claimed the bytes, cancellation must settle the running command.
    pub(super) fn withdraw(&self) -> bool {
        let mut frame = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if matches!(*frame, CommandFrame::Submitted) {
            return false;
        }
        *frame = CommandFrame::Withdrawn;
        true
    }
}

impl Drop for CommandWriteTicket {
    fn drop(&mut self) {
        self.withdraw();
    }
}

impl WindowsTerminalPty {
    pub(super) fn spawn(command: &mut Command, cols: u16, rows: u16) -> Result<Self, String> {
        let size = Size::try_new(cols, rows).map_err(|e| format!("invalid terminal size: {e}"))?;
        let backend = ConPtyBackend::system().map_err(|e| format!("open Windows terminal: {e}"))?;
        let parts = command
            .spawn_with(SessionOptions::new().size(size).backend(backend))
            .map_err(|e| format!("start terminal shell: {e}"))?
            .into_parts();
        let history = Arc::new(Mutex::new(History::default()));
        let reader_history = Arc::clone(&history);
        let changed = Arc::new(Notify::new());
        let reader_changed = Arc::clone(&changed);
        let command_capture = Arc::new(Mutex::new(Weak::new()));
        let reader_capture = Arc::clone(&command_capture);
        let (state_tx, reader_state) = watch::channel(ReaderState::Starting);
        let owner = Self {
            child: Mutex::new(parts.child),
            input: Arc::new(Mutex::new(parts.input)),
            controller: parts.controller,
            dimensions: Mutex::new((cols, rows)),
            history,
            reader_state,
            changed,
            command_capture,
        };
        std::thread::Builder::new()
            .name("windows-terminal-output".into())
            .spawn(move || {
                drain_output(
                    parts.output,
                    reader_history,
                    state_tx,
                    reader_changed,
                    reader_capture,
                )
            })
            .map_err(|e| format!("start terminal output reader: {e}"))?;
        Ok(owner)
    }

    pub(super) async fn wait_for_prompt(&self) -> io::Result<()> {
        let mut state = self.reader_state.clone();
        let _ = tokio::time::timeout(
            DEFAULT_PROMPT_TIMEOUT,
            state.wait_for(|s| *s != ReaderState::Starting),
        )
        .await;
        if state.borrow().closed() || state.has_changed().is_err() {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "terminal output closed",
            ));
        }
        Ok(())
    }

    pub(super) fn output_since(&self, from: usize) -> TerminalOutput {
        let closed =
            self.reader_state.borrow().closed() || self.reader_state.has_changed().is_err();
        let mut output = self
            .history
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .since(from);
        output.closed = closed;
        if closed {
            output.exit_code = self
                .exit_status()
                .ok()
                .flatten()
                .map(|status| status.code() as i32);
        }
        output
    }

    /// The caller can cancel the ticket while a blocking worker waits to write.
    /// The closure targets this input half and never owns the shell's Job.
    pub(super) fn prepare_command_write(
        &self,
        bytes: Vec<u8>,
    ) -> (
        CommandWriteTicket,
        impl FnOnce() -> io::Result<()> + Send + 'static + use<>,
    ) {
        let writer = Arc::downgrade(&self.input);
        let frame = Arc::new(Mutex::new(CommandFrame::Queued(bytes)));
        let ticket = CommandWriteTicket(Arc::clone(&frame));
        let write = move || {
            let writer = writer.upgrade().ok_or_else(|| {
                io::Error::new(io::ErrorKind::BrokenPipe, "terminal writer closed")
            })?;
            let mut input = writer
                .lock()
                .map_err(|_| io::Error::other("terminal writer poisoned"))?;
            let bytes = {
                let mut frame = frame.lock().unwrap_or_else(|e| e.into_inner());
                let CommandFrame::Queued(bytes) = &mut *frame else {
                    return Err(io::Error::new(
                        io::ErrorKind::Interrupted,
                        "command input withdrawn",
                    ));
                };
                let bytes = std::mem::take(bytes);
                *frame = CommandFrame::Submitted;
                bytes
            };
            input.write_all(&bytes)?;
            input.flush()
        };
        (ticket, write)
    }

    pub(super) fn write(&self, bytes: &[u8]) -> io::Result<()> {
        let mut input = self
            .input
            .lock()
            .map_err(|_| io::Error::other("terminal writer poisoned"))?;
        input.write_all(bytes)?;
        input.flush()
    }

    pub(super) fn resize(&self, cols: u16, rows: u16) -> conpty_oxide::Result<()> {
        let mut size = self.dimensions.lock().unwrap_or_else(|e| e.into_inner());
        self.controller.resize(Size::try_new(cols, rows)?)?;
        *size = (cols, rows);
        Ok(())
    }

    pub(super) fn exit_status(&self) -> conpty_oxide::Result<Option<ExitStatus>> {
        self.child
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .try_wait()
    }

    /// Surface teardown takes only the process lock. A blocked input write must
    /// never prevent it. The output reader continues draining during this wait.
    pub(super) fn stop(&self) -> conpty_oxide::Result<ExitStatus> {
        let mut child = self.child.lock().unwrap_or_else(|e| e.into_inner());
        child.kill()?;
        child.wait()
    }
}

/// The registered object owns the PTY and its output. Routes resolve this
/// exact object after checking the registry owner.
pub(super) struct WindowsTerminalSurface {
    id: String,
    session_id: String,
    project_root: String,
    shell: String,
    pty: Arc<WindowsTerminalPty>,
}

impl WindowsTerminalSurface {
    pub(super) fn register(
        registry: &SurfaceRegistry,
        request: &TerminalSpawn<'_>,
        shell: String,
        pty: WindowsTerminalPty,
    ) -> SurfaceResult<Arc<Self>> {
        if !matches!(request.node_id, "" | "local") {
            return Err("Terminal runtime is only available on the local node".into());
        }
        let surface = Arc::new(Self {
            id: request.id.into(),
            session_id: request.session_id.into(),
            project_root: request.project_root.into(),
            shell,
            pty: Arc::new(pty),
        });
        if !registry.register_reserved_instance(request.id, request.reservation, surface.clone()) {
            return Err("Terminal registration was replaced".into());
        }
        Ok(surface)
    }

    pub(super) fn from_surface(surface: &SurfaceRef) -> Option<Arc<Self>> {
        let erased: Arc<dyn std::any::Any + Send + Sync> = surface.clone();
        erased.downcast::<Self>().ok()
    }

    pub(super) fn output_since(&self, from: usize) -> TerminalOutput {
        self.pty.output_since(from)
    }

    fn begin_capture(&self, marker: String) -> Result<Arc<Mutex<WindowsCommandCapture>>, String> {
        let mut slot = self
            .pty
            .command_capture
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if slot.upgrade().is_some() {
            return Err("Terminal already has an active command".into());
        }
        let capture = Arc::new(Mutex::new(WindowsCommandCapture::new(marker)));
        *slot = Arc::downgrade(&capture);
        Ok(capture)
    }

    async fn execute(
        &self,
        command: String,
        marker: String,
        timeout_ms: f64,
    ) -> Result<TerminalRunOutcome, String> {
        if self.state() != SurfaceState::Running {
            return Err("Windows terminal is not running".into());
        }
        self.pty
            .wait_for_prompt()
            .await
            .map_err(|e| e.to_string())?;
        let wire = frame_windows_command(&self.shell, &command, &marker)?;
        let capture = self.begin_capture(marker)?;
        let (_ticket, submit) = self.pty.prepare_command_write(wire.into_bytes());
        tokio::task::spawn_blocking(submit)
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
        let deadline = tokio::time::Instant::now()
            + std::time::Duration::from_millis(timeout_ms.clamp(1.0, 86_400_000.0) as u64);
        loop {
            let change = self.pty.changed.notified();
            let closed = self.pty.reader_state.borrow().closed()
                || self.pty.reader_state.has_changed().is_err()
                || matches!(self.state(), SurfaceState::Stopped | SurfaceState::Error);
            let expired = tokio::time::Instant::now() >= deadline;
            {
                let mut active = capture.lock().unwrap_or_else(|e| e.into_inner());
                if active.code.is_some() || closed || expired {
                    return Ok(active.outcome(expired && !closed));
                }
            }
            let _ = tokio::time::timeout_at(deadline, change).await;
        }
    }
}

impl TerminalHandle for WindowsTerminalSurface {
    fn write(&self, data: &str) -> Result<(), String> {
        if self.state() != SurfaceState::Running {
            return Err("Windows terminal is not running".into());
        }
        self.pty.write(data.as_bytes()).map_err(|e| e.to_string())
    }

    fn resize(&self, cols: u16, rows: u16) {
        let _ = self.pty.resize(cols, rows);
    }

    fn run(
        &self,
        request: TerminalRun<'_>,
    ) -> ControlFuture<'_, Result<TerminalRunOutcome, String>> {
        Box::pin(self.execute(
            request.command.to_owned(),
            request.marker.to_owned(),
            request.timeout_ms,
        ))
    }

    fn output_since(&self, from: usize) -> TerminalOutput {
        self.pty.output_since(from)
    }

    fn cancel_run(self: Arc<Self>) -> ControlFuture<'static, Result<(), String>> {
        Box::pin(async move { self.stop(Some("command cancelled".into())).await })
    }
}

/// Process-control plane for local Windows terminals. Discovers supported
/// shells once from the host environment and launches them with the authorized
/// project directory and trusted gateway hook root.
pub(crate) struct WindowsTerminalControl {
    shells: WindowsShells,
    gateway_package: PathBuf,
}

impl WindowsTerminalControl {
    pub(crate) fn new(gateway_package: PathBuf) -> Self {
        Self {
            shells: WindowsShells::from_host(),
            gateway_package,
        }
    }
}

impl TerminalControl for WindowsTerminalControl {
    fn spawn(
        &self,
        registry: &SurfaceRegistry,
        request: &TerminalSpawn<'_>,
    ) -> Result<Arc<dyn TerminalHandle>, String> {
        if !matches!(request.node_id, "" | "local") {
            return Err("Terminal runtime is only available on the local node".into());
        }
        let resolved = self
            .shells
            .resolve(request.shell)
            .map_err(|e| e.to_string())?;
        let shell_name = resolved
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        let mut command = if ["powershell.exe", "pwsh.exe"]
            .iter()
            .any(|exe| shell_name.eq_ignore_ascii_case(exe))
        {
            powershell_command(resolved, &self.gateway_package).map_err(|e| e.to_string())?
        } else if shell_name.eq_ignore_ascii_case("bash.exe") {
            git_bash_command(resolved, &self.gateway_package).map_err(|e| e.to_string())?
        } else {
            Command::new(resolved)
        };
        if !request.project_root.is_empty() {
            command.current_dir(request.project_root);
        }
        let cols = if request.cols == 0 {
            DEFAULT_COLS
        } else {
            request.cols
        };
        let rows = if request.rows == 0 {
            DEFAULT_ROWS
        } else {
            request.rows
        };
        let pty = WindowsTerminalPty::spawn(&mut command, cols, rows)?;
        let label = resolved.to_string_lossy().into_owned();
        let surface = WindowsTerminalSurface::register(registry, request, label, pty)?;
        Ok(surface)
    }

    fn handle_for_surface(&self, surface: &SurfaceRef) -> Option<Arc<dyn TerminalHandle>> {
        WindowsTerminalSurface::from_surface(surface)
            .map(|surface| surface as Arc<dyn TerminalHandle>)
    }

    fn shell_list(&self) -> Vec<TerminalShell> {
        self.shells.list()
    }
}

impl Surface for WindowsTerminalSurface {
    fn id(&self) -> &str {
        &self.id
    }
    fn kind(&self) -> &str {
        TERMINAL_KIND
    }
    fn session_id(&self) -> Option<String> {
        Some(self.session_id.clone())
    }
    fn state(&self) -> SurfaceState {
        match self.pty.exit_status() {
            Ok(None) => SurfaceState::Running,
            Ok(Some(_)) => SurfaceState::Stopped,
            Err(_) => SurfaceState::Error,
        }
    }
    fn start(&self, _input: SurfaceStartInput) -> SurfaceFuture<'_, ()> {
        Box::pin(async move {
            if self.state() == SurfaceState::Running {
                Ok(())
            } else {
                Err("Terminal has exited".into())
            }
        })
    }
    fn stop(&self, _reason: Option<String>) -> SurfaceFuture<'_, ()> {
        let pty = self.pty.clone();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || pty.stop().map(|_| ()).map_err(|e| e.to_string()))
                .await
                .map_err(|e| e.to_string())?
        })
    }
    fn snapshot(&self) -> SurfaceResult<SurfaceSnapshot> {
        let (cols, rows) = *self
            .pty
            .dimensions
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let mut metadata = serde_json::Map::new();
        metadata.insert("shell".into(), self.shell.clone().into());
        metadata.insert("cwd".into(), self.project_root.clone().into());
        metadata.insert("cols".into(), cols.into());
        metadata.insert("rows".into(), rows.into());
        Ok(SurfaceSnapshot {
            id: self.id.clone(),
            kind: TERMINAL_KIND.into(),
            state: self.state(),
            session_id: self.session_id.clone(),
            started_at: None,
            metadata,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{path::PathBuf, sync::mpsc, thread, time::Duration};

    fn terminal() -> (WindowsTerminalPty, watch::Receiver<ReaderState>) {
        let shells = WindowsShells::from_host();
        let shell = shells.resolve(Some("cmd.exe")).expect("registered shell");
        let terminal = WindowsTerminalPty::spawn(Command::new(shell).args(["/d", "/q"]), 80, 25)
            .expect("owned terminal");
        let state = terminal.reader_state.clone();
        (terminal, state)
    }

    async fn drained(mut state: watch::Receiver<ReaderState>) {
        let closed = tokio::time::timeout(Duration::from_secs(10), state.wait_for(|s| s.closed()))
            .await
            .expect("bounded terminal drain")
            .expect("reader published closure");
        assert_eq!(*closed, ReaderState::Eof);
    }

    #[test]
    fn windows_shell_selection_uses_only_host_discovery() {
        let custom = Path::new(r"D:\Tools\PowerShell\pwsh.exe");
        let stock = Path::new(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe");
        let ps7 = Path::new(r"C:\Program Files\PowerShell\7\pwsh.exe");
        let cmd = Path::new(r"C:\Windows\System32\cmd.exe");
        let git = Path::new(r"C:\Program Files\Git\bin\bash.exe");
        let dirs = [
            PathBuf::new(),
            PathBuf::from("."),
            PathBuf::from("bin"),
            custom.parent().unwrap().to_owned(),
        ];
        let discover = |dirs: &[PathBuf]| {
            WindowsShells::discover(
                dirs,
                Path::new(r"C:\Windows"),
                Path::new(r"C:\Program Files"),
                |p| {
                    assert!(p.is_absolute());
                    [custom, stock, ps7, cmd, git].contains(&p)
                },
            )
        };
        let shells = discover(&dirs);
        assert_eq!(shells.resolve(None).unwrap(), custom);
        assert_eq!(shells.resolve(Some("PWSH.EXE")).unwrap(), custom);
        assert_eq!(shells.resolve(custom.to_str()).unwrap(), custom);
        for key in [
            r"D:\checkout\pwsh.exe",
            r".\pwsh.exe",
            r"D:pwsh.exe",
            "bash.exe",
        ] {
            assert!(shells.resolve(Some(key)).is_err());
        }
        let sparse = discover(&[]);
        assert_eq!(sparse.resolve(None).unwrap(), ps7);
        for (key, path) in [
            ("powershell.exe", stock),
            ("cmd.exe", cmd),
            (git.to_str().unwrap(), git),
        ] {
            assert_eq!(sparse.resolve(Some(key)).unwrap(), path);
            assert!(sparse.list().iter().any(|e| e.shell == key));
        }
        assert!(WindowsShells::default().resolve(None).is_err());
    }

    #[test]
    fn powershell_hook_requires_host_resolved_paths() {
        let package = Path::new(env!("CARGO_MANIFEST_DIR"));
        assert!(powershell_command(Path::new("powershell.exe"), package).is_err());
        assert!(powershell_command(Path::new(r"C:\Windows\cmd.exe"), package).is_err());
        assert!(powershell_command(Path::new(r"C:\PowerShell\pwsh.exe"), Path::new(".")).is_err());
    }

    #[test]
    fn git_bash_hook_requires_host_resolved_paths() {
        let package = Path::new(env!("CARGO_MANIFEST_DIR"));
        assert!(git_bash_command(Path::new("bash.exe"), package).is_err());
        assert!(git_bash_command(Path::new(r"C:\Windows\cmd.exe"), package).is_err());
        assert!(
            git_bash_command(Path::new(r"C:\Program Files\Git\bin\bash.exe"), Path::new("."))
                .is_err()
        );
    }

    async fn assert_powershell_prompt(shell: &Path) {
        let package = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("packages directory")
            .join("gateway");
        let mut command = powershell_command(shell, &package).expect("gateway PowerShell command");
        let terminal = WindowsTerminalPty::spawn(&mut command, 80, 25).expect("owned PowerShell");
        let mut state = terminal.reader_state.clone();
        // Waiting for the state itself distinguishes a real prompt from the
        // deadline, which also allows the caller to submit its first command.
        let observed = tokio::time::timeout(
            DEFAULT_PROMPT_TIMEOUT,
            state.wait_for(|s| *s != ReaderState::Starting),
        )
        .await
        .expect("PowerShell emitted the prompt marker before fallback")
        .expect("reader still attached");
        assert_eq!(*observed, ReaderState::Ready);
        drop(observed);
        terminal.wait_for_prompt().await.expect("ready to write");
        terminal.write(b"exit 23\r").expect("first command");
        drained(state).await;
        assert_eq!(terminal.output_since(0).exit_code, Some(23));
    }

    #[tokio::test]
    async fn windows_powershell_51_emits_prompt_before_first_input() {
        let shells = WindowsShells::from_host();
        let shell = shells.resolve(Some("powershell.exe")).expect("registered shell");
        assert_powershell_prompt(shell).await;
    }

    #[tokio::test]
    #[ignore = "requires the Windows PowerShell 7 test image"]
    async fn windows_pwsh_7_emits_prompt_before_first_input() {
        let shells = WindowsShells::from_host();
        let shell = shells.resolve(Some("pwsh.exe")).expect("registered shell");
        assert_powershell_prompt(shell).await;
    }

    #[tokio::test]
    async fn windows_cmd_accepts_first_input_after_fallback() {
        let (terminal, state) = terminal();
        let started = tokio::time::Instant::now();
        terminal.wait_for_prompt().await.expect("open cmd terminal");
        assert!(started.elapsed() >= DEFAULT_PROMPT_TIMEOUT);
        assert_eq!(*state.borrow(), ReaderState::Starting);
        terminal.write(b"exit 17\r").expect("first command");
        drained(state).await;
        assert_eq!(terminal.output_since(0).exit_code, Some(17));
    }

    #[test]
    fn windows_output_keeps_absolute_byte_cursors_at_capacity() {
        let mut history = History::default();
        history.append(&vec![0xff; OUTPUT_BYTES]);
        history.append(b"end");
        let retained = history.since(0);
        assert_eq!(retained.bytes.len(), OUTPUT_BYTES);
        assert_eq!(retained.next, OUTPUT_BYTES + 3);
        assert_eq!(history.since(OUTPUT_BYTES - 1).bytes, b"\xffend");
        assert!(history.since(retained.next + 9).bytes.is_empty());
    }

    #[test]
    fn windows_reader_publishes_split_prompt_and_read_failure() {
        struct Script {
            call: usize,
            observer: watch::Receiver<ReaderState>,
        }
        impl Read for Script {
            fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
                self.call += 1;
                let chunk: &[u8] = match self.call {
                    1 => return Err(io::ErrorKind::Interrupted.into()),
                    2 => b"\x1b]6\x1b]63",
                    3 => {
                        assert_eq!(*self.observer.borrow(), ReaderState::Starting);
                        b"3;B\xff"
                    }
                    _ => {
                        assert_eq!(*self.observer.borrow(), ReaderState::Ready);
                        return Err(io::ErrorKind::BrokenPipe.into());
                    }
                };
                out[..chunk.len()].copy_from_slice(chunk);
                Ok(chunk.len())
            }
        }
        let (sender, state) = watch::channel(ReaderState::Starting);
        let history = Arc::new(Mutex::new(History::default()));
        let changed = Arc::new(Notify::new());
        let capture = Arc::new(Mutex::new(Weak::new()));
        drain_output(
            Script {
                call: 0,
                observer: state.clone(),
            },
            history.clone(),
            sender,
            changed,
            capture,
        );
        assert_eq!(*state.borrow(), ReaderState::Failed);
        assert_eq!(
            history.lock().unwrap().since(0).bytes,
            b"\x1b]6\x1b]633;B\xff"
        );
    }

    #[tokio::test]
    async fn windows_terminal_stop_is_independent_of_input_and_other_surfaces() {
        let (first, closed) = terminal();
        let (second, second_closed) = terminal();
        let first = Arc::new(first);
        let busy_input = first.input.lock().unwrap();
        let (tx, rx) = mpsc::channel();
        let stopping = Arc::clone(&first);
        thread::spawn(move || {
            let _ = tx.send(stopping.stop().map(|status| status.code()));
        });
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(10))
                .expect("stop bypasses writer")
                .unwrap(),
            1
        );
        drop(busy_input);
        drained(closed).await;
        assert!(second.exit_status().unwrap().is_none());
        second.resize(96, 32).unwrap();
        second.write(b"exit 7\r").unwrap();
        drained(second_closed).await;
        assert_eq!(second.stop().unwrap().code(), 7);
        let output = second.output_since(0);
        assert!(output.closed);
        assert_eq!(output.exit_code, Some(7));
        assert!(second.wait_for_prompt().await.is_err());
    }

    #[tokio::test]
    async fn windows_queued_command_can_be_withdrawn_before_shell_reuse() {
        let (terminal, closed) = terminal();
        let writer = terminal.input.lock().unwrap();
        let (ticket, submit) = terminal.prepare_command_write(b"exit 19\r".to_vec());
        let worker = thread::spawn(submit);
        assert!(ticket.withdraw());
        assert!(ticket.withdraw());
        drop(writer);
        assert_eq!(
            worker.join().unwrap().unwrap_err().kind(),
            io::ErrorKind::Interrupted
        );
        let (abandoned, submit) = terminal.prepare_command_write(b"exit 20\r".to_vec());
        drop(abandoned);
        assert_eq!(submit().unwrap_err().kind(), io::ErrorKind::Interrupted);
        let (fresh, submit) = terminal.prepare_command_write(b"exit 7\r".to_vec());
        tokio::task::spawn_blocking(submit).await.unwrap().unwrap();
        assert!(!fresh.withdraw());
        drained(closed).await;
        assert_eq!(terminal.output_since(0).exit_code, Some(7));
    }

    #[tokio::test]
    async fn windows_registered_surface_reads_its_own_output() {
        let registry = SurfaceRegistry::default();
        let token = registry.reserve_owner("term-test", "alice").unwrap();
        let request = TerminalSpawn {
            id: "term-test",
            reservation: &token,
            session_id: "session",
            project_root: "C:/project",
            cols: 80,
            rows: 25,
            shell: None,
            node_id: "",
        };
        let (first, closed) = terminal();
        let surface =
            WindowsTerminalSurface::register(&registry, &request, "cmd.exe".into(), first).unwrap();
        assert!(registry.finish_reservation(request.id, &token, false));
        let (registered, owner) = registry.surface_with_owner(request.id).unwrap();
        assert_eq!(owner.as_deref(), Some("alice"));
        let attached = WindowsTerminalSurface::from_surface(&registered).unwrap();
        assert!(Arc::ptr_eq(&surface, &attached));
        attached.pty.resize(100, 31).unwrap();
        let meta = registered.snapshot().unwrap().metadata;
        assert_eq!(meta["cols"], 100);
        assert_eq!(meta["rows"], 31);
        let from = attached.output_since(0).next;
        surface
            .pty
            .write(b"echo WINDOWS_READ_^OK\rexit 0\r")
            .unwrap();
        drained(closed).await;
        let tail = attached.output_since(from);
        assert!(tail.closed);
        assert!(String::from_utf8_lossy(&tail.bytes).contains("WINDOWS_READ_OK"));
        assert_eq!(tail.next, from + tail.bytes.len());
        assert!(attached.output_since(tail.next).bytes.is_empty());
    }

    #[tokio::test]
    async fn windows_stale_reservation_drops_only_the_unpublished_terminal() {
        let registry = SurfaceRegistry::default();
        let stale = registry.reserve_owner("term-test", "alice").unwrap();
        assert!(registry.finish_reservation("term-test", &stale, true));
        let current = registry.reserve_owner("term-test", "bob").unwrap();
        let request = TerminalSpawn {
            id: "term-test",
            reservation: &stale,
            session_id: "old-session",
            project_root: "C:/project",
            cols: 80,
            rows: 25,
            shell: None,
            node_id: "",
        };
        let (unpublished, closed) = terminal();
        assert!(
            WindowsTerminalSurface::register(&registry, &request, "cmd.exe".into(), unpublished)
                .is_err()
        );
        drained(closed).await;
        assert!(registry.surface("term-test").is_none());
        assert_eq!(registry.owner("term-test").as_deref(), Some("bob"));
        assert!(registry.finish_reservation("term-test", &current, true));
    }

    #[tokio::test]
    async fn windows_terminal_owner_drop_closes_unpublished_shell() {
        let (unpublished, closed) = terminal();
        drop(unpublished);
        drained(closed).await;
    }

    #[test]
    fn windows_command_framing_and_capture_handle_shells_and_split_markers() {
        let marker = "__JAIT_EXIT__42_deadbeef__";
        let ps = frame_windows_command("powershell.exe", "Write-Output 'hi'\n$x = 1", marker)
            .expect("powershell frame");
        assert!(ps.ends_with('\r'));
        assert!(!ps.contains('\n'));
        assert!(!ps.contains(marker));
        // $LASTEXITCODE = 0 (native success) is falsy; TS null-checks it.
        assert!(ps.contains("elseif ($null -ne $LASTEXITCODE)"), "{ps}");

        let git_bash =
            frame_windows_command(r"C:\Program Files\Git\bin\bash.exe", "echo hi", marker)
                .expect("git bash frame");
        assert!(!git_bash.contains(marker));

        assert!(frame_windows_command("cmd.exe", "echo hi", marker).is_err());

        let mut capture = WindowsCommandCapture::new(marker.to_owned());
        capture.append(b"line 1\r\n__JAIT_EXIT__42_");
        assert_eq!(capture.code, None);
        capture.append(b"deadbeef__0");
        assert_eq!(capture.code, None);
        capture.append(b"\r\nPS C:\\>");
        assert_eq!(capture.code, Some(0));
        let outcome = capture.outcome(false);
        assert_eq!(outcome.exit_code, Some(0));
        assert!(!outcome.timed_out);
        assert!(outcome.raw_output.contains("line 1"));
    }
}
