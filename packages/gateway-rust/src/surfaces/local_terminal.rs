//! PTY-backed terminal control for local surfaces.
//!
//! The desktop host owns real terminals (a persistent shell per surface). This
//! module provides the same shape on Linux/macOS: open a pseudo terminal, start
//! the user's shell as the session leader, and drive it by writing framed
//! commands followed by a synthetic exit marker. Nothing here fakes a shell: if
//! the PTY or the shell cannot be started, `spawn` fails instead of returning a
//! handle.
//!
//! Every shell belongs to this machine. A paired node can also forward
//! output to its authenticated primary, using a separate per-socket control.

pub(crate) const DEVICE_ENVIRONMENT: &[&str] = &[
    "PATH",
    "HOME",
    "USER",
    "LOGNAME",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "TZ",
    "TMPDIR",
    "XDG_RUNTIME_DIR",
    "DBUS_SESSION_BUS_ADDRESS",
];

use super::registry::{
    Surface, SurfaceFuture, SurfaceRef, SurfaceRegistry, SurfaceResult, SurfaceSnapshot,
    SurfaceStartInput, SurfaceState,
};
use crate::routes::terminals::{
    ControlFuture, DEFAULT_COLS, DEFAULT_ROWS, TERMINAL_KIND, TerminalControl, TerminalHandle,
    TerminalOutput, TerminalRun, TerminalRunOutcome, TerminalShell, TerminalSpawn, posix_frame,
};
use serde_json::{Map, json};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{ErrorKind, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, RawFd};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

/// How often a running command re-checks the PTY buffer.
const POLL_INTERVAL: Duration = Duration::from_millis(10);
/// Absolute upper bound on a single command, matching the route's 24h cap.
const MAX_TIMEOUT_MS: f64 = 86_400_000.0;
/// Largest chunk pulled from the PTY per read.
const READ_CHUNK: usize = 8 * 1024;
/// How long an interrupted job may take to exit before it is killed.
const INTERRUPT_GRACE: Duration = Duration::from_millis(500);

/// Shorter grace when the foreground job is the shell itself: this command's
/// background descendants sit in their own process groups, so Ctrl+C never
/// signals them and there is nothing to wait for beyond the shell abandoning
/// its wait builtin.
const BACKGROUND_DESCENDANT_GRACE: Duration = Duration::from_millis(100);

struct OutputBuffer {
    bytes: Vec<u8>,
    closed: bool,
    last_activity: Instant,
    active_operations: usize,
    stopping: bool,
}

impl Default for OutputBuffer {
    fn default() -> Self {
        Self {
            bytes: Vec::new(),
            closed: false,
            last_activity: Instant::now(),
            active_operations: 0,
            stopping: false,
        }
    }
}

/// Keeps admitted input and commands exempt from idle cleanup until completion.
struct ActiveOperation<'a>(&'a Mutex<OutputBuffer>);

impl Drop for ActiveOperation<'_> {
    fn drop(&mut self) {
        self.0.lock().expect("pty output").active_operations -= 1;
    }
}

/// Clears the descendant baseline recorded for the running command on drop,
/// so a later interrupt outside that command cannot inherit its exclusions.
struct CommandBaseline<'a>(&'a Mutex<Option<HashSet<i32>>>);

impl Drop for CommandBaseline<'_> {
    fn drop(&mut self) {
        *self.0.lock().expect("command baseline") = None;
    }
}

/// One attached shell plus the PTY master used to talk to it.
struct LocalTerminalHandle {
    writer: Mutex<File>,
    master: Arc<File>,
    child: Mutex<Option<Child>>,
    output: Arc<Mutex<OutputBuffer>>,
    size: Arc<Mutex<(u16, u16)>>,
    /// Shell-session descendant pids that already existed when the running
    /// command started; interrupt only targets processes spawned after it.
    command_baseline: Mutex<Option<HashSet<i32>>>,
    /// Killer thread started by the most recent interrupt. It waits out the
    /// grace period before killing, so a caller that must not leave
    /// descendants behind joins it through [`Self::settle`].
    pending_kill: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl LocalTerminalHandle {
    fn admit_operation(&self) -> Result<(ActiveOperation<'_>, usize), String> {
        let mut output = self.output.lock().expect("pty output");
        if output.stopping {
            return Err("terminal is stopping".to_owned());
        }
        output.active_operations += 1;
        output.last_activity = Instant::now();
        Ok((ActiveOperation(&self.output), output.bytes.len()))
    }

    fn claim_idle(&self, now: Instant, threshold: Duration) -> bool {
        let mut output = self.output.lock().expect("pty output");
        if output.stopping
            || output.active_operations != 0
            || now.saturating_duration_since(output.last_activity) < threshold
        {
            return false;
        }
        output.stopping = true;
        true
    }

    fn write_all(&self, data: &[u8]) -> Result<(), String> {
        let mut writer = self.writer.lock().map_err(|_| "terminal writer poisoned")?;
        writer
            .write_all(data)
            .and_then(|_| writer.flush())
            .map_err(|err| format!("write to terminal failed: {err}"))
    }

    fn snapshot_bytes(&self, from: usize) -> Vec<u8> {
        let output = self.output.lock().expect("pty output");
        output.bytes.get(from..).unwrap_or_default().to_vec()
    }

    fn output_closed(&self) -> bool {
        self.output.lock().expect("pty output").closed
    }

    fn shell_pid(&self) -> Option<i32> {
        self.child
            .lock()
            .ok()
            .and_then(|mut guard| {
                let child = guard.as_mut()?;
                child.try_wait().ok()?.is_none().then(|| child.id())
            })
            .and_then(|pid| i32::try_from(pid).ok())
    }

    /// Record the shell session's existing descendant pids before a command
    /// is framed, so interrupt can tell processes this command spawned
    /// from background jobs already running in the shared terminal.
    fn capture_command_baseline(&self) -> CommandBaseline<'_> {
        let baseline = session_descendant_pids(self.shell_pid());
        *self.command_baseline.lock().expect("command baseline") = Some(baseline);
        CommandBaseline(&self.command_baseline)
    }

    /// Kill everything this terminal's shell started, including jobs in other
    /// process groups. Used when the surface is stopped, which happens before
    /// tool-call cancellation and can leave an interrupt without a job to kill.
    #[cfg(target_os = "linux")]
    fn kill_session_descendants(&self) {
        let Some(shell) = self.shell_pid() else {
            return;
        };
        let procs = scan_proc();
        let Some(session) = procs
            .iter()
            .find(|proc| proc.pid == shell)
            .map(|proc| proc.session)
        else {
            return;
        };
        let snapshot: Vec<JobProcess> = session_descendant_pids(Some(shell))
            .into_iter()
            .map(|pid| JobProcess { pid, session })
            .collect();
        kill_snapshot_job_processes(&snapshot, Some(shell));
    }

    async fn execute(
        &self,
        command: String,
        marker: String,
        timeout_ms: f64,
    ) -> Result<TerminalRunOutcome, String> {
        let (_active, start) = self.admit_operation()?;
        let _baseline = self.capture_command_baseline();
        self.write_all(posix_frame(&command, &marker).as_bytes())?;

        let timeout_ms = if timeout_ms.is_finite() {
            timeout_ms.clamp(1.0, MAX_TIMEOUT_MS)
        } else {
            MAX_TIMEOUT_MS
        };
        let deadline = Instant::now() + Duration::from_millis(timeout_ms as u64);

        loop {
            let pending = self.snapshot_bytes(start);
            if let Some(exit_code) = parse_exit_marker(&pending, &marker) {
                return Ok(TerminalRunOutcome {
                    raw_output: String::from_utf8_lossy(&pending).into_owned(),
                    exit_code: Some(exit_code),
                    timed_out: false,
                });
            }
            if self.output_closed() {
                return Ok(TerminalRunOutcome {
                    raw_output: String::from_utf8_lossy(&pending).into_owned(),
                    exit_code: None,
                    timed_out: false,
                });
            }
            if Instant::now() >= deadline {
                return Ok(TerminalRunOutcome {
                    raw_output: String::from_utf8_lossy(&pending).into_owned(),
                    exit_code: None,
                    timed_out: true,
                });
            }
            tokio::time::sleep(POLL_INTERVAL).await;
        }
    }

    fn kill(&self) {
        if let Ok(mut output) = self.output.lock() {
            output.stopping = true;
        }
        // Surfaces stop before scheduled tool calls are cancelled. By then a
        // cancelled command may no longer have a foreground job for interrupt
        // to snapshot, so clear this terminal's session here too: a background
        // job can sit in its own process group and would otherwise survive.
        #[cfg(target_os = "linux")]
        self.kill_session_descendants();
        if let Ok(mut guard) = self.child.lock()
            && let Some(mut child) = guard.take()
        {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    /// Block until a pending interrupt's process-tree kill has finished.
    ///
    /// The shell itself is stopped by [`Self::kill`]; this waits out the grace
    /// period the interrupt allows descendants before it kills the snapshot it
    /// captured, so callers that return a cancelled result can guarantee no
    /// descendant outlives them.
    fn settle(&self) {
        let pending = match self.pending_kill.lock() {
            Ok(mut slot) => slot.take(),
            Err(_) => None,
        };
        if let Some(killer) = pending {
            let _ = killer.join();
        }
    }
}

impl Drop for LocalTerminalHandle {
    fn drop(&mut self) {
        self.kill();
    }
}

impl TerminalHandle for LocalTerminalHandle {
    fn write(&self, data: &str) -> Result<(), String> {
        let (_active, _) = self.admit_operation()?;
        self.write_all(data.as_bytes())
    }

    fn resize(&self, cols: u16, rows: u16) {
        if cols == 0 || rows == 0 {
            return;
        }
        let winsize = libc::winsize {
            ws_row: rows,
            ws_col: cols,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        let fd = self.master.as_raw_fd();
        // A lost race with shell exit only means there is nothing left to size.
        unsafe {
            libc::ioctl(fd, libc::TIOCSWINSZ, &winsize);
        }
        if let Ok(mut size) = self.size.lock() {
            *size = (cols, rows);
        }
    }

    fn touch(&self) {
        if let Ok(mut output) = self.output.lock() {
            output.last_activity = Instant::now();
        }
    }

    fn idle_for(&self, now: Instant) -> Option<Duration> {
        let output = self.output.lock().ok()?;
        (!output.stopping && output.active_operations == 0)
            .then(|| now.saturating_duration_since(output.last_activity))
    }

    fn output_since(&self, from: usize) -> TerminalOutput {
        let (bytes, next, closed) = {
            let output = self.output.lock().expect("pty output");
            let start = from.min(output.bytes.len());
            (
                output.bytes[start..].to_vec(),
                output.bytes.len(),
                output.closed,
            )
        };
        // Reaped only once the stream has closed; a shell still running has no status yet.
        let exit_code = if closed {
            self.child
                .lock()
                .ok()
                .and_then(|mut guard| guard.as_mut()?.try_wait().ok().flatten()?.code())
        } else {
            None
        };
        TerminalOutput {
            next,
            bytes,
            closed,
            exit_code,
        }
    }

    /// Ctrl+C, then SIGKILL for a job that ignores it. Ctrl+C interrupts the foreground job,
    /// makes the shell abandon the rest of the command line and discards the queued input. A job
    /// that is still in the foreground after [`INTERRUPT_GRACE`] is killed. A terminal's
    /// foreground process group always belongs to that terminal's own session, which the shell
    /// leads, so this cannot reach another process tree, and the shell itself is never killed.
    ///
    /// Foreground descendants that ignore SIGINT (backgrounded grandchildren inherit an
    /// ignored disposition) can outlive the foreground leader: the leader exits on Ctrl+C,
    /// the foreground group is handed back to the shell, and a foreground-only check then
    /// never fires. So the job's processes are snapshotted before Ctrl+C is sent and, after
    /// the grace period, the process groups of those still alive are killed directly.
    ///
    /// When the foreground job is the shell itself (a builtin such as wait over
    /// this command's background jobs), the snapshot is every shell descendant
    /// minus the baseline recorded when the command started, so background jobs
    /// the user already had in the shared terminal are left alone.
    fn interrupt(&self) -> Result<(), String> {
        let shell = self.shell_pid();
        let master = self.master.clone();
        // SAFETY: reads the foreground process group of the PTY this handle owns.
        let job = unsafe { libc::tcgetpgrp(master.as_raw_fd()) };
        #[cfg(target_os = "linux")]
        let snapshot = {
            let raw = snapshot_job_processes(job, shell);
            match self.command_baseline.lock() {
                Ok(guard) => match guard.clone() {
                    // Processes this command spawned: the foreground job tree,
                    // or, when the shell itself is foreground, its descendants
                    // that did not exist when the command started. The shell
                    // is never a target.
                    Some(baseline) => exclude_baseline(raw, &baseline)
                        .into_iter()
                        .filter(|proc| Some(proc.pid) != shell)
                        .collect::<Vec<_>>(),
                    // Without a running command only a distinct foreground
                    // job is a safe target set.
                    None if Some(job) != shell => raw,
                    None => Vec::new(),
                },
                Err(_) => Vec::new(),
            }
        };
        #[cfg(target_os = "linux")]
        let use_snapshot = !snapshot.is_empty();
        #[cfg(not(target_os = "linux"))]
        let use_snapshot = false;
        self.write("\u{3}")?;
        let foreground_is_shell = Some(job) == shell;
        let killer = if job > 0 && (!foreground_is_shell || use_snapshot) {
            if use_snapshot {
                #[cfg(target_os = "linux")]
                {
                    Some(std::thread::spawn(move || {
                        // Background descendants of a shell-foreground command
                        // never received Ctrl+C, so they get only the short grace.
                        let grace = if foreground_is_shell {
                            BACKGROUND_DESCENDANT_GRACE
                        } else {
                            INTERRUPT_GRACE
                        };
                        std::thread::sleep(grace);
                        kill_snapshot_job_processes(&snapshot, shell);
                    }))
                }
                #[cfg(not(target_os = "linux"))]
                {
                    None
                }
            } else {
                Some(std::thread::spawn(move || {
                    std::thread::sleep(INTERRUPT_GRACE);
                    // SAFETY: as above; the job is killed only while it is still the foreground job.
                    if unsafe { libc::tcgetpgrp(master.as_raw_fd()) } == job {
                        // SAFETY: `job` is a job in this terminal's session other than the shell.
                        unsafe { libc::killpg(job, libc::SIGKILL) };
                    }
                }))
            }
        } else {
            None
        };
        // A later interrupt supersedes an earlier one: the old killer keeps
        // running to completion on its own thread either way.
        *self.pending_kill.lock().expect("pending kill") = killer;
        Ok(())
    }

    fn settle(&self) {
        LocalTerminalHandle::settle(self);
    }

    fn run(
        &self,
        request: TerminalRun<'_>,
    ) -> ControlFuture<'_, Result<TerminalRunOutcome, String>> {
        Box::pin(self.execute(
            request.command.to_string(),
            request.marker.to_string(),
            request.timeout_ms,
        ))
    }
}

/// One process of an interrupted foreground job, recorded before Ctrl+C so
/// the grace-period kill can verify the same pid in the same session is
/// still alive before signalling it or its process group.
#[cfg(target_os = "linux")]
#[derive(Clone, Copy)]
struct JobProcess {
    pid: i32,
    session: i32,
}

#[cfg(target_os = "linux")]
struct ProcEntry {
    pid: i32,
    ppid: i32,
    pgrp: i32,
    session: i32,
    zombie: bool,
}

#[cfg(target_os = "linux")]
fn parse_proc_stat(text: &str) -> Option<ProcEntry> {
    let pid = text.split_whitespace().next()?.parse().ok()?;
    let close = text.rfind(')')?;
    let mut fields = text.get(close + 1..)?.split_whitespace();
    let state = fields.next()?;
    let ppid = fields.next()?.parse().ok()?;
    let pgrp = fields.next()?.parse().ok()?;
    let session = fields.next()?.parse().ok()?;
    Some(ProcEntry {
        pid,
        ppid,
        pgrp,
        session,
        zombie: state == "Z",
    })
}

#[cfg(target_os = "linux")]
fn scan_proc() -> Vec<ProcEntry> {
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    let mut procs = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if !name.bytes().all(|byte| byte.is_ascii_digit()) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(entry.path().join("stat")) else {
            continue;
        };
        if let Some(proc) = parse_proc_stat(&text) {
            procs.push(proc);
        }
    }
    procs
}

/// Processes in the shell session belonging to foreground job 'job': the job
/// leader (pid == job), its descendants, and any reparented member of the
/// job group. Restricted to the shell session so signalling can never reach
/// another terminal's or the host's process tree.
#[cfg(target_os = "linux")]
fn snapshot_job_processes(job: i32, shell: Option<i32>) -> Vec<JobProcess> {
    if job <= 0 {
        return Vec::new();
    }
    let procs = scan_proc();
    let session = shell
        .and_then(|pid| {
            procs
                .iter()
                .find(|proc| proc.pid == pid)
                .map(|proc| proc.session)
        })
        .or(shell);
    let Some(session) = session else {
        return Vec::new();
    };
    collect_job_processes(&procs, job, session)
}

#[cfg(target_os = "linux")]
fn collect_job_processes(procs: &[ProcEntry], job: i32, session: i32) -> Vec<JobProcess> {
    let mut children: HashMap<i32, Vec<i32>> = HashMap::new();
    for proc in procs {
        children.entry(proc.ppid).or_default().push(proc.pid);
    }
    let mut wanted: HashSet<i32> = HashSet::new();
    let mut stack = vec![job];
    while let Some(pid) = stack.pop() {
        if !wanted.insert(pid) {
            continue;
        }
        if let Some(kids) = children.get(&pid) {
            stack.extend(kids.iter().copied());
        }
    }
    procs
        .iter()
        .filter(|proc| {
            proc.session == session
                && !proc.zombie
                && (wanted.contains(&proc.pid) || proc.pgrp == job)
        })
        .map(|proc| JobProcess {
            pid: proc.pid,
            session: proc.session,
        })
        .collect()
}

/// Descendant pids of root in session (excluding root itself).
#[cfg(target_os = "linux")]
fn descendant_pids(procs: &[ProcEntry], root: i32, session: i32) -> HashSet<i32> {
    let mut children: HashMap<i32, Vec<i32>> = HashMap::new();
    for proc in procs {
        children.entry(proc.ppid).or_default().push(proc.pid);
    }
    let mut found: HashSet<i32> = HashSet::new();
    let mut stack: Vec<i32> = children.get(&root).cloned().unwrap_or_default();
    while let Some(pid) = stack.pop() {
        if !found.insert(pid) {
            continue;
        }
        if let Some(kids) = children.get(&pid) {
            stack.extend(kids.iter().copied());
        }
    }
    found.retain(|pid| {
        procs
            .iter()
            .find(|proc| proc.pid == *pid)
            .map(|proc| proc.session == session)
            .unwrap_or(false)
    });
    found
}

/// Pids of every process already descending from the shell when a command
/// starts. Empty on non-Linux, where interrupt keeps its legacy behaviour.
#[cfg(target_os = "linux")]
fn session_descendant_pids(shell: Option<i32>) -> HashSet<i32> {
    let Some(shell) = shell else {
        return HashSet::new();
    };
    let procs = scan_proc();
    let session = procs
        .iter()
        .find(|proc| proc.pid == shell)
        .map(|proc| proc.session)
        .unwrap_or(shell);
    descendant_pids(&procs, shell, session)
}

#[cfg(not(target_os = "linux"))]
fn session_descendant_pids(_shell: Option<i32>) -> HashSet<i32> {
    HashSet::new()
}

/// Drop snapshot entries that already existed when the command started.
#[cfg(target_os = "linux")]
fn exclude_baseline(snapshot: Vec<JobProcess>, baseline: &HashSet<i32>) -> Vec<JobProcess> {
    snapshot
        .into_iter()
        .filter(|proc| !baseline.contains(&proc.pid))
        .collect()
}

/// SIGKILL the process groups of snapshotted job processes that are still
/// alive (same pid in the same session), plus groups of their current
/// descendants. A recorded pid that no longer exists is never signalled, so
/// a recycled group id belongs to nobody here. The shell's own group is
/// never signalled as a group; targeted members of it are killed by pid.
#[cfg(target_os = "linux")]
fn kill_snapshot_job_processes(snapshot: &[JobProcess], shell: Option<i32>) {
    let Some(first) = snapshot.first() else {
        return;
    };
    let session = first.session;
    let procs = scan_proc();
    let shell_pgrp = shell
        .and_then(|pid| {
            procs
                .iter()
                .find(|proc| proc.pid == pid)
                .map(|proc| proc.pgrp)
        })
        .or(shell);
    let mut live: HashSet<i32> = HashSet::new();
    let mut stack: Vec<i32> = procs
        .iter()
        .filter(|proc| {
            !proc.zombie
                && proc.session == session
                && snapshot.iter().any(|recorded| recorded.pid == proc.pid)
        })
        .map(|proc| proc.pid)
        .collect();
    if stack.is_empty() {
        return;
    }
    let mut children: HashMap<i32, Vec<i32>> = HashMap::new();
    for proc in &procs {
        children.entry(proc.ppid).or_default().push(proc.pid);
    }
    while let Some(pid) = stack.pop() {
        if !live.insert(pid) {
            continue;
        }
        if let Some(kids) = children.get(&pid) {
            stack.extend(kids.iter().copied());
        }
    }
    let mut pgrps: Vec<i32> = Vec::new();
    let mut shell_group_pids: Vec<i32> = Vec::new();
    for proc in &procs {
        if proc.zombie
            || proc.session != session
            || !live.contains(&proc.pid)
            || Some(proc.pid) == shell
        {
            continue;
        }
        if Some(proc.pgrp) == shell_pgrp {
            shell_group_pids.push(proc.pid);
        } else if !pgrps.contains(&proc.pgrp) {
            pgrps.push(proc.pgrp);
        }
    }
    for pid in shell_group_pids {
        // SAFETY: verified above from a fresh /proc scan: a snapshotted pid
        // (or its current descendant) of this terminal's session is still
        // that pid. Signalling it individually cannot reach the shell.
        unsafe { libc::kill(pid, libc::SIGKILL) };
    }
    for pgrp in pgrps {
        // SAFETY: verified above from a fresh /proc scan — a snapshotted pid
        // of this terminal's session is still a member of 'pgrp', and the
        // group is not the shell's.
        unsafe { libc::killpg(pgrp, libc::SIGKILL) };
    }
}

/// Registry entry describing an attached terminal.
struct LocalTerminalSurface {
    id: String,
    session_id: String,
    project_root: String,
    shell: String,
    state: Mutex<SurfaceState>,
    handle: Arc<LocalTerminalHandle>,
    control: Weak<LocalTerminalControl>,
}

impl Surface for LocalTerminalSurface {
    fn id(&self) -> &str {
        &self.id
    }

    fn kind(&self) -> &str {
        TERMINAL_KIND
    }

    fn state(&self) -> SurfaceState {
        *self.state.lock().expect("surface state")
    }

    fn session_id(&self) -> Option<String> {
        Some(self.session_id.clone())
    }

    fn start(&self, _input: SurfaceStartInput) -> SurfaceFuture<'_, ()> {
        Box::pin(async {
            *self.state.lock().expect("surface state") = SurfaceState::Running;
            Ok(())
        })
    }

    fn stop(&self, _reason: Option<String>) -> SurfaceFuture<'_, ()> {
        Box::pin(async {
            *self.state.lock().expect("surface state") = SurfaceState::Stopped;
            if let Some(control) = self.control.upgrade() {
                control.remove_handle(&self.id, &self.handle);
            }
            self.handle.kill();
            Ok(())
        })
    }

    fn snapshot(&self) -> SurfaceResult<SurfaceSnapshot> {
        let (cols, rows) = *self.handle.size.lock().expect("surface size");
        let mut metadata = Map::new();
        metadata.insert("shell".into(), json!(self.shell));
        metadata.insert("cwd".into(), json!(self.project_root));
        metadata.insert("cols".into(), json!(cols));
        metadata.insert("rows".into(), json!(rows));
        Ok(SurfaceSnapshot {
            id: self.id.clone(),
            kind: TERMINAL_KIND.to_string(),
            state: self.state(),
            session_id: self.session_id.clone(),
            started_at: None,
            metadata,
        })
    }
}

/// Output is tied to a specific surface, not a reusable terminal ID. The
/// reader must never keep the shell alive after its connection disappears.
pub(crate) struct PairedOutput {
    pub source: Weak<dyn Surface>,
    pub data: Option<String>,
}

struct Forward {
    source: Weak<dyn Surface>,
    tx: tokio::sync::mpsc::Sender<PairedOutput>,
}

impl Forward {
    fn send(&self, data: Option<String>) -> bool {
        if data.as_deref() == Some("") {
            return true;
        }
        // Only called by the dedicated PTY reader. Backpressure keeps device
        // memory bounded even if the primary cannot drain a noisy command.
        self.tx
            .blocking_send(PairedOutput {
                source: self.source.clone(),
                data,
            })
            .is_ok()
    }
}

/// Local control plane: one PTY-backed shell per terminal surface.
pub struct LocalTerminalControl {
    handles: Mutex<HashMap<String, HandleEntry>>,
    /// Weak handle handed to surfaces so `stop` can reap the shell.
    self_ref: Weak<LocalTerminalControl>,
    forward: Option<tokio::sync::mpsc::Sender<PairedOutput>>,
}

struct HandleEntry {
    surface: SurfaceRef,
    handle: Arc<LocalTerminalHandle>,
}

impl Default for LocalTerminalControl {
    fn default() -> Self {
        Self {
            handles: Mutex::new(HashMap::new()),
            self_ref: Weak::new(),
            forward: None,
        }
    }
}

impl LocalTerminalControl {
    pub fn new() -> Arc<Self> {
        Arc::new_cyclic(|weak| Self {
            self_ref: weak.clone(),
            ..Self::default()
        })
    }

    pub(crate) fn paired_device(tx: tokio::sync::mpsc::Sender<PairedOutput>) -> Arc<Self> {
        Arc::new_cyclic(|weak| Self {
            self_ref: weak.clone(),
            forward: Some(tx),
            ..Self::default()
        })
    }

    /// Interrupt a blocked input writer even when it still holds a strong
    /// handle reference during connection teardown.
    pub(crate) fn close_device(&self) {
        if self.forward.is_none() {
            return;
        }
        let handles = self
            .handles
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .map(|e| e.handle.clone())
            .collect::<Vec<_>>();
        for handle in handles {
            handle.kill();
        }
    }

    pub(crate) async fn run_idle_reaper(
        &self,
        registry: SurfaceRegistry,
        stopped: crate::execution::process_runner::ProcessCancellation,
    ) -> Result<(), String> {
        const INTERVAL: Duration = Duration::from_secs(60);
        const IDLE_TIMEOUT: Duration = Duration::from_secs(30 * 60);
        let mut ticks = tokio::time::interval_at(tokio::time::Instant::now() + INTERVAL, INTERVAL);
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                biased;
                _ = stopped.wait_cancelled() => return Ok(()),
                _ = ticks.tick() => self.reap_idle(&registry, IDLE_TIMEOUT).await,
            }
        }
    }

    async fn reap_idle(&self, registry: &SurfaceRegistry, threshold: Duration) {
        // Use the timer's clock for the sweep, including for PTY output recorded
        // on the reader thread with the system monotonic clock.
        let now = tokio::time::Instant::now().into_std();
        let candidates: Vec<_> = self
            .handles
            .lock()
            .expect("terminal registry")
            .iter()
            .filter(|(_, entry)| {
                entry
                    .handle
                    .idle_for(now)
                    .is_some_and(|idle| idle >= threshold)
            })
            .map(|(id, entry)| (id.clone(), entry.surface.clone(), entry.handle.clone()))
            .collect();
        for (id, surface, handle) in candidates {
            if let Err(error) = registry
                .stop_surface_instance_if(&id, surface, Some("idle timeout".into()), || {
                    handle.claim_idle(now, threshold)
                })
                .await
            {
                eprintln!("Failed to stop idle terminal {id}: {error}");
            }
        }
    }

    /// Release the index entry only while it names the captured PTY.
    fn remove_handle(&self, id: &str, handle: &Arc<LocalTerminalHandle>) {
        if let Ok(mut handles) = self.handles.lock()
            && handles
                .get(id)
                .is_some_and(|entry| Arc::ptr_eq(&entry.handle, handle))
        {
            handles.remove(id);
        }
    }
}

impl TerminalControl for LocalTerminalControl {
    fn spawn(
        &self,
        registry: &SurfaceRegistry,
        request: &TerminalSpawn<'_>,
    ) -> Result<Arc<dyn TerminalHandle>, String> {
        if !request.node_id.is_empty() && request.node_id != "local" {
            return Err("Terminal runtime is only available on the local node".to_string());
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
        let shell = request
            .shell
            .filter(|shell| !shell.is_empty())
            .map(str::to_string)
            .unwrap_or_else(default_shell);

        let pty = open_pty(cols, rows)?;
        let master = Arc::new(pty.master);
        // The child must not inherit the master, or reads never see EOF.
        set_cloexec(master.as_raw_fd())?;

        // Open all master descriptors before fork. On allocation failure
        // there must be no unowned shell or blocked reader.
        let writer = master
            .try_clone()
            .map_err(|err| format!("duplicate PTY master failed: {err}"))?;
        let reader = master
            .try_clone()
            .map_err(|err| format!("duplicate PTY reader failed: {err}"))?;
        let child = spawn_shell(
            &shell,
            request.project_root,
            request.id,
            pty.slave.as_raw_fd(),
            master.as_raw_fd(),
            (cols, rows),
            self.forward.is_some(),
        )?;
        // Parent-side copy of the slave is no longer needed.
        drop(pty.slave);

        let output = Arc::new(Mutex::new(OutputBuffer::default()));
        let size = Arc::new(Mutex::new((cols, rows)));
        let handle = Arc::new(LocalTerminalHandle {
            writer: Mutex::new(writer),
            master: Arc::clone(&master),
            child: Mutex::new(Some(child)),
            output: Arc::clone(&output),
            size: Arc::clone(&size),
            command_baseline: Mutex::new(None),
            pending_kill: Mutex::new(None),
        });

        let surface: SurfaceRef = Arc::new(LocalTerminalSurface {
            id: request.id.to_string(),
            session_id: request.session_id.to_string(),
            project_root: request.project_root.to_string(),
            shell: shell.clone(),
            state: Mutex::new(SurfaceState::Running),
            handle: Arc::clone(&handle),
            control: Weak::clone(&self.self_ref),
        });
        let forward = self.forward.as_ref().map(|tx| Forward {
            source: Arc::downgrade(&surface),
            tx: tx.clone(),
        });
        start_reader(reader, output, forward)?;
        // A stop can capture the surface as soon as the registry publishes it.
        // Serialize index insertion with removal so that stop cannot miss the entry.
        let mut handles = self
            .handles
            .lock()
            .map_err(|_| "terminal registry poisoned".to_string())?;
        if !registry.register_reserved_instance(request.id, request.reservation, surface.clone()) {
            handle.kill();
            return Err(format!(
                "terminal {} could not be registered (id taken or reservation lost)",
                request.id
            ));
        }

        handles.insert(
            request.id.to_string(),
            HandleEntry {
                surface,
                handle: Arc::clone(&handle),
            },
        );
        drop(handles);
        Ok(handle)
    }

    fn handle_for_surface(&self, surface: &SurfaceRef) -> Option<Arc<dyn TerminalHandle>> {
        let handles = self.handles.lock().ok()?;
        handles
            .values()
            .find(|entry| Arc::ptr_eq(&entry.surface, surface))
            .map(|entry| Arc::clone(&entry.handle) as Arc<dyn TerminalHandle>)
    }

    fn shell_list(&self) -> Vec<TerminalShell> {
        available_shells()
    }

    fn node_owner(&self, node_id: &str) -> Option<String> {
        if node_id == "local" {
            Some("local".to_string())
        } else {
            None
        }
    }
}

/// `Some(code)` once the marker and its trailing status digits are complete.
fn parse_exit_marker(raw: &[u8], marker: &str) -> Option<i64> {
    let needle = marker.as_bytes();
    let start = raw
        .windows(needle.len())
        .position(|window| window == needle)?;
    let tail = &raw[start + needle.len()..];
    let digits: Vec<u8> = tail
        .iter()
        .copied()
        .take_while(u8::is_ascii_digit)
        .collect();
    if digits.is_empty() {
        return None;
    }
    std::str::from_utf8(&digits).ok()?.parse().ok()
}

struct Pty {
    master: File,
    slave: File,
}

fn open_pty(cols: u16, rows: u16) -> Result<Pty, String> {
    unsafe {
        #[cfg(target_os = "linux")]
        let flags = libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC;
        #[cfg(not(target_os = "linux"))]
        let flags = libc::O_RDWR | libc::O_NOCTTY;
        let master = libc::posix_openpt(flags);
        if master < 0 {
            return Err(format!(
                "open PTY master failed: {}",
                std::io::Error::last_os_error()
            ));
        }
        if libc::grantpt(master) != 0 || libc::unlockpt(master) != 0 {
            let err = std::io::Error::last_os_error();
            libc::close(master);
            return Err(format!("prepare PTY failed: {err}"));
        }
        let master = File::from_raw_fd(master);
        // ptsname returns shared storage. Never let a concurrent open replace
        // the selected slave between resolving its name and opening it.
        #[cfg(target_os = "linux")]
        let slave = {
            let mut name = [0; 256];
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
        let slave = {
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
        if slave < 0 {
            let err = std::io::Error::last_os_error();
            return Err(format!("open PTY slave failed: {err}"));
        }
        let winsize = libc::winsize {
            ws_row: rows,
            ws_col: cols,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        libc::ioctl(slave, libc::TIOCSWINSZ, &winsize);
        Ok(Pty {
            master,
            slave: File::from_raw_fd(slave),
        })
    }
}

fn set_cloexec(fd: RawFd) -> Result<(), String> {
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFD);
        if flags < 0 || libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC) < 0 {
            return Err(format!(
                "set close-on-exec failed: {}",
                std::io::Error::last_os_error()
            ));
        }
    }
    Ok(())
}

/// A resolved command line for the terminal shell, mirroring the reference
/// `resolveTerminalSpawnSpec`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct SpawnSpec {
    command: String,
    args: Vec<String>,
}

const SYSTEMD_RUN: &str = "/usr/bin/systemd-run";
const DEFAULT_MEMORY_HIGH: &str = "1536M";
const DEFAULT_MEMORY_MAX: &str = "2G";
const DEFAULT_SWAP_MAX: &str = "1G";

/// Terminal ids reach a systemd unit name, so anything outside the unit-name
/// alphabet is folded to `-`. Each launch gets its own scope because a
/// previous instance with the same id may still be running or collecting.
fn isolation_unit_name(id: &str) -> String {
    let sanitized: String = id
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '_' || ch == '.' || ch == '-' {
                ch
            } else {
                '-'
            }
        })
        .collect();
    let mut name = String::from("jait-terminal-");
    name.extend(sanitized.chars().take(180));
    name.push('-');
    name.push_str(&uuid::Uuid::new_v4().simple().to_string());
    name.push_str(".scope");
    name
}

/// Only plain systemd memory sizes may reach `--property=`, so a configuration
/// value can never smuggle an extra property in.
fn memory_value(raw: Option<String>, default: &str) -> String {
    let Some(raw) = raw else {
        return default.to_string();
    };
    let value = raw.trim();
    let bytes = value.as_bytes();
    let (body, suffix) = match bytes.split_last() {
        Some((last, rest)) if !last.is_ascii_digit() => (rest, Some(*last)),
        _ => (bytes, None),
    };
    let suffix_ok = match suffix {
        None => true,
        Some(ch) => matches!(
            ch,
            b'K' | b'M' | b'G' | b'T' | b'P' | b'E' | b'k' | b'm' | b'g' | b't' | b'p' | b'e'
        ),
    };
    if suffix_ok && !body.is_empty() && body.iter().all(u8::is_ascii_digit) {
        value.to_string()
    } else {
        default.to_string()
    }
}

/// Terminals owned by the gateway service are placed in a bounded transient
/// systemd scope so a runaway build cannot exhaust the service cgroup and take
/// the gateway down with it.
fn resolve_spawn_spec(
    shell: &str,
    shell_args: &[String],
    id: &str,
    platform: &str,
    systemd_run_available: bool,
    env: &dyn Fn(&str) -> Option<String>,
) -> SpawnSpec {
    let direct = || SpawnSpec {
        command: shell.to_string(),
        args: shell_args.to_vec(),
    };
    if platform != "linux" || !systemd_run_available {
        return direct();
    }
    let isolation = env("JAIT_TERMINAL_ISOLATION");
    if isolation.as_deref() == Some("0") {
        return direct();
    }
    let service_owned = env("JAIT_UNIT").is_some() || isolation.as_deref() == Some("1");
    if !service_owned {
        return direct();
    }
    let mut args = vec![
        "--user".to_string(),
        "--scope".to_string(),
        "--quiet".to_string(),
        "--collect".to_string(),
        format!("--unit={}", isolation_unit_name(id)),
        "--property=OOMPolicy=kill".to_string(),
        format!(
            "--property=MemoryHigh={}",
            memory_value(env("JAIT_TERMINAL_MEMORY_HIGH"), DEFAULT_MEMORY_HIGH)
        ),
        format!(
            "--property=MemoryMax={}",
            memory_value(env("JAIT_TERMINAL_MEMORY_MAX"), DEFAULT_MEMORY_MAX)
        ),
        format!(
            "--property=MemorySwapMax={}",
            memory_value(env("JAIT_TERMINAL_SWAP_MAX"), DEFAULT_SWAP_MAX)
        ),
        "--".to_string(),
        shell.to_string(),
    ];
    args.extend(shell_args.iter().cloned());
    SpawnSpec {
        command: SYSTEMD_RUN.to_string(),
        args,
    }
}

fn systemd_run_available() -> bool {
    std::path::Path::new(SYSTEMD_RUN).exists()
}

fn spawn_shell(
    shell: &str,
    project_root: &str,
    id: &str,
    slave: RawFd,
    master: RawFd,
    (cols, rows): (u16, u16),
    paired: bool,
) -> Result<Child, String> {
    let shell_args = vec!["-i".to_string()];
    let spec = resolve_spawn_spec(
        shell,
        &shell_args,
        id,
        std::env::consts::OS,
        systemd_run_available(),
        &|key| std::env::var(key).ok(),
    );
    let mut command = Command::new(&spec.command);
    if paired {
        // A gateway login token or provider key in the device launcher must
        // never appear in the environment of the paired interactive shell.
        command.env_clear();
        for &key in DEVICE_ENVIRONMENT {
            if let Some(value) = std::env::var_os(key) {
                command.env(key, value);
            }
        }
        command.env("SHELL", shell);
    }
    // Login-ish interactive shell without rc-file surprises: the desktop host
    // does the same, and framing must not be rewritten by prompt hooks.
    command
        .args(&spec.args)
        .current_dir(project_root)
        .env("TERM", "xterm-256color")
        .env("COLUMNS", cols.to_string())
        .env("LINES", rows.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    unsafe {
        command.pre_exec(move || {
            if libc::setsid() < 0 {
                return Err(std::io::Error::last_os_error());
            }
            if libc::ioctl(slave, libc::TIOCSCTTY as libc::c_ulong, 0) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            for fd in [0, 1, 2] {
                if libc::dup2(slave, fd) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
            }
            if slave > 2 {
                libc::close(slave);
            }
            let _ = master;
            Ok(())
        });
    }
    command
        .spawn()
        .map_err(|err| format!("start shell {shell} failed: {err}"))
}

fn start_reader(
    mut reader: File,
    output: Arc<Mutex<OutputBuffer>>,
    forward: Option<Forward>,
) -> Result<(), String> {
    std::thread::Builder::new()
        .name("jait-pty-reader".to_string())
        .spawn(move || {
            let mut buf = [0u8; READ_CHUNK];
            let mut utf8 = crate::runtime::terminal_ws::Utf8Carry::default();
            loop {
                match reader.read(&mut buf) {
                    Ok(0) => break,
                    Ok(read) => {
                        if let Ok(mut output) = output.lock() {
                            output.last_activity = Instant::now();
                            if forward.is_none() {
                                output.bytes.extend_from_slice(&buf[..read]);
                            }
                        }
                        if let Some(link) = &forward
                            && !link.send(Some(utf8.push(&buf[..read])))
                        {
                            return;
                        }
                    }
                    Err(err) if err.kind() == ErrorKind::Interrupted => continue,
                    // EIO on a PTY master means the shell closed its slave.
                    Err(_) => break,
                }
            }
            if let Ok(mut output) = output.lock() {
                output.closed = true;
            }
            if let Some(link) = forward
                && link.send(Some(utf8.finish()))
            {
                link.send(None);
            }
        })
        .map(|_| ())
        .map_err(|err| format!("start PTY reader failed: {err}"))
}

/// Curated shell allowlist, matching the reference surface.
///
/// The list is intentionally small: only shells the terminal surface knows how
/// to drive are offered, and each entry is probed for availability before it is
/// reported. `label` is the short name the UI shows.
#[cfg(unix)]
fn available_shells() -> Vec<TerminalShell> {
    #[cfg(target_os = "macos")]
    const CANDIDATES: [&str; 3] = ["/bin/zsh", "/bin/bash", "/bin/sh"];
    #[cfg(not(target_os = "macos"))]
    const CANDIDATES: [&str; 3] = ["/bin/bash", "/bin/zsh", "/bin/sh"];

    CANDIDATES
        .iter()
        .filter(|shell| shell_is_executable(shell))
        .map(|shell| TerminalShell::new(*shell, shell_basename(shell)))
        .collect()
}

#[cfg(unix)]
fn shell_is_executable(shell: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    match std::fs::metadata(shell) {
        Ok(meta) => meta.is_file() && meta.permissions().mode() & 0o111 != 0,
        Err(_) => false,
    }
}

#[cfg(unix)]
fn shell_basename(shell: &str) -> String {
    shell.rsplit('/').next().unwrap_or(shell).to_string()
}

/// Curated shell allowlist on Windows, matching the reference surface:
/// PowerShell 7, Windows PowerShell, cmd, plus a known Git Bash install.
#[cfg(windows)]
fn available_shells() -> Vec<TerminalShell> {
    const CANDIDATES: [&str; 3] = ["pwsh.exe", "powershell.exe", "cmd.exe"];
    const GIT_BASH_CANDIDATES: [&str; 2] = [
        "C:\\\\Program Files\\\\Git\\\\bin\\\\bash.exe",
        "C:\\\\Program Files (x86)\\\\Git\\\\bin\\\\bash.exe",
    ];

    let mut shells: Vec<TerminalShell> = CANDIDATES
        .iter()
        .filter(|shell| {
            Command::new("where")
                .arg(shell)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .map(|status| status.success())
                .unwrap_or(false)
        })
        .map(|shell| {
            let label = shell.strip_suffix(".exe").unwrap_or(shell).to_string();
            TerminalShell::new(*shell, label)
        })
        .collect();
    for git_bash in GIT_BASH_CANDIDATES {
        if std::path::Path::new(git_bash).is_file() {
            shells.push(TerminalShell::new(git_bash, "bash (Git)"));
            break;
        }
    }
    shells
}

fn default_shell() -> String {
    std::env::var("SHELL")
        .ok()
        .filter(|shell| !shell.is_empty())
        .unwrap_or_else(|| "/bin/sh".to_string())
}

#[cfg(all(test, unix))]
mod shell_tests {
    use super::*;

    #[test]
    fn available_shells_are_allowlisted_and_labeled() {
        let shells = available_shells();
        let allowed = ["/bin/bash", "/bin/zsh", "/bin/sh"];
        for entry in &shells {
            assert!(
                allowed.contains(&entry.shell.as_str()),
                "unexpected shell {}",
                entry.shell
            );
            assert_eq!(entry.label, shell_basename(&entry.shell));
            assert!(shell_is_executable(&entry.shell));
        }
        assert!(shells.iter().all(|entry| entry.label != "/bin/sh"));
    }

    #[test]
    fn missing_shell_is_not_reported() {
        assert!(!shell_is_executable("/definitely/not/a/shell"));
    }
    #[cfg(target_os = "linux")]
    #[test]
    fn proc_stat_parsing_skips_comm_with_spaces_and_parens() {
        let entry = parse_proc_stat("123 (my proc (x)) Z 10 123 55 55 0").unwrap();
        assert_eq!(entry.pid, 123);
        assert_eq!(entry.ppid, 10);
        assert_eq!(entry.pgrp, 123);
        assert_eq!(entry.session, 55);
        assert!(entry.zombie);
        assert!(parse_proc_stat("garbage").is_none());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn job_snapshot_covers_descendants_and_group_members_in_session_only() {
        let entry = |pid, ppid, pgrp, session, zombie| ProcEntry {
            pid,
            ppid,
            pgrp,
            session,
            zombie,
        };
        let procs = vec![
            entry(10, 1, 10, 10, false),
            entry(20, 10, 20, 10, false),
            entry(21, 20, 20, 10, false),
            entry(22, 21, 22, 10, false),
            entry(23, 10, 20, 10, false),
            entry(24, 20, 20, 10, true),
            entry(30, 20, 30, 99, false),
            entry(40, 10, 40, 10, false),
        ];
        let snapshot = collect_job_processes(&procs, 20, 10);
        let mut pids: Vec<i32> = snapshot.iter().map(|proc| proc.pid).collect();
        pids.sort_unstable();
        assert_eq!(pids, [20, 21, 22, 23]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn baseline_exclusion_keeps_only_processes_spawned_after_command_start() {
        let snapshot = vec![
            JobProcess {
                pid: 20,
                session: 10,
            },
            JobProcess {
                pid: 40,
                session: 10,
            },
        ];
        let baseline: HashSet<i32> = [40].into_iter().collect();
        let kept = exclude_baseline(snapshot, &baseline);
        assert_eq!(kept.iter().map(|proc| proc.pid).collect::<Vec<_>>(), [20]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn descendant_pids_cover_the_tree_in_session_only() {
        let entry = |pid, ppid, pgrp, session, zombie| ProcEntry {
            pid,
            ppid,
            pgrp,
            session,
            zombie,
        };
        let procs = vec![
            entry(10, 1, 10, 10, false),
            entry(40, 10, 40, 10, false),
            entry(41, 40, 41, 10, false),
            entry(50, 10, 50, 99, false),
            entry(51, 50, 51, 10, false),
        ];
        let found = descendant_pids(&procs, 10, 10);
        let mut pids: Vec<i32> = found.into_iter().collect();
        pids.sort_unstable();
        assert_eq!(pids, [40, 41, 51]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_terminal_handle() -> (LocalTerminalHandle, std::os::unix::net::UnixStream) {
        let (reader, peer) = std::os::unix::net::UnixStream::pair().unwrap();
        let master = Arc::new(File::from(std::os::fd::OwnedFd::from(reader)));
        let handle = LocalTerminalHandle {
            writer: Mutex::new(master.try_clone().unwrap()),
            master: master.clone(),
            child: Mutex::new(None),
            output: Arc::new(Mutex::new(OutputBuffer::default())),
            size: Arc::new(Mutex::new((80, 24))),
            command_baseline: Mutex::new(None),
            pending_kill: Mutex::new(None),
        };
        (handle, peer)
    }

    #[test]
    fn terminal_activity_tracks_io_and_touch_but_not_polling() {
        let (handle, mut peer) = test_terminal_handle();
        let idle_threshold = Duration::from_secs(60);
        let mark_old = || {
            handle.output.lock().unwrap().last_activity = Instant::now() - idle_threshold;
        };
        let assert_active = || assert!(handle.idle_for(Instant::now()).unwrap() < idle_threshold);

        mark_old();
        assert!(handle.output_since(0).bytes.is_empty());
        assert!(handle.idle_for(Instant::now()).unwrap() >= idle_threshold);
        handle.touch();
        assert_active();

        mark_old();
        handle.write("input").unwrap();
        assert_active();

        mark_old();
        start_reader(
            handle.master.try_clone().unwrap(),
            handle.output.clone(),
            None,
        )
        .unwrap();
        peer.write_all(b"output").unwrap();
        peer.shutdown(std::net::Shutdown::Write).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !handle.output_since(0).closed {
            assert!(Instant::now() < deadline, "terminal reader did not finish");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(handle.output_since(0).bytes, b"output");
        assert_active();
    }

    #[tokio::test]
    async fn silent_commands_prevent_idle_cleanup_until_completion_or_drop() {
        use std::task::{Context, Waker};

        let (handle, _peer) = test_terminal_handle();
        let mut context = Context::from_waker(Waker::noop());
        let mut first = handle.run(TerminalRun {
            command: ":",
            marker: "__JAIT_EXIT__first__",
            timeout_ms: MAX_TIMEOUT_MS,
        });
        assert!(first.as_mut().poll(&mut context).is_pending());
        let mut second = handle.run(TerminalRun {
            command: ":",
            marker: "__JAIT_EXIT__second__",
            timeout_ms: MAX_TIMEOUT_MS,
        });
        assert!(second.as_mut().poll(&mut context).is_pending());

        let threshold = Duration::from_secs(1800);
        handle.output.lock().unwrap().last_activity = Instant::now() - threshold;
        assert_eq!(handle.idle_for(Instant::now()), None);
        assert!(!handle.claim_idle(Instant::now(), threshold));
        drop(first);
        assert_eq!(handle.idle_for(Instant::now()), None);

        handle
            .output
            .lock()
            .unwrap()
            .bytes
            .extend_from_slice(b"\n__JAIT_EXIT__second__0\n");
        assert_eq!(second.await.unwrap().exit_code, Some(0));
        assert!(handle.idle_for(Instant::now()).unwrap() >= threshold);
        assert!(handle.claim_idle(Instant::now(), threshold));
        assert!(!handle.claim_idle(Instant::now(), threshold));
        assert!(handle.write("input").is_err());
        assert!(
            handle
                .execute(":".into(), "marker".into(), 1.0)
                .await
                .is_err()
        );
    }

    #[test]
    fn frame_hides_complete_marker_from_echo() {
        let marker = "__JAIT_EXIT__test-token__";
        let script = posix_frame("echo hi", marker);
        assert!(
            !script.contains(marker),
            "echoed frame leaks marker: {script}"
        );
        assert!(script.contains("__JAIT_EXIT__''test-token__"));
        assert!(script.contains("echo hi\n"));
        // Nothing follows the line that closes the group, so no input is left queued.
        assert!(script.ends_with("\"$__jait_s\"\n"), "{script}");
        assert_eq!(script.lines().count(), 3, "{script}");
    }

    #[test]
    fn exit_marker_is_parsed_only_when_complete() {
        let marker = "__JAIT_EXIT__abc__";
        assert_eq!(
            parse_exit_marker(b"out\r\n__JAIT_EXIT__abc__0\n", marker),
            Some(0)
        );
        assert_eq!(
            parse_exit_marker(b"out\r\n__JAIT_EXIT__abc__2\n", marker),
            Some(2)
        );
        assert_eq!(
            parse_exit_marker(b"out\r\n__JAIT_EXIT__abc__", marker),
            None
        );
        assert_eq!(parse_exit_marker(b"out only", marker), None);
    }

    #[tokio::test]
    async fn stopping_stale_surface_preserves_replacement_pty() {
        let registry = SurfaceRegistry::default();
        let control = LocalTerminalControl::new();
        let id = "term-replaced";
        let spawn = || {
            let token = registry.reserve_owner(id, "user-1").unwrap();
            control
                .spawn(
                    &registry,
                    &TerminalSpawn {
                        id,
                        reservation: &token,
                        session_id: "default",
                        project_root: env!("CARGO_MANIFEST_DIR"),
                        cols: 80,
                        rows: 24,
                        shell: None,
                        node_id: "local",
                    },
                )
                .unwrap()
        };
        let original = spawn();
        let stale_surface = registry.surface(id).unwrap();
        assert!(registry.unregister_instance(id, &stale_surface));
        let replacement = spawn();
        let current_surface = registry.surface(id).unwrap();

        stale_surface
            .stop(Some("idle timeout".into()))
            .await
            .unwrap();

        let attached = control.handle_for_surface(&current_surface);
        assert!(
            attached.is_some_and(|handle| Arc::ptr_eq(&handle, &replacement)),
            "stopping the original terminal removed the replacement PTY"
        );
        let outcome = replacement
            .run(TerminalRun {
                command: "true",
                marker: "__JAIT_EXIT__replacement__",
                timeout_ms: 5_000.0,
            })
            .await
            .unwrap();
        assert_eq!(
            outcome.exit_code,
            Some(0),
            "output: {:?}",
            outcome.raw_output
        );
        current_surface.stop(None).await.unwrap();
        drop(original);
    }

    #[tokio::test]
    async fn idle_sweep_stops_the_surface_and_reports_its_owner_once() {
        let registry = SurfaceRegistry::default();
        let control = LocalTerminalControl::new();
        let id = "idle-terminal";
        let token = registry.reserve_owner(id, "user-1").unwrap();
        let handle = control
            .spawn(
                &registry,
                &TerminalSpawn {
                    id,
                    reservation: &token,
                    session_id: "default",
                    project_root: env!("CARGO_MANIFEST_DIR"),
                    cols: 80,
                    rows: 24,
                    shell: None,
                    node_id: "local",
                },
            )
            .unwrap();
        let stops = Arc::new(Mutex::new(Vec::new()));
        registry.on_stopped(Some(Arc::new({
            let stops = stops.clone();
            move |id, surface, owner, reason| {
                assert_eq!(surface.snapshot()?.state, SurfaceState::Running);
                stops.lock().unwrap().push((
                    id.to_owned(),
                    owner.map(str::to_owned),
                    reason.map(str::to_owned),
                ));
                Ok(())
            }
        })));

        // A spawned PTY is pending until the terminal route publishes it.
        control.reap_idle(&registry, Duration::ZERO).await;
        assert!(registry.reserved_surface(id, &token).is_some());
        assert!(stops.lock().unwrap().is_empty());
        assert!(registry.finish_reservation(id, &token, false));

        control.reap_idle(&registry, Duration::MAX).await;
        assert!(registry.surface(id).is_some());
        control.reap_idle(&registry, Duration::ZERO).await;
        control.reap_idle(&registry, Duration::ZERO).await;
        assert!(registry.surface(id).is_none());
        assert!(handle.write("input").is_err());
        assert_eq!(
            *stops.lock().unwrap(),
            [(
                id.into(),
                Some("user-1".into()),
                Some("idle timeout".into())
            )]
        );
    }

    #[tokio::test]
    async fn pty_runs_command_and_reports_exit_code() {
        let registry = SurfaceRegistry::default();
        let control = LocalTerminalControl::new();
        let token = registry
            .reserve_owner("term-1", "user-1")
            .expect("reserve terminal id");
        let shell = default_shell();
        let request = TerminalSpawn {
            id: "term-1",
            reservation: &token,
            session_id: "default",
            project_root: env!("CARGO_MANIFEST_DIR"),
            cols: 80,
            rows: 24,
            shell: Some(&shell),
            node_id: "local",
        };
        let handle = control.spawn(&registry, &request).expect("spawn shell");

        let marker = "__JAIT_EXIT__unit-test__";
        let ok = handle
            .run(TerminalRun {
                command: "printf 'hello-pty'",
                marker,
                timeout_ms: 10_000.0,
            })
            .await
            .expect("run command");
        assert!(!ok.timed_out, "command timed out");
        assert_eq!(ok.exit_code, Some(0));
        assert!(
            ok.raw_output.contains("hello-pty"),
            "output: {:?}",
            ok.raw_output
        );

        let failed = handle
            .run(TerminalRun {
                command: "false",
                marker,
                timeout_ms: 10_000.0,
            })
            .await
            .expect("run failing command");
        assert_eq!(failed.exit_code, Some(1));

        // A command that reads the terminal waits for real input instead of the frame's trailer.
        let run = handle.run(TerminalRun {
            command: "read -r answer; echo got-$answer",
            marker,
            timeout_ms: 10_000.0,
        });
        let typed = async {
            tokio::time::sleep(Duration::from_millis(300)).await;
            handle.write("typed-by-user\r").expect("type the answer");
        };
        let (read, ()) = tokio::join!(run, typed);
        let read = read.expect("run reading command");
        assert_eq!(read.exit_code, Some(0), "output: {:?}", read.raw_output);
        assert!(
            read.raw_output.contains("got-typed-by-user"),
            "output: {:?}",
            read.raw_output
        );
    }

    #[test]
    fn isolation_unit_name_is_sanitized_and_bounded() {
        for (id, prefix) in [
            ("a/b c", "jait-terminal-a-b-c-"),
            ("a_b.c-d", "jait-terminal-a_b.c-d-"),
        ] {
            let name = isolation_unit_name(id);
            let instance = name
                .strip_prefix(prefix)
                .unwrap()
                .strip_suffix(".scope")
                .unwrap();
            assert_eq!(instance.len(), 32);
            assert!(uuid::Uuid::parse_str(instance).is_ok());
        }
        let first = isolation_unit_name("a/b c");
        assert_ne!(first, isolation_unit_name("a/b c"));
        assert_ne!(first, isolation_unit_name("a-b-c"));
        let long = "x".repeat(500);
        let name = isolation_unit_name(&long);
        assert_eq!(
            name.len(),
            "jait-terminal-".len() + 180 + 1 + 32 + ".scope".len()
        );
        assert!(name.ends_with(".scope"));
    }

    fn spec_for(id: &str, platform: &str, vars: &[(&str, &str)]) -> SpawnSpec {
        let owned: Vec<(String, String)> = vars
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect();
        resolve_spawn_spec(
            "/bin/bash",
            &["-i".to_string()],
            id,
            platform,
            true,
            &|key| {
                owned
                    .iter()
                    .find(|(name, _)| name == key)
                    .map(|(_, value)| value.clone())
            },
        )
    }

    #[test]
    fn service_owned_terminal_runs_in_a_bounded_scope() {
        let spec = spec_for(
            "term/one",
            "linux",
            &[("JAIT_UNIT", "jait-gateway.service")],
        );
        assert_eq!(spec.command, "/usr/bin/systemd-run");
        for expected in [
            "--user",
            "--scope",
            "--quiet",
            "--collect",
            "--property=OOMPolicy=kill",
            "--property=MemoryHigh=1536M",
            "--property=MemoryMax=2G",
            "--property=MemorySwapMax=1G",
        ] {
            assert!(
                spec.args.iter().any(|arg| arg == expected),
                "missing {expected} in {:?}",
                spec.args
            );
        }
        assert!(spec.args.iter().any(|arg| {
            arg.strip_prefix("--unit=jait-terminal-term-one-")
                .and_then(|instance| instance.strip_suffix(".scope"))
                .is_some_and(|instance| uuid::Uuid::parse_str(instance).is_ok())
        }));
        let separator = spec
            .args
            .iter()
            .position(|arg| arg == "--")
            .expect("command separator");
        assert_eq!(&spec.args[separator + 1..], ["/bin/bash", "-i"]);
    }

    #[test]
    fn isolation_stays_on_when_requested_without_a_service_unit() {
        let spec = spec_for("term-1", "linux", &[("JAIT_TERMINAL_ISOLATION", "1")]);
        assert_eq!(spec.command, "/usr/bin/systemd-run");
    }

    #[test]
    fn isolation_can_be_turned_off_or_is_unavailable() {
        let opted_out = spec_for("term-1", "linux", &[("JAIT_TERMINAL_ISOLATION", "0")]);
        assert_eq!(opted_out.command, "/bin/bash");
        assert_eq!(opted_out.args, ["-i"]);
        let unsupported = spec_for("term-1", "macos", &[("JAIT_UNIT", "jait.service")]);
        assert_eq!(unsupported.command, "/bin/bash");
        let standalone = spec_for("term-1", "linux", &[]);
        assert_eq!(standalone.command, "/bin/bash");
    }

    #[test]
    fn memory_value_accepts_only_systemd_limits() {
        assert_eq!(memory_value(Some(" 1P ".into()), "2G"), "1P");
        assert_eq!(memory_value(Some("512m".into()), "2G"), "512m");
        assert_eq!(memory_value(Some("768".into()), "2G"), "768");
        assert_eq!(memory_value(Some("abc".into()), "2G"), "2G");
        assert_eq!(memory_value(Some("1G --property=X".into()), "2G"), "2G");
        assert_eq!(memory_value(Some("G".into()), "2G"), "2G");
        assert_eq!(memory_value(Some("  ".into()), "2G"), "2G");
        assert_eq!(memory_value(None, "2G"), "2G");
    }

    #[test]
    fn memory_limits_fall_back_to_defaults_for_injected_values() {
        let spec = spec_for(
            "term-1",
            "linux",
            &[
                ("JAIT_UNIT", "jait-gateway.service"),
                ("JAIT_TERMINAL_MEMORY_MAX", "2G --property=Delegate=yes"),
                ("JAIT_TERMINAL_MEMORY_HIGH", "512M"),
            ],
        );
        assert!(spec.args.iter().any(|arg| arg == "--property=MemoryMax=2G"));
        assert!(!spec.args.iter().any(|arg| arg.contains("Delegate")));
        assert!(
            spec.args
                .iter()
                .any(|arg| arg == "--property=MemoryHigh=512M")
        );
    }
}
