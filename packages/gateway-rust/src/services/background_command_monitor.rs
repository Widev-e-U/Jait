//! Captured terminal completion watchers and externally owned process notifications.
use crate::{
    contracts::bounded_json::Utf16Text,
    execution::completion_output::extract_completion_output,
    time::{Clock, default_clock},
};
use futures_util::future::BoxFuture;
use regex::Regex;
use std::sync::{
    Arc, LazyLock, Mutex, Weak,
    atomic::{AtomicU64, Ordering},
};
use std::{collections::HashMap, time::Duration};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, broadcast};

pub const DEFAULT_MAX_WATCH_MS: f64 = 21_600_000.0;
pub const MAX_CONCURRENT_WATCHERS: usize = 50;
pub const SENTINEL_GRACE_MS: f64 = 250.0;
pub type ExitListener = Arc<dyn Fn(Option<f64>) -> Result<(), String> + Send + Sync>;
pub type OutputListener = Arc<dyn Fn(&[u16]) -> Result<(), String> + Send + Sync>;
/// Registration only attaches a listener; it must not emit output synchronously.
pub trait MonitorableSurface: Send + Sync {
    fn add_exit_listener(&self, _listener: ExitListener) {}
    fn remove_exit_listener(&self, _listener: &ExitListener) -> Result<(), String> {
        Ok(())
    }
    fn add_output_listener(&self, listener: OutputListener);
    fn remove_output_listener(&self, listener: &OutputListener) -> Result<(), String>;
}
pub type TimerCallback = Box<dyn FnOnce() -> Result<(), String> + Send>;
pub type CancelTimer = Arc<dyn Fn() + Send + Sync>;
pub type Schedule = Arc<dyn Fn(f64, TimerCallback) -> CancelTimer + Send + Sync>;
pub type WarningSink = Arc<dyn Fn(Utf16Text) + Send + Sync>;
pub type SimpleCallback = Arc<dyn Fn() -> Result<(), String> + Send + Sync>;
pub type OutputCallback = Arc<dyn Fn(Utf16Text) -> Result<(), String> + Send + Sync>;
pub type CompletionCallback = Arc<dyn Fn(Completion) -> Result<(), String> + Send + Sync>;
pub type ShouldNotify = Arc<dyn Fn() -> bool + Send + Sync>;
pub type CompletionHandler =
    Arc<dyn Fn(BackgroundCommandResult) -> BoxFuture<'static, Result<(), String>> + Send + Sync>;
#[derive(Clone, Debug)]
pub struct Completion {
    pub exit_code: Option<f64>,
    pub output: Utf16Text,
    pub timed_out: bool,
}
#[derive(Clone, Debug)]
pub struct BackgroundCommandResult {
    pub session_id: String,
    pub terminal_id: String,
    pub command: String,
    pub exit_code: Option<f64>,
    pub output: Utf16Text,
    pub duration_ms: f64,
    pub timed_out: bool,
}
pub struct TrackOptions {
    pub session_id: String,
    pub terminal_id: String,
    pub command: String,
    pub surface: Arc<dyn MonitorableSurface>,
    pub execution_id: Option<String>,
    pub on_cancel: Option<SimpleCallback>,
    pub on_timeout: Option<SimpleCallback>,
    pub completion_token: Option<String>,
    pub shell: String,
    pub max_watch_ms: Option<f64>,
    pub initial_output: Vec<u16>,
    pub started_at: Option<f64>,
    pub on_output: Option<OutputCallback>,
    pub should_notify: Option<ShouldNotify>,
    pub on_complete: Option<CompletionCallback>,
    pub on_stop: Option<SimpleCallback>,
}
pub struct ExternalOptions {
    pub session_id: String,
    pub terminal_id: String,
    pub command: String,
    pub started_at: f64,
    pub should_notify: Option<ShouldNotify>,
    pub on_cancel: Option<SimpleCallback>,
    pub execution_id: Option<String>,
    pub get_output: Option<Arc<dyn Fn() -> Utf16Text + Send + Sync>>,
}
pub(crate) type SettlementHandler =
    Arc<dyn Fn(TerminalSettlement) -> BoxFuture<'static, ()> + Send + Sync>;

pub(crate) struct TerminalSettlement {
    pub owner_id: String,
    pub session_id: String,
    pub terminal_id: String,
    pub execution_id: String,
    pub outcome: TerminalOutcome,
    pub duration_ms: f64,
}

pub(crate) enum TerminalOutcome {
    Exited {
        command: String,
        completion: Completion,
    },
    Closed,
}

#[derive(Clone, Debug)]
pub struct ExecutionSnapshot {
    pub terminal_id: String,
    pub execution_id: String,
    pub status: String,
    pub output: Utf16Text,
    pub exit_code: Option<f64>,
    pub duration_ms: f64,
}
fn tail(mut text: Vec<u16>, max: usize) -> Vec<u16> {
    if text.len() > max {
        text.drain(..text.len() - max);
    }
    text
}
#[derive(Clone)]
pub struct BackgroundCommandMonitor {
    core: Arc<Core>,
}
struct Core {
    active: Mutex<Vec<Arc<Entry>>>,
    handler: Mutex<Option<CompletionHandler>>,
    settlement_handler: Mutex<Option<SettlementHandler>>,
    settling: Mutex<HashMap<u64, (String, String, String)>>,
    slots: Arc<Semaphore>,
    next_id: AtomicU64,
    clock: Clock,
    schedule: Schedule,
    warn: WarningSink,
    notifications: Mutex<Vec<tokio::task::JoinHandle<()>>>,
    history: Mutex<Vec<(String, ExecutionSnapshot)>>,
    watcher_ends: broadcast::Sender<String>,
}
struct Entry {
    id: u64,
    session: String,
    terminal: String,
    kind: EntryKind,
}
enum EntryKind {
    Surface(Arc<SurfaceWatch>),
    External(Arc<ExternalWatch>),
}
impl Entry {
    fn cancel(&self) -> Result<(), String> {
        match &self.kind {
            EntryKind::Surface(w) => {
                if let Some(cancel) = &w.options.on_cancel {
                    cancel()?;
                }
                w.cleanup()
            }
            EntryKind::External(w) => w.cancel(),
        }
    }
    fn execution_id(&self) -> &str {
        let execution_id = match &self.kind {
            EntryKind::Surface(watch) => &watch.options.execution_id,
            EntryKind::External(watch) => &watch.options.execution_id,
        };
        execution_id.as_deref().unwrap_or(&self.terminal)
    }
    fn snapshot(&self) -> ExecutionSnapshot {
        match &self.kind {
            EntryKind::Surface(w) => w.snapshot("running", None),
            EntryKind::External(w) => w.snapshot("running", None, None),
        }
    }
    fn shutdown(&self) {
        match &self.kind {
            EntryKind::Surface(w) => w.shutdown(),
            EntryKind::External(w) => w.shutdown(),
        }
    }
}
struct SurfaceState {
    raw: Vec<u16>,
    finished: bool,
    stopped: bool,
    grace_pending: bool,
    timer: Option<CancelTimer>,
    grace: Option<CancelTimer>,
}
struct SurfaceWatch {
    id: u64,
    core: Weak<Core>,
    options: TrackOptions,
    started_at: f64,
    state: Mutex<SurfaceState>,
    listener: Mutex<Option<OutputListener>>,
    exit_listener: Mutex<Option<ExitListener>>,
    slot: Mutex<Option<OwnedSemaphorePermit>>,
}
struct ExternalWatch {
    id: u64,
    core: Weak<Core>,
    options: ExternalOptions,
    owner_id: Option<String>,
    runtime: tokio::runtime::Handle,
    settled: Mutex<bool>,
    slot: Mutex<Option<OwnedSemaphorePermit>>,
    task: Mutex<Option<tokio::task::AbortHandle>>,
}
pub struct HandlerSubscription {
    core: Weak<Core>,
    handler: CompletionHandler,
}
impl HandlerSubscription {
    pub fn unsubscribe(&self) {
        if let Some(core) = self.core.upgrade() {
            let mut current = core.handler.lock().unwrap();
            if current
                .as_ref()
                .is_some_and(|h| Arc::ptr_eq(h, &self.handler))
            {
                current.take();
            }
        }
    }
}
fn default_schedule() -> Schedule {
    Arc::new(|milliseconds, callback| {
        let delay = if milliseconds.is_finite() && milliseconds > 0.0 {
            milliseconds
        } else {
            0.0
        };
        let delay = std::time::Duration::from_secs_f64((delay / 1000.0).min(u32::MAX as f64));
        let task = tokio::spawn(async move {
            tokio::time::sleep(delay).await;
            let _ = callback();
        });
        let abort = task.abort_handle();
        Arc::new(move || abort.abort())
    })
}
fn number_text(n: f64) -> String {
    if n.is_nan() {
        "NaN".into()
    } else if n == f64::INFINITY {
        "Infinity".into()
    } else if n == f64::NEG_INFINITY {
        "-Infinity".into()
    } else {
        ryu_js::Buffer::new().format(n).to_string()
    }
}
fn format_execution_reference(terminal: &str, execution: &str, status: &str) -> String {
    format!(
        "Background terminal {status} · terminal {}, execution {}",
        serde_json::Value::from(terminal),
        serde_json::Value::from(execution),
    )
}
fn warning_parts(before: &str, command: &str, after: &str) -> Utf16Text {
    Utf16Text(
        before
            .encode_utf16()
            .chain(command.encode_utf16().take(80))
            .chain(after.encode_utf16())
            .collect(),
    )
}
impl Default for BackgroundCommandMonitor {
    fn default() -> Self {
        Self::new()
    }
}
impl BackgroundCommandMonitor {
    pub fn new() -> Self {
        Self::with_options(
            default_clock(),
            default_schedule(),
            Arc::new(|m| eprintln!("{}", String::from_utf16_lossy(&m.0))),
        )
    }
    pub fn with_options(clock: Clock, schedule: Schedule, warn: WarningSink) -> Self {
        Self {
            core: Arc::new(Core {
                active: Mutex::new(vec![]),
                handler: Mutex::new(None),
                settlement_handler: Mutex::new(None),
                settling: Mutex::new(HashMap::new()),
                slots: Arc::new(Semaphore::new(MAX_CONCURRENT_WATCHERS)),
                next_id: AtomicU64::new(1),
                clock,
                schedule,
                warn,
                notifications: Mutex::new(vec![]),
                history: Mutex::new(vec![]),
                watcher_ends: broadcast::channel(MAX_CONCURRENT_WATCHERS * 2).0,
            }),
        }
    }
    /// Observe the session whose watcher was removed, including cancellation and expiry.
    pub(crate) fn subscribe_watcher_ends(&self) -> broadcast::Receiver<String> {
        self.core.watcher_ends.subscribe()
    }
    pub(crate) fn running_execution_references(&self, session: &str) -> Vec<String> {
        self.core
            .active
            .lock()
            .unwrap()
            .iter()
            .filter(|entry| entry.session == session)
            .map(|entry| {
                format_execution_reference(&entry.terminal, entry.execution_id(), "running")
            })
            .collect()
    }
    /// The scheduler needs references and status only. Do not copy command
    /// output (or invoke an arbitrary watcher callback) to build the prompt.
    pub(crate) fn chat_executions(&self, owner: &str, session: &str) -> Vec<ExecutionSnapshot> {
        let active = self.core.active.lock().unwrap().clone();
        let mut views = Vec::new();
        for entry in active {
            if entry.session == session
                && let EntryKind::External(w) = &entry.kind
                && w.owner_id.as_deref() == Some(owner)
            {
                views.push(ExecutionSnapshot {
                    terminal_id: entry.terminal.clone(),
                    execution_id: entry.execution_id().into(),
                    status: "running".into(),
                    output: "".into(),
                    exit_code: None,
                    duration_ms: 0.0,
                });
            }
        }
        let history = self.core.history.lock().unwrap();
        for (_, view) in history.iter().filter(|(s, _)| s == session) {
            views.push(ExecutionSnapshot {
                terminal_id: view.terminal_id.clone(),
                execution_id: view.execution_id.clone(),
                status: view.status.clone(),
                output: "".into(),
                exit_code: view.exit_code,
                duration_ms: view.duration_ms,
            });
        }
        views
    }

    pub fn inspect_execution(
        &self,
        session: &str,
        terminal: &str,
        execution: &str,
    ) -> Option<ExecutionSnapshot> {
        let entries = self.core.active.lock().unwrap().clone();
        for e in entries {
            if e.session == session && e.terminal == terminal {
                let snapshot = e.snapshot();
                if snapshot.execution_id == execution {
                    return Some(snapshot);
                }
            }
        }
        self.core
            .history
            .lock()
            .unwrap()
            .iter()
            .rev()
            .find(|(s, v)| s == session && v.terminal_id == terminal && v.execution_id == execution)
            .map(|(_, v)| v.clone())
    }
    pub(crate) fn execution_blocks_loop(
        &self,
        session: &str,
        terminal: &str,
        execution: &str,
    ) -> bool {
        // Read the active list before the settling list. The watcher enters the
        // settling list before it leaves the active list.
        self.inspect_execution(session, terminal, execution)
            .is_some_and(|snapshot| snapshot.status == "running")
            || self
                .core
                .settling
                .lock()
                .unwrap()
                .values()
                .any(|(s, t, e)| s == session && t == terminal && e == execution)
    }

    pub fn cancel_execution(
        &self,
        session: &str,
        terminal: &str,
        execution: &str,
    ) -> Result<Option<ExecutionSnapshot>, String> {
        let entries = self.core.active.lock().unwrap().clone();
        for e in entries {
            if e.session != session || e.terminal != terminal {
                continue;
            }
            if e.execution_id() != execution {
                continue;
            }
            if let EntryKind::External(watcher) = &e.kind {
                watcher.cancel()?;
                break;
            }
            let mut snapshot = e.snapshot();
            e.cancel()?;
            snapshot.status = "cancelled".into();
            self.core.remember(session, snapshot.clone());
            return Ok(Some(snapshot));
        }
        Ok(self.inspect_execution(session, terminal, execution))
    }
    pub fn active_count(&self) -> usize {
        self.core.active.lock().unwrap().len()
    }
    pub fn has_watcher_for_terminal(&self, id: &str) -> bool {
        self.core
            .active
            .lock()
            .unwrap()
            .iter()
            .any(|e| e.terminal == id)
    }
    pub fn set_completion_handler(&self, handler: CompletionHandler) -> HandlerSubscription {
        *self.core.handler.lock().unwrap() = Some(handler.clone());
        HandlerSubscription {
            core: Arc::downgrade(&self.core),
            handler,
        }
    }
    pub(crate) fn set_settlement_handler(&self, handler: SettlementHandler) {
        *self.core.settlement_handler.lock().unwrap() = Some(handler);
    }
    pub fn report_completion(&self, result: BackgroundCommandResult) {
        self.core.invoke(result);
    }
    pub fn track(&self, options: TrackOptions) -> bool {
        let permit = match self.core.slots.clone().try_acquire_owned() {
            Ok(p) => p,
            Err(_) => {
                (self.core.warn)(warning_parts(
                    "[background-command] refusing to watch \"",
                    &options.command,
                    &format!(
                        "\" — already watching {} commands (cap {})",
                        self.active_count(),
                        MAX_CONCURRENT_WATCHERS
                    ),
                ));
                return false;
            }
        };
        let id = self.core.next_id.fetch_add(1, Ordering::Relaxed);
        let started_at = options
            .started_at
            .unwrap_or_else(|| (self.core.clock)() as f64);
        let raw = tail(options.initial_output.clone(), 64_000);
        let delay = options.max_watch_ms.unwrap_or(DEFAULT_MAX_WATCH_MS);
        let watcher = Arc::new(SurfaceWatch {
            id,
            core: Arc::downgrade(&self.core),
            options,
            started_at,
            state: Mutex::new(SurfaceState {
                raw,
                finished: false,
                stopped: false,
                grace_pending: false,
                timer: None,
                grace: None,
            }),
            listener: Mutex::new(None),
            exit_listener: Mutex::new(None),
            slot: Mutex::new(Some(permit)),
        });
        let weak = Arc::downgrade(&watcher);
        let listener: OutputListener = Arc::new(move |data| match weak.upgrade() {
            Some(w) => w.output(data),
            None => Ok(()),
        });
        *watcher.listener.lock().unwrap() = Some(listener.clone());
        watcher.options.surface.add_output_listener(listener);
        let weak_exit = Arc::downgrade(&watcher);
        let exit: ExitListener = Arc::new(move |code| match weak_exit.upgrade() {
            Some(w) => w.finish(code),
            None => Ok(()),
        });
        *watcher.exit_listener.lock().unwrap() = Some(exit.clone());
        watcher.options.surface.add_exit_listener(exit);
        if !self.core.register(Entry {
            id,
            session: watcher.options.session_id.clone(),
            terminal: watcher.options.terminal_id.clone(),
            kind: EntryKind::Surface(watcher.clone()),
        }) {
            watcher.shutdown();
            return false;
        }
        let weak = Arc::downgrade(&watcher);
        let cancel = (self.core.schedule)(
            delay,
            Box::new(move || match weak.upgrade() {
                Some(w) => w.expire(),
                None => Ok(()),
            }),
        );
        let mut state = watcher.state.lock().unwrap();
        if state.stopped {
            cancel();
        } else {
            state.timer = Some(cancel);
        }
        let has_initial = !state.raw.is_empty();
        drop(state);
        if has_initial {
            tokio::spawn(async move {
                let _ = watcher.output(&[]);
            });
        }
        true
    }
    /// The caller retains ownership of the process; cancelling only detaches this observation.
    pub fn track_external(
        &self,
        options: ExternalOptions,
        future: BoxFuture<'static, Result<Completion, String>>,
    ) -> bool {
        self.track_external_with_owner(None, options, future)
    }

    pub(crate) fn track_chat_external(
        &self,
        owner_id: String,
        options: ExternalOptions,
        future: BoxFuture<'static, Result<Completion, String>>,
    ) -> bool {
        self.track_external_with_owner(Some(owner_id), options, future)
    }

    fn track_external_with_owner(
        &self,
        owner_id: Option<String>,
        options: ExternalOptions,
        future: BoxFuture<'static, Result<Completion, String>>,
    ) -> bool {
        let Ok(permit) = self.core.slots.clone().try_acquire_owned() else {
            return false;
        };
        let id = self.core.next_id.fetch_add(1, Ordering::Relaxed);
        let watcher = Arc::new(ExternalWatch {
            id,
            core: Arc::downgrade(&self.core),
            options,
            owner_id,
            runtime: tokio::runtime::Handle::current(),
            settled: Mutex::new(false),
            slot: Mutex::new(Some(permit)),
            task: Mutex::new(None),
        });
        if !self.core.register(Entry {
            id,
            session: watcher.options.session_id.clone(),
            terminal: watcher.options.terminal_id.clone(),
            kind: EntryKind::External(watcher.clone()),
        }) {
            return false;
        }
        let observed = watcher.clone();
        let task = watcher.runtime.spawn(async move {
            observed.resolve(future.await);
        });
        let abort = task.abort_handle();
        let settled = watcher.settled.lock().unwrap();
        if *settled {
            abort.abort();
        } else {
            *watcher.task.lock().unwrap() = Some(abort);
        }
        true
    }
    pub fn stop_for_session(&self, session: &str) -> Result<(), String> {
        let entries = self
            .core
            .active
            .lock()
            .unwrap()
            .iter()
            .filter(|e| e.session == session)
            .cloned()
            .collect::<Vec<_>>();
        for entry in entries {
            entry.cancel()?;
        }
        Ok(())
    }
    pub fn clear_for_tests(&self) -> Result<(), String> {
        let entries = self.core.active.lock().unwrap().clone();
        for entry in entries {
            entry.cancel()?;
        }
        self.core.active.lock().unwrap().clear();
        self.core.handler.lock().unwrap().take();
        self.core.history.lock().unwrap().clear();
        Ok(())
    }
    /// Drain already queued sink calls while the monitor remains open.
    pub async fn drain_notifications(&self) {
        loop {
            let tasks = std::mem::take(&mut *self.core.notifications.lock().unwrap());
            if tasks.is_empty() {
                break;
            }
            for task in tasks {
                let _ = task.await;
            }
        }
    }

    pub(crate) fn close(&self) {
        self.core.slots.close();
    }

    /// Settle the remaining watchers and let their receipts reach the database.
    pub(crate) async fn shutdown(&self, grace: Duration) -> Result<(), String> {
        self.close();
        let entries = self.core.active.lock().unwrap().clone();
        let mut failure = None;
        for entry in entries {
            if let Err(error) = entry.cancel() {
                entry.shutdown();
                self.core.remove(entry.id);
                failure.get_or_insert(error);
            }
        }
        let deadline = tokio::time::Instant::now() + grace;
        let mut tasks = std::mem::take(&mut *self.core.notifications.lock().unwrap());
        for (index, task) in tasks.iter_mut().enumerate() {
            if tokio::time::timeout_at(deadline, task).await.is_err() {
                for pending in &tasks[index..] {
                    pending.abort();
                }
                return Err("Background terminal receipt drain exceeded cleanup deadline".into());
            }
        }
        failure.map_or(Ok(()), Err)
    }
}
impl Core {
    fn register(&self, entry: Entry) -> bool {
        let mut active = self.active.lock().unwrap();
        if self.slots.is_closed() {
            return false;
        }
        active.push(Arc::new(entry));
        true
    }

    fn remember(&self, session: &str, value: ExecutionSnapshot) {
        let mut h = self.history.lock().unwrap();
        h.retain(|(s, v)| {
            s != session
                || v.terminal_id != value.terminal_id
                || v.execution_id != value.execution_id
        });
        h.push((session.into(), value));
        if h.len() > 100 {
            h.remove(0);
        }
    }
    fn detach(&self, id: u64) -> Option<Arc<Entry>> {
        let mut active = self.active.lock().unwrap();
        active
            .iter()
            .position(|entry| entry.id == id)
            .map(|index| active.remove(index))
    }
    fn remove(&self, id: u64) {
        if let Some(entry) = self.detach(id) {
            let _ = self.watcher_ends.send(entry.session.clone());
        }
    }
    fn invoke(&self, result: BackgroundCommandResult) {
        let handler = self.handler.lock().unwrap().clone();
        let Some(handler) = handler else {
            (self.warn)(warning_parts(
                &format!("[background-command] {}: \"", result.terminal_id),
                &result.command,
                "\" finished but no completion handler is registered — the agent will not be notified",
            ));
            return;
        };
        let mut tasks = self.notifications.lock().unwrap();
        if self.slots.is_closed() {
            return;
        }
        tasks.retain(|task| !task.is_finished());
        tasks.push(tokio::spawn(async move {
            let _ = handler(result).await;
        }));
    }
}
impl Drop for Core {
    fn drop(&mut self) {
        for entry in self.active.get_mut().unwrap().drain(..) {
            entry.shutdown();
        }
    }
}
impl SurfaceWatch {
    fn snapshot(&self, status: &str, code: Option<f64>) -> ExecutionSnapshot {
        let raw = self.state.lock().unwrap().raw.clone();
        ExecutionSnapshot {
            terminal_id: self.options.terminal_id.clone(),
            execution_id: self
                .options
                .execution_id
                .clone()
                .unwrap_or_else(|| self.options.terminal_id.clone()),
            status: status.into(),
            output: extract_completion_output(&raw, &self.options.command, &self.options.shell),
            exit_code: code,
            duration_ms: self
                .core
                .upgrade()
                .map_or(0.0, |c| (c.clock)() as f64 - self.started_at),
        }
    }
    fn stop(&self) -> bool {
        let (timer, grace) = {
            let mut s = self.state.lock().unwrap();
            if s.stopped {
                return false;
            }
            s.stopped = true;
            (s.timer.take(), s.grace.take())
        };
        if let Some(cancel) = timer {
            cancel();
        }
        if let Some(cancel) = grace {
            cancel();
        }
        if let Some(listener) = self.listener.lock().unwrap().as_ref() {
            let _ = self.options.surface.remove_output_listener(listener);
        }
        if let Some(listener) = self.exit_listener.lock().unwrap().as_ref() {
            let _ = self.options.surface.remove_exit_listener(listener);
        }
        true
    }
    fn cleanup(&self) -> Result<(), String> {
        if !self.stop() {
            return Ok(());
        }
        if let Some(core) = self.core.upgrade() {
            core.remove(self.id);
        }
        self.slot.lock().unwrap().take();
        if let Some(on_stop) = &self.options.on_stop {
            on_stop()?;
        }
        Ok(())
    }
    fn shutdown(&self) {
        self.stop();
        self.slot.lock().unwrap().take();
    }
    fn expire(&self) -> Result<(), String> {
        if let Some(core) = self.core.upgrade() {
            let minutes =
                (self.options.max_watch_ms.unwrap_or(DEFAULT_MAX_WATCH_MS) / 60000.0 + 0.5).floor();
            (core.warn)(warning_parts(
                &format!(
                    "[background-command] {}: giving up on \"",
                    self.options.terminal_id
                ),
                &self.options.command,
                &format!(
                    "\" after {}min — no completion marker seen",
                    number_text(minutes)
                ),
            ));
        }
        if let Some(timeout) = &self.options.on_timeout {
            timeout()?;
            self.finish_outcome(None, true)
        } else {
            self.cleanup()
        }
    }
    fn finish(&self, exit_code: Option<f64>) -> Result<(), String> {
        self.finish_outcome(exit_code, false)
    }
    fn finish_outcome(&self, exit_code: Option<f64>, timed_out: bool) -> Result<(), String> {
        let raw = {
            let mut s = self.state.lock().unwrap();
            if s.finished || s.stopped {
                return Ok(());
            }
            s.finished = true;
            s.raw.clone()
        };
        let output = extract_completion_output(&raw, &self.options.command, &self.options.shell);
        if let Some(core) = self.core.upgrade() {
            core.remember(
                &self.options.session_id,
                self.snapshot(
                    if timed_out {
                        "timed_out"
                    } else if exit_code == Some(0.0) {
                        "completed"
                    } else {
                        "failed"
                    },
                    exit_code,
                ),
            );
        }
        if let Some(on_complete) = &self.options.on_complete {
            let _ = on_complete(Completion {
                exit_code,
                output: output.clone(),
                timed_out,
            });
        }
        self.cleanup()?;
        if self.options.should_notify.as_ref().is_some_and(|f| !f()) {
            return Ok(());
        }
        if let Some(core) = self.core.upgrade() {
            core.invoke(BackgroundCommandResult {
                session_id: self.options.session_id.clone(),
                terminal_id: self.options.terminal_id.clone(),
                command: self.options.command.clone(),
                exit_code,
                output,
                duration_ms: (core.clock)() as f64 - self.started_at,
                timed_out,
            });
        }
        Ok(())
    }
    fn output(self: &Arc<Self>, data: &[u16]) -> Result<(), String> {
        let raw = {
            let mut s = self.state.lock().unwrap();
            if s.finished || s.stopped {
                return Ok(());
            }
            s.raw.extend_from_slice(data);
            if s.raw.len() > 64_000 {
                let excess = s.raw.len() - 64_000;
                s.raw.drain(..excess);
            }
            s.raw.clone()
        };
        if let Some(on_output) = &self.options.on_output {
            on_output(Utf16Text(raw))?;
        }
        // A callback or concurrent owner can cancel while output is being delivered.
        if self.state.lock().unwrap().stopped {
            return Ok(());
        }
        let raw = String::from_utf16_lossy(&self.state.lock().unwrap().raw);
        if let Some(token) = self
            .options
            .completion_token
            .as_deref()
            .filter(|s| !s.is_empty())
        {
            let pattern = format!("{}:(-?[0-9]+)", regex::escape(token));
            let re = Regex::new(&pattern).expect("escaped sentinel");
            if let Some(found) = re.captures(&raw) {
                return self.finish(found[1].parse::<f64>().ok().filter(|n| !n.is_nan()));
            }
        }
        static OSC: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"\x1b\]633;D;(-?[0-9]*)(?:\x07|\x1b\\)").unwrap());
        let Some(found) = OSC.captures(&raw) else {
            return Ok(());
        };
        let code = if found[1].is_empty() {
            Some(0.0)
        } else {
            found[1].parse::<f64>().ok().filter(|n| !n.is_nan())
        };
        if self
            .options
            .completion_token
            .as_ref()
            .is_some_and(|s| !s.is_empty())
        {
            let Some(core) = self.core.upgrade() else {
                return Ok(());
            };
            {
                let mut s = self.state.lock().unwrap();
                if s.grace_pending {
                    return Ok(());
                }
                s.grace_pending = true;
            }
            let weak = Arc::downgrade(self);
            let cancel = (core.schedule)(
                SENTINEL_GRACE_MS,
                Box::new(move || match weak.upgrade() {
                    Some(w) => w.finish(code),
                    None => Ok(()),
                }),
            );
            let mut s = self.state.lock().unwrap();
            if s.stopped || s.finished {
                cancel();
            } else {
                s.grace = Some(cancel);
            }
            Ok(())
        } else {
            self.finish(code)
        }
    }
}
impl Drop for SurfaceWatch {
    fn drop(&mut self) {
        self.shutdown();
    }
}
impl ExternalWatch {
    fn snapshot(
        &self,
        status: &str,
        code: Option<f64>,
        output: Option<Utf16Text>,
    ) -> ExecutionSnapshot {
        ExecutionSnapshot {
            terminal_id: self.options.terminal_id.clone(),
            execution_id: self
                .options
                .execution_id
                .clone()
                .unwrap_or_else(|| self.options.terminal_id.clone()),
            status: status.into(),
            exit_code: code,
            output: Utf16Text(tail(
                output
                    .unwrap_or_else(|| {
                        self.options
                            .get_output
                            .as_ref()
                            .map_or_else(|| Utf16Text(vec![]), |f| f())
                    })
                    .0,
                16_000,
            )),
            duration_ms: self
                .core
                .upgrade()
                .map_or(0.0, |c| (c.clock)() as f64 - self.options.started_at),
        }
    }
    fn cancel(&self) -> Result<(), String> {
        let mut settled = self.settled.lock().unwrap();
        if *settled {
            return Ok(());
        }
        *settled = true;
        if let Some(abort) = self.task.lock().unwrap().as_ref() {
            abort.abort();
        }
        let cancellation = self
            .options
            .on_cancel
            .as_ref()
            .map_or(Ok(()), |cancel| cancel());
        self.finish("cancelled", None);
        cancellation
    }
    fn shutdown(&self) {
        if let Some(abort) = self.task.lock().unwrap().as_ref() {
            abort.abort();
        }
        self.slot.lock().unwrap().take();
    }
    fn resolve(&self, result: Result<Completion, String>) {
        let mut settled = self.settled.lock().unwrap();
        if *settled {
            return;
        }
        *settled = true;
        let status = match &result {
            Ok(result) if result.timed_out => "timed_out",
            Ok(result) if result.exit_code == Some(0.0) => "completed",
            _ => "failed",
        };
        self.finish(status, result.ok());
    }
    fn finish(&self, status: &str, result: Option<Completion>) {
        let slot = self.slot.lock().unwrap().take();
        let Some(core) = self.core.upgrade() else {
            return;
        };
        let snapshot = self.snapshot(
            status,
            result.as_ref().and_then(|result| result.exit_code),
            result.as_ref().map(|result| result.output.clone()),
        );
        let duration_ms = snapshot.duration_ms;
        let execution_id = snapshot.execution_id.clone();
        let handler = core.settlement_handler.lock().unwrap().clone();
        if self.owner_id.is_some() && handler.is_some() {
            core.settling.lock().unwrap().insert(
                self.id,
                (
                    self.options.session_id.clone(),
                    self.options.terminal_id.clone(),
                    execution_id.clone(),
                ),
            );
        }
        core.remember(&self.options.session_id, snapshot);
        if let (Some(owner_id), Some(handler)) = (&self.owner_id, handler) {
            let settlement = TerminalSettlement {
                owner_id: owner_id.clone(),
                session_id: self.options.session_id.clone(),
                terminal_id: self.options.terminal_id.clone(),
                execution_id,
                outcome: match result {
                    Some(completion) => TerminalOutcome::Exited {
                        command: self.options.command.clone(),
                        completion,
                    },
                    None => TerminalOutcome::Closed,
                },
                duration_ms,
            };
            let weak = Arc::downgrade(&core);
            let id = self.id;
            // Cancellation can arrive on a short-lived tool runtime. Deliver the
            // receipt and wakeup on the runtime that owns the watcher instead.
            // Shutdown snapshots this list before draining. An owned watcher stays
            // on it until the receipt task is registered, even if it just exited.
            let mut active = core.active.lock().unwrap();
            let mut tasks = core.notifications.lock().unwrap();
            tasks.retain(|task| !task.is_finished());
            tasks.push(self.runtime.spawn(async move {
                let session = settlement.session_id.clone();
                handler(settlement).await;
                // Include settlements in the watcher limit while dispatch is backed up.
                drop(slot);
                if let Some(core) = weak.upgrade() {
                    core.settling.lock().unwrap().remove(&id);
                    let _ = core.watcher_ends.send(session);
                }
            }));
            active.retain(|entry| entry.id != self.id);
        } else {
            drop(slot);
            core.remove(self.id);
            if let Some(result) = result
                && !self
                    .options
                    .should_notify
                    .as_ref()
                    .is_some_and(|notify| !notify())
            {
                core.invoke(BackgroundCommandResult {
                    session_id: self.options.session_id.clone(),
                    terminal_id: self.options.terminal_id.clone(),
                    command: self.options.command.clone(),
                    exit_code: result.exit_code,
                    output: result.output,
                    duration_ms,
                    timed_out: result.timed_out,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn owned_watcher_delivers_one_settlement_before_waking_the_chat() {
        let monitor = BackgroundCommandMonitor::new();
        let mut ended = monitor.subscribe_watcher_ends();
        let (settled, mut receipts) = tokio::sync::mpsc::unbounded_channel();
        let release = Arc::new(Semaphore::new(0));
        let handler_release = release.clone();
        monitor.set_settlement_handler(Arc::new(move |receipt| {
            let settled = settled.clone();
            let release = handler_release.clone();
            Box::pin(async move {
                settled.send(receipt).unwrap();
                release.acquire().await.unwrap().forget();
            })
        }));
        for (execution, cancel) in [("completed", false), ("cancelled", true)] {
            let (finish, completion) = tokio::sync::oneshot::channel();
            assert!(monitor.track_chat_external(
                "user".into(),
                ExternalOptions {
                    session_id: "chat".into(),
                    terminal_id: "terminal".into(),
                    command: "private command".into(),
                    started_at: 0.0,
                    should_notify: None,
                    on_cancel: None,
                    execution_id: Some(execution.into()),
                    get_output: None,
                },
                Box::pin(async move { completion.await.map_err(|error| error.to_string()) }),
            ));
            assert!(
                monitor
                    .cancel_execution("sibling", "terminal", execution)
                    .unwrap()
                    .is_none()
            );
            if cancel {
                assert_eq!(
                    monitor
                        .cancel_execution("chat", "terminal", execution)
                        .unwrap()
                        .unwrap()
                        .status,
                    execution
                );
            }
            let _ = finish.send(Completion {
                exit_code: Some(0.0),
                output: Utf16Text(vec![]),
                timed_out: false,
            });
            let receipt = tokio::time::timeout(std::time::Duration::from_secs(2), receipts.recv())
                .await
                .unwrap()
                .unwrap();
            assert!(monitor.execution_blocks_loop("chat", "terminal", execution));
            assert!(!monitor.execution_blocks_loop("sibling", "terminal", execution));
            assert!(ended.try_recv().is_err());
            assert_eq!(
                monitor.core.slots.available_permits(),
                MAX_CONCURRENT_WATCHERS - 1
            );
            release.add_permits(1);
            assert_eq!(
                tokio::time::timeout(std::time::Duration::from_secs(2), ended.recv())
                    .await
                    .unwrap()
                    .unwrap(),
                "chat"
            );
            assert!(!monitor.execution_blocks_loop("chat", "terminal", execution));
            assert_eq!(
                monitor.core.slots.available_permits(),
                MAX_CONCURRENT_WATCHERS
            );
            assert_eq!(receipt.owner_id, "user");
            assert_eq!(receipt.execution_id, execution);
            assert_eq!(receipt.terminal_id, "terminal");
            assert_eq!(matches!(receipt.outcome, TerminalOutcome::Closed), cancel);
            assert_eq!(
                monitor
                    .cancel_execution("chat", "terminal", execution)
                    .unwrap()
                    .unwrap()
                    .status,
                execution
            );
            assert!(receipts.try_recv().is_err());
            assert!(ended.try_recv().is_err());
        }
    }

    #[tokio::test]
    async fn shutdown_cancels_active_watchers_and_drains_owned_receipts() {
        let monitor = BackgroundCommandMonitor::new();
        let (receipt_started, mut receipts) = tokio::sync::mpsc::unbounded_channel();
        let release = Arc::new(Semaphore::new(0));
        let handler_release = release.clone();
        monitor.set_settlement_handler(Arc::new(move |settlement| {
            let receipt_started = receipt_started.clone();
            let release = handler_release.clone();
            Box::pin(async move {
                receipt_started.send(settlement).unwrap();
                release.acquire().await.unwrap().forget();
            })
        }));
        let cancelled = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let options = || ExternalOptions {
            session_id: "chat".into(),
            terminal_id: "terminal".into(),
            command: "test".into(),
            started_at: 0.0,
            should_notify: None,
            on_cancel: Some({
                let cancelled = cancelled.clone();
                Arc::new(move || {
                    cancelled.store(true, Ordering::Release);
                    Ok(())
                })
            }),
            execution_id: Some("shutdown-execution".into()),
            get_output: None,
        };
        assert!(monitor.track_chat_external(
            "user".into(),
            options(),
            Box::pin(std::future::pending()),
        ));
        let closing = monitor.clone();
        let task = tokio::spawn(async move { closing.shutdown(Duration::from_secs(2)).await });
        let receipt = tokio::time::timeout(Duration::from_secs(2), receipts.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(receipt.execution_id, "shutdown-execution");
        assert!(matches!(receipt.outcome, TerminalOutcome::Closed));
        assert!(cancelled.load(Ordering::Acquire));
        assert_eq!(monitor.active_count(), 0);
        assert!(!monitor.track_chat_external(
            "user".into(),
            options(),
            Box::pin(std::future::pending()),
        ));
        assert!(!task.is_finished());
        release.add_permits(1);
        task.await.unwrap().unwrap();
        assert!(!monitor.execution_blocks_loop("chat", "terminal", "shutdown-execution"));
        assert!(receipts.try_recv().is_err());
    }

    #[tokio::test]
    async fn watcher_end_reports_the_session_after_cancellation() {
        let monitor = BackgroundCommandMonitor::new();
        let mut ended = monitor.subscribe_watcher_ends();
        assert!(monitor.track_external(
            ExternalOptions {
                session_id: "owner-session".into(),
                terminal_id: "terminal".into(),
                command: "test".into(),
                started_at: 0.0,
                should_notify: None,
                on_cancel: None,
                execution_id: Some("execution".into()),
                get_output: None,
            },
            Box::pin(std::future::pending()),
        ));
        assert!(
            monitor
                .cancel_execution("foreign-session", "terminal", "execution")
                .unwrap()
                .is_none()
        );
        assert!(ended.try_recv().is_err());
        assert!(
            monitor
                .running_execution_references("foreign-session")
                .is_empty()
        );
        assert_eq!(
            monitor.running_execution_references("owner-session"),
            [r#"Background terminal running · terminal "terminal", execution "execution""#],
        );
        let cancelled = monitor
            .cancel_execution("owner-session", "terminal", "execution")
            .unwrap()
            .unwrap();
        assert_eq!(cancelled.status, "cancelled");
        assert_eq!(ended.try_recv().unwrap(), "owner-session");
        assert!(ended.try_recv().is_err());
        assert!(
            monitor
                .running_execution_references("foreign-session")
                .is_empty()
        );
        assert!(
            monitor
                .running_execution_references("owner-session")
                .is_empty()
        );
    }
}
