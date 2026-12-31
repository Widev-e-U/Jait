//! Gateway-local Docker subprocesses and retained teardown for preview leases.
use super::command::{CommandSpec, run_command};
use super::preview_network::{self, History as NetworkHistory};
use crate::{
    contracts::bounded_json::Utf16Text,
    execution::process_runner::{ProcessCancellation, ProcessPool, ProcessRequest},
    routes::preview::HistoryDirection,
    security::{
        sandbox_background_process::RunnerResult,
        sandbox_manager::{
            BrowserImageAuthority, BrowserImageBuild, ContainerRuntime, PreviewBrowserAuthority,
            PreviewDockerHost, PreviewInteraction, PreviewNetworkGrant, PreviewPageMetrics,
            PreviewPipeControl, SandboxKind, docker_socket_endpoint, is_full_container_id,
        },
    },
    tools::core_io::HostError,
};
use ferridriver_cdp_proto::{self as cdp, page, runtime, target};
use futures_util::future::BoxFuture;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs,
    num::NonZeroU16,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{self, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, DuplexStream},
    process::{Child, ChildStdin, ChildStdout, Command},
    sync::{Semaphore, oneshot, watch},
    time::{Instant, timeout},
};

const MAX_BUFFER: usize = 256 * 1024;
// PNG data can exceed an ordinary control response. The HTTP route applies its own output limit.
const SCREENSHOT_FRAME_LIMIT: usize = 4 * 1024 * 1024;
const MAX_COMMAND_MS: u64 = 30_000;
const CDP_TIMEOUT: Duration = Duration::from_millis(2_500);
const NAVIGATION_TIMEOUT: Duration = Duration::from_secs(30);
const HISTORY_BOUNCE_WINDOW: Duration = Duration::from_millis(400);
const HISTORY_VIEW: &str = "[performance.timeOrigin, document.title, Math.round(scrollX), \
    Math.round(scrollY), document.body?.innerText.length ?? 0]";
const RFB_START_TIMEOUT: Duration = Duration::from_secs(3);
const RFB_STOP_TIMEOUT: Duration = Duration::from_secs(2);
const RFB_STREAM_BUFFER: usize = 32 * 1024;

struct DockerWorkdir(PathBuf);

impl Drop for DockerWorkdir {
    fn drop(&mut self) {
        let _ = fs::remove_dir(&self.0);
    }
}

#[derive(Default)]
pub(super) struct PreviewSupervisor(watch::Sender<usize>);

impl PreviewSupervisor {
    pub(super) fn spawn(&self, task: BoxFuture<'static, Result<(), HostError>>) {
        let tracked = PreviewTask(self.0.clone());
        self.0.send_modify(|pending| *pending += 1);
        tokio::spawn(async move {
            let _tracked = tracked;
            if let Err(error) = task.await {
                eprintln!("Preview browser cleanup failed: {error:?}");
            }
        });
    }

    pub(super) async fn drain(&self) {
        let _ = self.0.subscribe().wait_for(|pending| *pending == 0).await;
    }
}

struct PreviewTask(watch::Sender<usize>);

impl Drop for PreviewTask {
    fn drop(&mut self) {
        self.0.send_modify(|pending| *pending -= 1);
    }
}

pub struct LocalPreviewDockerHost {
    executable: String,
    workdir: Arc<DockerWorkdir>,
    endpoint: String,
    commands: Arc<Semaphore>,
    image_builds: ProcessPool,
    rfb_streams: Arc<Semaphore>,
    supervisor: PreviewSupervisor,
}

mod focus;
mod profiles;
pub(crate) use profiles::DockerProfileLauncher;

impl LocalPreviewDockerHost {
    // Each caller supplies a separately authorized operation. Keep the optional
    // private viewer credential out of argv, diagnostics and the work directory.
    fn run_local(
        &self,
        args: Vec<String>,
        timeout_ms: u64,
        private: Option<(String, Option<String>)>,
    ) -> BoxFuture<'static, Result<String, HostError>> {
        let workdir = self.workdir.clone();
        let mut argv = vec![
            "--config".into(),
            workdir.0.to_str().expect("validated UTF-8").into(),
        ];
        argv.extend(args);
        let spec = CommandSpec {
            program: self.executable.clone(),
            args: argv,
            timeout_ms: timeout_ms.min(MAX_COMMAND_MS),
            max_buffer: MAX_BUFFER,
        };
        let commands = self.commands.clone();
        Box::pin(async move {
            let _permit = commands
                .acquire()
                .await
                .expect("preview command semaphore stays open");
            let mut command = Command::new(&spec.program);
            command
                .env_clear()
                .current_dir(&workdir.0)
                .stdin(Stdio::null());
            if let Some((token, url)) = private {
                command.env("JAIT_VIEWER_TOKEN", token);
                if let Some(url) = url {
                    command.env("JAIT_SIGN_IN_URL", url);
                }
            }
            run_command(&spec, command)
                .await
                .map(|output| output.stdout)
                .map_err(|error| HostError::Error(error.message))
        })
    }

    /// Accept only bootstrap-owned paths. Allocate a private, initially empty
    /// Docker config and working directory under the gateway-owned state path.
    pub fn new(executable: &Path, state_dir: &Path, socket: &Path) -> Result<Self, HostError> {
        if !executable.is_absolute() || !state_dir.is_absolute() {
            return Err(HostError::Error(
                "Preview Docker paths must be absolute".into(),
            ));
        }
        let endpoint = docker_socket_endpoint(socket)?;
        let executable = fs::canonicalize(executable).map_err(path_error)?;
        let executable = executable
            .to_str()
            .filter(|_| executable.is_file())
            .ok_or_else(|| HostError::Error("Invalid preview Docker executable".into()))?
            .to_owned();
        let workdir = fs::canonicalize(state_dir)
            .map_err(path_error)?
            .join(format!("preview-docker-{}", uuid::Uuid::new_v4()));
        if workdir.to_str().is_none() {
            return Err(HostError::Error("Invalid preview Docker state path".into()));
        }
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&workdir)
            .map_err(path_error)?;
        Ok(Self {
            executable,
            workdir: Arc::new(DockerWorkdir(workdir)),
            endpoint,
            commands: Arc::new(Semaphore::new(4)),
            image_builds: ProcessPool::new(NonZeroU16::MIN),
            rfb_streams: Arc::new(Semaphore::new(16)),
            supervisor: PreviewSupervisor::default(),
        })
    }

    /// Start an already verified, lease-owned container over a non-TTY pipe.
    /// The caller retains container teardown ownership. Dropping the pipe
    /// closes its handles and the supervisor terminates and reaps the client.
    pub fn start_attached(&self, id: &str) -> Result<PreviewCdpPipe, HostError> {
        if !is_full_container_id(id) {
            return Err(HostError::Error(
                "Invalid preview Docker container ID".into(),
            ));
        }
        let mut child = self
            .pipe_command()
            .args(["start", "--attach", "--interactive", id])
            .spawn()
            .map_err(|error| HostError::Error(format!("Preview Docker attached start: {error}")))?;
        let (pipe, closed) = PreviewCdpPipe::attach(&mut child);
        let workdir = self.workdir.clone();
        self.supervise_preview(Box::pin(async move {
            let _workdir = workdir;
            tokio::select! {
                result = child.wait() => result.map(|_| ()),
                _ = closed => child.kill().await,
            }
            .map_err(|error| HostError::Error(format!("Preview Docker attached client: {error}")))
        }));
        Ok(pipe)
    }

    fn pipe_command(&self) -> Command {
        let mut command = Command::new(&self.executable);
        command
            .env_clear()
            .current_dir(&self.workdir.0)
            .arg("--config")
            .arg(&self.workdir.0)
            .args(["--host", &self.endpoint])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        command
    }

    fn open_rfb(
        &self,
        id: &str,
        lifetime: watch::Receiver<()>,
    ) -> Result<oneshot::Receiver<Result<DuplexStream, HostError>>, HostError> {
        if !is_full_container_id(id) || lifetime.has_changed().is_err() {
            return Err(rfb_error("invalid or closed lease"));
        }
        let permit = self
            .rfb_streams
            .clone()
            .try_acquire_owned()
            .map_err(|_| rfb_error("connection capacity reached"))?;
        let child = self
            .pipe_command()
            .args([
                "exec",
                "--interactive",
                "--user",
                "65534:65534",
                id,
                "/usr/bin/socat",
                "-t",
                "1",
                "STDIO",
                "UNIX-CONNECT:/tmp/jait-preview-control/rfb.sock",
            ])
            .spawn()
            .map_err(|error| rfb_error(format!("Docker exec: {error}")))?;
        let (ready, receive) = oneshot::channel();
        let workdir = self.workdir.clone();
        self.supervise_preview(Box::pin(async move {
            let (_permit, _workdir) = (permit, workdir);
            relay_rfb(child, lifetime, ready).await
        }));
        Ok(receive)
    }

    /// After closing launch admission, quiescing callers and releasing their
    /// leases, wait for retained launches and any teardown they submit.
    pub async fn drain(&self) {
        self.supervisor.drain().await;
    }
}

/// Bind only after authorizing this browser image build on the local engine.
/// The launcher and the generic Docker command port cannot build images.
pub struct LocalPreviewImageBuilder {
    host: Arc<LocalPreviewDockerHost>,
}

impl LocalPreviewImageBuilder {
    pub fn new(host: Arc<LocalPreviewDockerHost>) -> Self {
        Self { host }
    }
}

impl BrowserImageAuthority for LocalPreviewImageBuilder {
    fn build(
        &self,
        request: BrowserImageBuild,
    ) -> BoxFuture<'static, Result<RunnerResult, HostError>> {
        let host = self.host.clone();
        Box::pin(async move {
            if !matches!(request.runtime(), ContainerRuntime::Docker)
                || request.kind() != SandboxKind::Browser
            {
                return Err(HostError::Error(
                    "Invalid preview image build request".into(),
                ));
            }
            let (mut send, receive) = oneshot::channel();
            let engine = host.clone();
            host.supervise_preview(Box::pin(async move {
                let cancellation = ProcessCancellation::default();
                let build = build_browser_image(&engine, request, cancellation.clone());
                tokio::pin!(build);
                tokio::select! {
                    biased;
                    _ = send.closed() => {
                        cancellation.cancel();
                        build.await?;
                    }
                    result = &mut build => { let _ = send.send(result); }
                }
                Ok(())
            }));
            receive
                .await
                .map_err(|_| HostError::Error("Preview image build interrupted".into()))?
        })
    }
}

// Docker may write Buildx state to the private config directory. Keep that
// directory outside the context and remove both after the client exits.
struct DockerBuildWorkspace(PathBuf);

impl Drop for DockerBuildWorkspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

async fn build_browser_image(
    host: &LocalPreviewDockerHost,
    build: BrowserImageBuild,
    cancellation: ProcessCancellation,
) -> Result<RunnerResult, HostError> {
    let root = host
        .workdir
        .0
        .join(format!("build-{}", uuid::Uuid::new_v4()));
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&root)
        .map_err(path_error)?;
    let workspace = DockerBuildWorkspace(root);
    let config = workspace.0.join("config");
    let context = workspace.0.join("context");
    fs::create_dir(&config).map_err(path_error)?;
    fs::create_dir(&context).map_err(path_error)?;
    let mut argv = vec![
        host.executable.clone(),
        "--config".into(),
        config.to_str().expect("validated UTF-8 parent").into(),
        "--host".into(),
        host.endpoint.clone(),
    ];
    argv.extend(build.argv().into_iter().skip(1));
    let result = host
        .image_builds
        .run(
            ProcessRequest {
                argv,
                cwd: context,
                environment: Default::default(),
                input: Some(build.dockerfile().as_bytes().to_vec()),
                timeout: Duration::from_millis(build.timeout_ms()),
                output_limit: MAX_BUFFER,
            },
            cancellation,
        )
        .await
        .map_err(|error| HostError::Error(format!("Preview image build: {error}")))?;
    Ok(RunnerResult {
        output: Utf16Text(result.output.encode_utf16().collect()),
        exit_code: result.exit_code.map(f64::from),
        timed_out: result.timed_out,
    })
}

async fn relay_rfb(
    mut child: Child,
    mut lifetime: watch::Receiver<()>,
    mut ready: oneshot::Sender<Result<DuplexStream, HostError>>,
) -> Result<(), HostError> {
    let mut input = child.stdin.take().expect("piped preview Docker stdin");
    let mut output = child.stdout.take().expect("piped preview Docker stdout");
    let mut greeting = [0; 12];
    let result = tokio::select! {
        biased;
        _ = lifetime.changed() => Err(rfb_error("lease closed")),
        _ = ready.closed() => Err(rfb_error("connection cancelled")),
        result = timeout(RFB_START_TIMEOUT, output.read_exact(&mut greeting)) => match result {
            Ok(Ok(_)) if matches!(&greeting, b"RFB 003.003\n" | b"RFB 003.007\n" | b"RFB 003.008\n") => Ok(()),
            Ok(_) => Err(rfb_error("invalid or missing protocol greeting")),
            Err(_) => Err(rfb_error("connection timed out")),
        },
    };
    if let Err(error) = result {
        let _ = ready.send(Err(error));
    } else {
        let (client, mut bridge) = io::duplex(RFB_STREAM_BUFFER);
        // The greeting fits in the fresh buffer. Replay it for the client.
        bridge.write_all(&greeting).await.expect("open RFB buffer");
        if ready.send(Ok(client)).is_ok() {
            let (mut client_input, mut client_output) = io::split(bridge);
            tokio::select! {
                biased;
                _ = lifetime.changed() => {},
                _ = io::copy(&mut client_input, &mut input) => {},
                _ = io::copy(&mut output, &mut client_output) => {},
            }
        }
    }
    // Give socat time to handle stdin EOF before reaping the Docker client.
    drop(input);
    drop(output);
    match timeout(RFB_STOP_TIMEOUT, child.wait()).await {
        Ok(result) => result.map(|_| ()),
        Err(_) => child.kill().await,
    }
    .map_err(|error| rfb_error(format!("Docker client cleanup: {error}")))
}

fn rfb_error(message: impl std::fmt::Display) -> HostError {
    HostError::Error(format!("Preview RFB: {message}"))
}

/// A single serialized connection to Chromium's private debugging pipe.
pub struct PreviewCdpPipe {
    io: Option<PreviewCdpIo>,
    id: u64,
}

struct PreviewCdpIo {
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    // A bounded event wait can end between chunks of a frame.
    frame: Vec<u8>,
    frame_state: CdpFrameState,
    page: Option<CdpPageAttachment>,
    capture: Option<PreviewEventCapture>,
    // Idle reads can be preempted while checking capture permission.
    pending_event: Option<Value>,
    _lease: oneshot::Sender<()>,
}

struct CdpPageAttachment {
    target_id: String,
    session_id: String,
}

const MAX_BROWSER_EVENTS: usize = 200;
const MAX_TRACKED_REQUESTS: usize = 200;
const MAX_CAPTURE_CONTEXTS: usize = 200;
const MAX_RUNTIME_EVENT_TEXT: usize = 2048;

struct PreviewEventCapture {
    origin: url::Origin,
    authority: Arc<dyn PreviewBrowserAuthority>,
    requests: VecDeque<(String, PreviewRequest)>,
    network: NetworkHistory,
    public: bool,
    event_grant: Option<Arc<PreviewNetworkGrant>>,
    events: VecDeque<Value>,
    next_id: u64,
    // Older CDP events without a unique document ID still qualify for
    // console attribution, but can never authorize JavaScript evaluation.
    contexts: HashMap<u64, Option<(String, String)>>,
    runtime_ready: bool,
    console: ConsoleCaptureGuard,
}

struct PreviewRequest {
    method: String,
    url: String,
}

struct ConsoleCaptureGuard {
    arrivals: VecDeque<Instant>,
    paused_until: Option<Instant>,
    window: Duration,
    threshold: usize,
    cooldown: Duration,
}

impl Default for ConsoleCaptureGuard {
    fn default() -> Self {
        Self::from_lookup(|name| std::env::var(name).ok())
    }
}

impl ConsoleCaptureGuard {
    fn from_lookup<F: Fn(&str) -> Option<String>>(lookup: F) -> Self {
        let setting = |name, fallback| {
            // TS `parsePositiveIntegerEnv`: `Number.parseInt` prefix
            // semantics ("45abc" -> 45) with JS-whitespace skipping.
            super::playwright_node_bridge::parse_positive_integer_env(
                lookup(name).as_deref(),
                fallback,
            )
        };
        Self {
            arrivals: VecDeque::new(),
            paused_until: None,
            window: Duration::from_millis(setting("BROWSER_CONSOLE_FLOOD_WINDOW_MS", 2000)),
            // No TS-side cap on the env threshold (parsePositiveInteger
            // result is used as-is); clamp only to `usize` range.
            threshold: usize::try_from(setting("BROWSER_CONSOLE_FLOOD_THRESHOLD", 60))
                .unwrap_or(usize::MAX),
            cooldown: Duration::from_millis(setting("BROWSER_CONSOLE_FLOOD_COOLDOWN_MS", 30_000)),
        }
    }

    fn record(&mut self, now: Instant) -> (bool, Option<Value>) {
        if let Some(until) = self.paused_until {
            if now < until {
                return (false, None);
            }
            self.paused_until = None;
            return (
                true,
                Some(json!({"type": "console", "level": "info",
                "text": "Console capture resumed after flood pause."})),
            );
        }
        // `checked_duration_since`: an arrival timestamped after `now`
        // (clock skew between callers) must be kept, as TS's
        // `at - recent[0] > windowMs` keeps negative diffs — the plain
        // `duration_since` would panic on it.
        while self.arrivals.front().is_some_and(|then| {
            now.checked_duration_since(*then)
                .is_some_and(|age| age > self.window)
        }) {
            self.arrivals.pop_front();
        }
        self.arrivals.push_back(now);
        if self.arrivals.len() < self.threshold {
            return (true, None);
        }
        self.arrivals.clear();
        // Saturate instead of checked_add: TS float timestamps never
        // overflow (an absurd env cooldown pauses effectively forever),
        // while None here would silently end the pause on the next event.
        // `tokio::time::Instant` has no `saturating_add`, so fall back to
        // a one-year pause that cannot itself overflow.
        self.paused_until = Some(
            now.checked_add(self.cooldown)
                .unwrap_or_else(|| now + Duration::from_secs(31_536_000)),
        );
        let window = self.window.as_secs_f64().round();
        let cooldown = self.cooldown.as_secs_f64().round();
        let text = format!(
            "Console capture paused for {cooldown}s — the page emitted {} console messages in the last {window}s (flood detected). New console messages are skipped until the cooldown expires.",
            self.threshold
        );
        (
            false,
            Some(json!({"type": "console", "level": "warn", "text": text})),
        )
    }
}

/// Format one CDP RemoteObject console argument the way JS
/// `String(value)` would for primitives (numbers via JS
/// number-to-string, e.g. `1e+21`, not serde's `1e21`); objects/arrays
/// keep compact JSON pending live Playwright `msg.text()` comparison.
fn format_console_arg(arg: &Value) -> String {
    if let Some(value) = arg.get("value") {
        return match value {
            Value::String(text) => text.clone(),
            Value::Number(_) => crate::services::calendar::js_text(value),
            _ => value.to_string(),
        };
    }
    arg["unserializableValue"]
        .as_str()
        .or_else(|| arg["description"].as_str())
        .or_else(|| arg["type"].as_str())
        .unwrap_or("undefined")
        .to_string()
}

impl PreviewEventCapture {
    fn detached(&mut self) {
        self.requests.clear();
        self.network.revoke();
        self.contexts.clear();
        self.runtime_ready = false;
    }

    fn clear(&mut self) {
        self.requests.clear();
        self.network.revoke();
        self.events.clear();
        self.console.arrivals.clear();
        self.console.paused_until = None;
    }

    // A public log belongs to one uninterrupted sharing interval. Check
    // both when ingesting events and when reading an otherwise idle pipe.
    fn events_allowed(&mut self, timestamp: Option<f64>) -> bool {
        if !self.public {
            return true;
        }
        let current = self
            .authority
            .network_grant()
            .filter(|g| !g.revoked.is_cancelled());
        let Some(grant) = current else {
            self.event_grant = None;
            self.clear();
            return false;
        };
        if !self
            .event_grant
            .as_ref()
            .is_some_and(|old| Arc::ptr_eq(old, &grant))
        {
            self.clear();
            self.event_grant = Some(grant.clone());
        }
        timestamp.is_none_or(|t| t >= preview_network::epoch(grant.started_at))
    }

    async fn observe(&mut self, message: &Value) {
        let Some(method) = message["method"].as_str() else {
            return;
        };
        let params = &message["params"];
        if method.starts_with("Runtime.") {
            self.observe_runtime(method, params).await;
            return;
        }
        let Some(id) = params["requestId"]
            .as_str()
            .filter(|id| id.encode_utf16().count() <= 128)
        else {
            return;
        };
        // A request buffered during private control may arrive after sharing
        // resumes. Only requests started within the new grant may enter logs.
        let started = (method == "Network.requestWillBeSent")
            .then(|| params["wallTime"].as_f64().unwrap_or_default());
        if !self.events_allowed(started) {
            return;
        }
        let index = self.requests.iter().position(|(key, _)| key == id);
        if !matches!(
            method,
            "Network.requestWillBeSent"
                | "Network.responseReceived"
                | "Network.loadingFailed"
                | "Network.loadingFinished"
        ) {
            return;
        }
        let incoming = (method == "Network.requestWillBeSent")
            .then(|| self.request(&params["request"]))
            .flatten();
        if incoming.is_none() && index.is_none() {
            return;
        }
        let grant = self.authority.network_grant();
        if self.authority.authorize_capture().await.is_err() {
            self.clear();
            return;
        }
        if self.network.active(grant) {
            self.network.observe(method, params, &self.origin);
        }
        match method {
            "Network.requestWillBeSent" => {
                let previous = index.and_then(|index| self.requests.remove(index));
                if let Some(event) = previous
                    .as_ref()
                    .and_then(|(_, request)| Self::response(request, &params["redirectResponse"]))
                {
                    self.push(event);
                }
                if let Some(request) = incoming {
                    if self.requests.len() == MAX_TRACKED_REQUESTS {
                        self.requests.pop_front();
                    }
                    self.requests.push_back((id.to_owned(), request));
                }
            }
            "Network.responseReceived" => {
                let event = index
                    .and_then(|index| self.requests.get(index))
                    .and_then(|(_, request)| Self::response(request, &params["response"]));
                if let Some(event) = event {
                    self.push(event);
                }
            }
            "Network.loadingFinished" => {
                if let Some(index) = index {
                    self.requests.remove(index);
                }
            }
            "Network.loadingFailed" => {
                if let Some((_, request)) = index.and_then(|index| self.requests.remove(index)) {
                    let text = params["errorText"].as_str().unwrap_or("Request failed");
                    self.push(json!({"type": "requestfailed", "level": "error",
                        "text": text.chars().take(256).collect::<String>(),
                        "url": request.url, "method": request.method}));
                }
            }
            _ => {}
        }
    }

    async fn observe_runtime(&mut self, method: &str, params: &Value) {
        match method {
            "Runtime.executionContextCreated" => {
                let context = &params["context"];
                if let Some(id) = context["id"].as_u64().filter(|id| *id != 0) {
                    self.contexts.remove(&id);
                    if self.contexts.len() < MAX_CAPTURE_CONTEXTS
                        && context["auxData"]["isDefault"] == true
                        && context["origin"]
                            .as_str()
                            .is_some_and(|origin| self.admits_url(origin))
                    {
                        let binding = context["auxData"]["frameId"]
                            .as_str()
                            .zip(context["uniqueId"].as_str())
                            .filter(|(frame, unique)| {
                                !frame.is_empty()
                                    && !unique.is_empty()
                                    && frame.len() <= 256
                                    && unique.len() <= 256
                            })
                            .map(|(frame, unique)| (frame.to_owned(), unique.to_owned()));
                        self.contexts.insert(id, binding);
                    }
                }
            }
            "Runtime.executionContextDestroyed" => {
                if let Some(id) = params["executionContextId"].as_u64() {
                    self.contexts.remove(&id);
                }
            }
            "Runtime.executionContextsCleared" => self.contexts.clear(),
            "Runtime.consoleAPICalled" | "Runtime.exceptionThrown" if self.runtime_ready => {
                // Runtime timestamps are milliseconds since the Unix epoch.
                if !self.events_allowed(Some(
                    params["timestamp"].as_f64().unwrap_or_default() / 1000.0,
                )) {
                    return;
                }
                let details = if method == "Runtime.exceptionThrown" {
                    &params["exceptionDetails"]
                } else {
                    params
                };
                if !details["executionContextId"]
                    .as_u64()
                    .is_some_and(|id| self.contexts.contains_key(&id))
                {
                    return;
                }
                if method == "Runtime.consoleAPICalled"
                    && self
                        .console
                        .paused_until
                        .is_some_and(|until| Instant::now() < until)
                {
                    return;
                }
                if self.authority.authorize_capture().await.is_err() {
                    self.clear();
                    return;
                }
                if method == "Runtime.consoleAPICalled" {
                    self.console_event(details);
                } else {
                    let description = details["exception"]["description"].as_str();
                    let text = if let Some(description) = description {
                        let without_stack = description
                            .split_once("\n    at")
                            .map_or(description, |(message, _)| message);
                        without_stack
                            .split_once(": ")
                            .map_or(without_stack, |(_, message)| message)
                    } else {
                        details["exception"]["value"]
                            .as_str()
                            .or_else(|| details["text"].as_str())
                            .unwrap_or("Uncaught exception")
                    };
                    self.push(json!({"type": "pageerror", "level": "error", "text": text.chars().take(MAX_RUNTIME_EVENT_TEXT).collect::<String>()}));
                }
            }
            _ => {}
        }
    }

    fn console_event(&mut self, details: &Value) {
        let (emit, notice) = self.console.record(Instant::now());
        if let Some(notice) = notice {
            self.push(notice);
        }
        if !emit {
            return;
        }
        let mut text = String::new();
        if let Some(args) = details["args"].as_array() {
            for (index, arg) in args.iter().enumerate() {
                if index > 0 {
                    text.push(' ');
                }
                let part = format_console_arg(arg);
                // Budget in characters, matching the `chars().take` above
                // and the pageerror cap; mixing in byte length would cut
                // non-ASCII console text short of the intended bound.
                text.extend(
                    part.chars()
                        .take(MAX_RUNTIME_EVENT_TEXT.saturating_sub(text.chars().count())),
                );
                if text.chars().count() >= MAX_RUNTIME_EVENT_TEXT {
                    break;
                }
            }
        }
        let level = details["type"]
            .as_str()
            .filter(|value| value.encode_utf16().count() <= 32)
            .unwrap_or("log");
        self.push(json!({"type": "console", "level": level, "text": text}));
    }

    fn admits_url(&self, raw: &str) -> bool {
        url::Url::parse(raw).is_ok_and(|url| {
            url.origin() == self.origin && url.username().is_empty() && url.password().is_none()
        })
    }

    fn request(&self, value: &Value) -> Option<PreviewRequest> {
        let url = value["url"]
            .as_str()
            .filter(|url| url.encode_utf16().count() <= 2048)?;
        if !self.admits_url(url) {
            return None;
        }
        let method = value["method"]
            .as_str()
            .filter(|method| !method.is_empty() && method.encode_utf16().count() <= 32)?;
        Some(PreviewRequest {
            method: method.to_owned(),
            url: url.to_owned(),
        })
    }

    fn response(request: &PreviewRequest, response: &Value) -> Option<Value> {
        let status = response["status"]
            .as_f64()
            .filter(|status| (100.0..=599.0).contains(status) && status.fract() == 0.0)?
            as u16;
        if response["url"] != request.url {
            return None;
        }
        let level = match status {
            500.. => "error",
            400.. => "warn",
            _ => "info",
        };
        Some(
            json!({"type": "response", "level": level, "text": format!("HTTP {status}"),
            "url": request.url, "method": request.method, "status": status}),
        )
    }

    fn push(&mut self, mut event: Value) {
        if self.public
            && let Some(raw) = event["url"].as_str()
        {
            let Some(safe) = preview_network::local_url(raw, &self.origin) else {
                return;
            };
            event["url"] = json!(safe);
        }
        if self.events.len() == MAX_BROWSER_EVENTS {
            self.events.pop_front();
        }
        self.next_id += 1;
        event["id"] = json!(self.next_id);
        event["timestamp"] =
            json!(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
        self.events.push_back(event);
    }
}

enum CdpFrameState {
    Command,
    Idle,
    DiscardingIdle,
}

// Ferridriver supplies the command schema. The Docker pipe retains ownership
// of framing, event ordering, response limits and cancellation on timeout.
fn browser_command<C: cdp::Command>(session: Option<&str>, command: C) -> Value {
    let mut request = json!({"method": C::METHOD, "params": command});
    if let Some(session) = session {
        request["sessionId"] = json!(session);
    }
    request
}

fn click_snapshot_delays(review: &Value) -> impl Iterator<Item = Duration> {
    // A control's default action stays on the page. Read it immediately,
    // keeping the entire retry window if a script replaces the document.
    (review["kind"] == "control")
        .then_some(Duration::ZERO)
        .into_iter()
        .chain(std::iter::repeat_n(Duration::from_millis(80), 5))
}

fn full_page_clip(metrics: &Value) -> Option<page::Viewport> {
    // Prefer the CSS content size, but fall back to the device-pixel
    // content size when the CSS size is absent or unusable (zero or
    // non-numeric dimensions) instead of silently degrading to a
    // viewport capture.
    let (width, height) = ["cssContentSize", "contentSize"]
        .into_iter()
        .find_map(|key| {
            let size = metrics.get(key)?;
            let width = size["width"].as_f64().filter(|w| *w > 0.0)?;
            let height = size["height"].as_f64().filter(|h| *h > 0.0)?;
            Some((width, height))
        })?;
    Some(page::Viewport {
        x: 0.0,
        y: 0.0,
        width,
        height,
        scale: 1.0,
    })
}

impl PreviewCdpPipe {
    pub(super) fn attach(child: &mut Child) -> (Self, oneshot::Receiver<()>) {
        let (lease, closed) = oneshot::channel();
        let io = PreviewCdpIo {
            input: child.stdin.take().expect("piped preview stdin"),
            output: BufReader::new(child.stdout.take().expect("piped preview stdout")),
            frame: Vec::new(),
            frame_state: CdpFrameState::Command,
            page: None,
            capture: None,
            pending_event: None,
            _lease: lease,
        };
        (
            Self {
                io: Some(io),
                id: 0,
            },
            closed,
        )
    }

    pub async fn probe(&mut self) -> Result<(), HostError> {
        let response = self
            .request(browser_command(None, cdp::browser::GetVersion {}))
            .await?;
        if response["protocolVersion"]
            .as_str()
            .is_some_and(|version| !version.is_empty())
        {
            Ok(())
        } else {
            self.io = None;
            Err(cdp_error("invalid browser version response"))
        }
    }

    async fn attach_page(&mut self) -> Result<String, HostError> {
        let target = timeout(CDP_TIMEOUT, async {
            loop {
                let page = self.single_page().await?;
                if page.is_object() {
                    return Ok::<_, HostError>(page);
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .map_err(|_| cdp_error("startup page is unavailable"))??;
        let target_id = target["targetId"]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or_else(|| cdp_error("startup page is unavailable"))?;
        let io = self
            .io
            .as_ref()
            .ok_or_else(|| cdp_error("pipe is closed"))?;
        if let Some(page) = io.page.as_ref().filter(|page| page.target_id == target_id) {
            return Ok(page.session_id.clone());
        }
        self.detach_page().await?;
        let attached = self
            .request(browser_command(
                None,
                target::AttachToTarget {
                    target_id,
                    flatten: Some(true),
                },
            ))
            .await?;
        let session = attached["sessionId"]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or_else(|| cdp_error("startup page attachment is unavailable"))?;
        self.io.as_mut().expect("successful CDP request").page = Some(CdpPageAttachment {
            target_id: target_id.to_owned(),
            session_id: session.to_owned(),
        });
        self.request(browser_command(Some(session), page::Enable {}))
            .await?;
        self.request(browser_command(
            Some(session),
            page::SetLifecycleEventsEnabled { enabled: true },
        ))
        .await?;
        if self.io.as_ref().is_some_and(|io| io.capture.is_some()) {
            // TS bridge enables Network with explicit buffer sizes so large
            // request/response bodies stay available to the recorder
            // (playwright-node-bridge.cjs:391-394); protocol defaults evict
            // far sooner. Sent raw because the generated Enable struct's
            // field surface is not relied on here.
            self.request(json!({
                "method": "Network.enable",
                "params": {
                    "maxTotalBufferSize": 104_857_600,
                    "maxResourceBufferSize": 20_971_520,
                },
                "sessionId": session,
            }))
            .await?;
            // Runtime.enable can replay previous console messages. Accept the active
            // context descriptions during setup and start recording at the reply.
            self.request(browser_command(Some(session), runtime::Enable {}))
                .await?;
            if let Some(io) = self.io.as_mut()
                && io
                    .page
                    .as_ref()
                    .is_some_and(|page| page.session_id == session)
                && let Some(capture) = &mut io.capture
            {
                capture.runtime_ready = true;
            }
        }
        self.io
            .as_ref()
            .and_then(|io| io.page.as_ref())
            .map(|page| page.session_id.clone())
            .ok_or_else(|| cdp_error("startup page detached during initialization"))
    }

    async fn detach_page(&mut self) -> Result<(), HostError> {
        let io = self
            .io
            .as_mut()
            .ok_or_else(|| cdp_error("pipe is closed"))?;
        if let Some(page) = io.page.take() {
            if let Some(capture) = &mut io.capture {
                capture.detached();
            }
            self.request(browser_command(
                None,
                target::DetachFromTarget {
                    session_id: Some(&page.session_id),
                    target_id: None,
                },
            ))
            .await?;
        }
        Ok(())
    }

    async fn navigate(&mut self, url: &url::Url, require_document: bool) -> Result<(), HostError> {
        let session = self.attach_page().await?;
        self.navigate_attached(&session, url, require_document)
            .await
    }

    async fn navigate_attached(
        &mut self,
        session: &str,
        url: &url::Url,
        require_document: bool,
    ) -> Result<(), HostError> {
        let mut io = self.take_io()?;
        self.id += 1;
        let navigated = timeout(
            NAVIGATION_TIMEOUT,
            io.navigate(self.id, session, url, require_document),
        )
        .await
        .map_err(|_| cdp_error("navigation timed out"))??;
        self.io = Some(io);
        if navigated {
            Ok(())
        } else {
            Err(cdp_error("navigation failed"))
        }
    }

    async fn reload(&mut self) -> Result<(), HostError> {
        let session = self.attach_page().await?;
        let tree = self
            .request(browser_command(Some(&session), page::GetFrameTree {}))
            .await?;
        let main = &tree["frameTree"]["frame"];
        let Some((frame, loader)) = main["id"].as_str().zip(main["loaderId"].as_str()) else {
            return Err(cdp_error("reload could not identify the main document"));
        };
        let mut io = self.take_io()?;
        self.id += 1;
        timeout(
            NAVIGATION_TIMEOUT,
            io.reload(self.id, &session, frame, loader),
        )
        .await
        .map_err(|_| cdp_error("reload timed out"))??;
        self.io = Some(io);
        Ok(())
    }

    async fn history(
        &mut self,
        direction: HistoryDirection,
        origin: &url::Origin,
        authority: &dyn PreviewBrowserAuthority,
        cancel: &ProcessCancellation,
    ) -> Result<(), HostError> {
        let session = self.attach_page().await?;
        let tree = self
            .request(browser_command(Some(&session), page::GetFrameTree {}))
            .await?;
        let Some(frame) = tree["frameTree"]["frame"]["id"].as_str() else {
            return Err(cdp_error("history could not identify the main document"));
        };
        let mut io = self.take_io()?;
        let mut history = PreviewHistory {
            io: &mut io,
            id: &mut self.id,
            session: &session,
            frame,
            page: HistoryPage::default(),
            cancel,
        };
        timeout(NAVIGATION_TIMEOUT, history.go(direction, origin, authority))
            .await
            .map_err(|_| cdp_error("history navigation timed out"))??;
        self.io = Some(io);
        if cancel.is_cancelled() {
            // Cancelled history may leave a partially read lifecycle event.
            // Detach through the same reader before accepting another action.
            self.detach_page().await?;
        }
        Ok(())
    }

    async fn screenshot(&mut self, origin: &url::Origin) -> Result<Option<String>, HostError> {
        let session = self.attach_page().await?;
        self.capture_page(origin, &session, false).await
    }

    async fn screenshot_full_page(
        &mut self,
        origin: &url::Origin,
    ) -> Result<Option<String>, HostError> {
        let session = self.attach_page().await?;
        self.capture_page(origin, &session, true).await
    }

    async fn capture_page(
        &mut self,
        origin: &url::Origin,
        session: &str,
        full_page: bool,
    ) -> Result<Option<String>, HostError> {
        let before = self.main_frame(session).await?;
        if !before["url"]
            .as_str()
            .and_then(|url| url::Url::parse(url).ok())
            .is_some_and(|url| url.origin() == *origin)
            || !before["id"].is_string()
            || !before["loaderId"].is_string()
        {
            return Ok(None);
        }
        // TS parity: user-facing screenshots are full-page by default
        // (`fullPage: !viewportOnly`); display captures stay viewport-only.
        let clip = if full_page {
            let metrics = self
                .request(json!({
                    "method": "Page.getLayoutMetrics",
                    "params": {},
                    "sessionId": session,
                }))
                .await?;
            full_page_clip(&metrics)
        } else {
            None
        };
        let capture_beyond = clip.is_some();
        let mut navigated = false;
        let mut captured = self
            .request_bounded(
                browser_command(
                    Some(session),
                    page::CaptureScreenshot {
                        format: Some("png"),
                        from_surface: Some(true),
                        capture_beyond_viewport: capture_beyond.then_some(true),
                        clip,
                        ..Default::default()
                    },
                ),
                SCREENSHOT_FRAME_LIMIT,
                |event| {
                    navigated |= event["sessionId"] == session
                        && event["method"] == "Page.frameNavigated"
                        && event["params"]["frame"]["id"] == before["id"];
                },
            )
            .await?;
        let after = self.main_frame(session).await?;
        if navigated
            || before["id"] != after["id"]
            || before["loaderId"] != after["loaderId"]
            || before["url"] != after["url"]
        {
            return Ok(None);
        }
        let data = captured
            .as_object_mut()
            .and_then(|object| object.remove("data"));
        match data {
            Some(Value::String(data)) if data.starts_with("iVBORw0KGgo") => Ok(Some(data)),
            _ => Ok(None),
        }
    }

    // Chromium's unique context ID survives neither reload nor renderer
    // replacement. Never substitute the numeric ID or the current default.
    fn evaluation_document(&self, frame: &Value, origin: &url::Origin) -> Option<Value> {
        let capture = self.io.as_ref()?.capture.as_ref()?;
        let frame_id = frame["id"].as_str()?;
        let loader = frame["loaderId"].as_str().filter(|s| !s.is_empty())?;
        let raw = format!(
            "{}{}",
            frame["url"].as_str()?,
            frame["urlFragment"].as_str().unwrap_or_default()
        );
        let url = super::preview_origin_relay::public_browser_url(&raw)?;
        if url.origin() != *origin || capture.origin != *origin {
            return None;
        }
        let mut matches = capture
            .contexts
            .values()
            .flatten()
            .filter(|(frame, _)| frame == frame_id);
        let (_, unique) = matches.next()?;
        if matches.next().is_some() {
            return None;
        }
        Some(json!({"url":raw,"frame":frame_id,"loader":loader,"context":unique}))
    }

    async fn evaluate_public(
        &mut self,
        origin: &url::Origin,
        action: &PreviewInteraction,
        authority: &dyn PreviewBrowserAuthority,
        session: &str,
    ) -> Result<Option<Value>, HostError> {
        let frame = self.main_frame(session).await?;
        let Some(document) = self.evaluation_document(&frame, origin) else {
            return Ok(None);
        };
        let operation = &action.operation;
        authority.authorize_capture().await?;
        if action.cancelled() {
            return Ok(None);
        }
        if operation["kind"] == "reviewEvaluation" {
            return Ok(Some(json!({"document":document})));
        }
        if operation["kind"] != "evaluate" || operation["document"] != document {
            return Ok(None);
        }
        let Some(ms) = operation["timeoutMs"]
            .as_u64()
            .filter(|ms| (1..=300_000).contains(ms))
        else {
            return Ok(None);
        };
        let request = json!({
            "sessionId":session, "method":"Runtime.evaluate",
            "params":{
                "uniqueContextId": document["context"],
                "expression":operation["expression"],
                "timeout":ms, "awaitPromise":true, "returnByValue":true,
                "userGesture":true, "allowUnsafeEvalBlockedByCSP":false,
            },
        });
        // A cancelled or timed-out exchange invalidates the pipe. Keeping an
        // unread reply around could apply it to a new controller's request.
        let mut io = self.take_io()?;
        self.id += 1;
        let mut response = tokio::select! {
            biased;
            () = action.cancel.wait_cancelled() => return Ok(None),
            () = action.revoked.wait_cancelled() => return Ok(None),
            result = timeout(Duration::from_millis(ms) + CDP_TIMEOUT, io.exchange(self.id, request, |_| {})) =>
                result.map_err(|_| cdp_error("evaluation timed out"))??,
        };
        self.io = Some(io);
        let after = self.main_frame(session).await?;
        authority.authorize_capture().await?;
        if action.cancelled()
            || self.evaluation_document(&after, origin).as_ref() != Some(&document)
        {
            return Ok(None);
        }
        let result = if let Some(error) = response.get("exceptionDetails") {
            json!({"ok":false, "error":error["text"], "lineNumber":error["lineNumber"],"columnNumber":error["columnNumber"]})
        } else {
            let mut value = response["result"].take();
            let Some(fields) = value.as_object_mut() else {
                return Ok(None);
            };
            fields.retain(|name, _| {
                matches!(
                    name.as_str(),
                    "type" | "subtype" | "value" | "unserializableValue" | "description"
                )
            });
            fields.insert("ok".into(), Value::Bool(true));
            value
        };
        Ok(Some(json!({"result":result})))
    }

    async fn inspect(
        &mut self,
        origin: &url::Origin,
        selector: Option<&str>,
        interaction: Option<&PreviewInteraction>,
        authority: &dyn PreviewBrowserAuthority,
    ) -> Result<Option<Value>, HostError> {
        let session = self.attach_page().await?;
        if let Some(action) = interaction
            && matches!(
                action.operation["kind"].as_str(),
                Some("reviewEvaluation" | "evaluate")
            )
        {
            return self
                .evaluate_public(origin, action, authority, &session)
                .await;
        }
        let inspection = self
            .inspect_page(origin, selector, interaction, authority, &session)
            .await?;
        authority.authorize_capture().await?;
        if let Some(action) = interaction
            && action.operation["kind"] == "click"
        {
            if !inspection.is_some_and(|result| result["clickApplied"] == true)
                || action.cancelled()
            {
                return Ok(None);
            }
            // Never replay the action. A same-origin navigation may replace
            // the loader between dispatch and the first read-only snapshot.
            for delay in click_snapshot_delays(&action.operation["review"]) {
                if !delay.is_zero() {
                    tokio::time::sleep(delay).await;
                }
                if action.cancelled() {
                    return Ok(None);
                }
                authority.authorize_capture().await?;
                let page = self
                    .inspect_page(origin, None, None, authority, &session)
                    .await?;
                if page.is_some() && !action.cancelled() {
                    authority.authorize_capture().await?;
                    return Ok(page);
                }
            }
            return Ok(None);
        }
        Ok(inspection)
    }

    async fn inspect_page(
        &mut self,
        origin: &url::Origin,
        selector: Option<&str>,
        interaction: Option<&PreviewInteraction>,
        authority: &dyn PreviewBrowserAuthority,
        session: &str,
    ) -> Result<Option<Value>, HostError> {
        let Some((before, expected_url, context)) =
            self.inspection_context(origin, session).await?
        else {
            return Ok(None);
        };
        authority.authorize_capture().await?;
        if interaction.is_some_and(PreviewInteraction::cancelled) {
            return Ok(None);
        }
        let mut response = self
            .request(browser_command(
                Some(session),
                runtime::CallFunctionOn {
                    function_declaration: include_str!("preview_inspect.js"),
                    execution_context_id: Some(context),
                    arguments: Some(
                        &[
                            json!(expected_url),
                            json!(selector),
                            json!(interaction.map(|i| &i.operation)),
                        ]
                        .map(|value| runtime::CallArgument {
                            value: Some(value),
                            unserializable_value: None,
                            object_id: None,
                        }),
                    ),
                    return_by_value: Some(true),
                    object_id: None,
                    await_promise: None,
                    user_gesture: None,
                    silent: None,
                },
            ))
            .await?;
        authority.authorize_capture().await?;
        let inspection = response["result"]["value"].take();
        if let Some(action) = interaction
            && action.operation["kind"] == "click"
        {
            return Ok((!action.cancelled() && inspection["clickApplied"] == true)
                .then(|| json!({"clickApplied":true})));
        }
        let after = self.main_frame(session).await?;
        if before["id"] != after["id"]
            || before["loaderId"] != after["loaderId"]
            || before["url"] != after["url"]
            || before["urlFragment"] != after["urlFragment"]
            || inspection["page"]["url"].as_str() != Some(&expected_url)
            || (interaction.is_some() && inspection["page"]["interactionApplied"] != true)
            || interaction.is_some_and(PreviewInteraction::cancelled)
        {
            return Ok(None);
        }
        Ok(Some(inspection))
    }

    async fn inspection_context(
        &mut self,
        origin: &url::Origin,
        session: &str,
    ) -> Result<Option<(Value, String, i64)>, HostError> {
        let before = self.main_frame(session).await?;
        let (Some(url), Some(frame), Some(_)) = (
            before["url"].as_str(),
            before["id"].as_str(),
            before["loaderId"].as_str(),
        ) else {
            return Ok(None);
        };
        let mut expected_url = url.to_owned();
        expected_url.push_str(before["urlFragment"].as_str().unwrap_or_default());
        if expected_url.encode_utf16().count() > 4096
            || !url::Url::parse(&expected_url).is_ok_and(|url| {
                url.origin() == *origin && url.username().is_empty() && url.password().is_none()
            })
        {
            return Ok(None);
        }
        let world = self
            .request(browser_command(
                Some(session),
                page::CreateIsolatedWorld {
                    frame_id: frame,
                    world_name: Some("jait-preview-inspection"),
                    grant_univeral_access: None,
                },
            ))
            .await?;
        let Some(context) = world["executionContextId"].as_i64().filter(|id| *id > 0) else {
            return Ok(None);
        };
        Ok(Some((before, expected_url, context)))
    }

    async fn main_frame(&mut self, session: &str) -> Result<Value, HostError> {
        let mut result = self
            .request(browser_command(Some(session), page::GetFrameTree {}))
            .await?;
        Ok(result["frameTree"]["frame"].take())
    }

    async fn single_page(&mut self) -> Result<Value, HostError> {
        let mut response = self
            .request(browser_command(None, target::GetTargets {}))
            .await?;
        let Some(targets) = response
            .get_mut("targetInfos")
            .and_then(Value::as_array_mut)
        else {
            return Err(cdp_error("invalid target list"));
        };
        let mut pages = std::mem::take(targets)
            .into_iter()
            .filter(|target| target["type"] == "page");
        match (pages.next(), pages.next()) {
            (Some(page), None) => Ok(page),
            _ => Ok(Value::Null),
        }
    }

    async fn network_entries(
        &mut self,
        origin: &url::Origin,
        request: &PreviewInteraction,
        authority: &dyn PreviewBrowserAuthority,
    ) -> Result<Option<Value>, HostError> {
        let Some(query) = preview_network::Query::parse(&request.operation) else {
            return Ok(None);
        };
        if request.cancelled() || authority.authorize_capture().await.is_err() {
            return Ok(None);
        }
        // A metrics round trip drains any earlier network events on this pipe.
        let Some(url) = self
            .read_page_metrics()
            .await?
            .and_then(|page| preview_network::local_url(&page.url, origin))
        else {
            return Ok(None);
        };
        let Some(io) = self.io.as_mut() else {
            return Ok(None);
        };
        let Some(capture) = io.capture.as_mut() else {
            return Ok(None);
        };
        let Some(page) = io.page.as_ref() else {
            return Ok(None);
        };
        let session = page.session_id.clone();
        if capture.origin != *origin
            || request.cancelled()
            || !capture.network.active(authority.network_grant())
        {
            return Ok(None);
        }
        let (mut output, bodies) = capture.network.select(&query, url);
        let mut size = output.to_string().len();
        let started = tokio::time::Instant::now();
        for index in bodies.into_iter().rev().take(50) {
            if size >= preview_network::MAX_RESULT || started.elapsed() > Duration::from_secs(3) {
                break;
            }
            if request.cancelled()
                || authority.authorize_capture().await.is_err()
                || request.cancelled()
            {
                return Ok(None);
            }
            // Only ids from completed, same-origin JSON responses are used. No
            // caller-provided request id is accepted and this never replays HTTP.
            let entry = &mut output["entries"][index];
            if !self.permits_response_body(&session, entry) {
                continue;
            }
            let Some(request_id) = entry["requestId"].as_str() else {
                continue;
            };
            let command =
                browser_command(Some(&session), cdp::network::GetResponseBody { request_id });
            let response = self
                .request_bounded(command, SCREENSHOT_FRAME_LIMIT, |_| {})
                .await?;
            if request.cancelled() {
                return Ok(None);
            }
            if !self.permits_response_body(&session, entry) {
                continue;
            }
            let Some(text) = response["body"]
                .as_str()
                .filter(|_| response["base64Encoded"] == false)
            else {
                continue;
            };
            let body = preview_network::json_body(text, query.body_limit());
            size += body.to_string().len();
            if size <= preview_network::MAX_RESULT {
                entry["responseBody"] = body;
            }
        }
        if request.cancelled() || authority.authorize_capture().await.is_err() {
            return Ok(None);
        }
        Ok(Some(output))
    }

    // Reading a body can drain redirects, detach events and grant changes.
    // Revalidate the exact entry both before the request and after its reply.
    fn permits_response_body(&self, session: &str, entry: &Value) -> bool {
        self.io.as_ref().is_some_and(|io| {
            io.page
                .as_ref()
                .is_some_and(|page| page.session_id == session)
                && io
                    .capture
                    .as_ref()
                    .is_some_and(|c| c.network.permits_body(entry))
        })
    }

    async fn read_page_metrics(&mut self) -> Result<Option<PreviewPageMetrics>, HostError> {
        let page = self.single_page().await?;
        Ok(page["url"]
            .as_str()
            .zip(page["title"].as_str())
            .map(|(url, title)| PreviewPageMetrics {
                url: url.to_owned(),
                title: title.to_owned(),
            }))
    }

    fn take_io(&mut self) -> Result<PreviewCdpIo, HostError> {
        // A request interrupted after writing may leave an unread response.
        self.io.take().ok_or_else(|| cdp_error("pipe is closed"))
    }

    async fn request(&mut self, request: Value) -> Result<Value, HostError> {
        self.request_bounded(request, MAX_BUFFER, |_| {}).await
    }

    async fn request_bounded(
        &mut self,
        request: Value,
        limit: usize,
        on_event: impl FnMut(Value) + Send,
    ) -> Result<Value, HostError> {
        let mut io = self.take_io()?;
        self.id += 1;
        let response = timeout(
            CDP_TIMEOUT,
            io.exchange_bounded(self.id, request, limit, on_event),
        )
        .await
        .map_err(|_| cdp_error("request timed out"))??;
        self.io = Some(io);
        Ok(response)
    }
}

impl PreviewCdpIo {
    async fn navigate(
        &mut self,
        id: u64,
        session: &str,
        url: &url::Url,
        require_document: bool,
    ) -> Result<bool, HostError> {
        // The lifecycle event can arrive before the navigate response identifies its loader.
        let mut loaded = VecDeque::new();
        let result = self
            .exchange(
                id,
                browser_command(
                    Some(session),
                    page::Navigate {
                        url: url.as_str(),
                        referrer: None,
                        frame_id: None,
                    },
                ),
                |event| {
                    if let Some(load) = dom_ready(&event, session) {
                        if loaded.len() == 128 {
                            loaded.pop_front();
                        }
                        loaded.push_back((load.0.to_owned(), load.1.to_owned()));
                    }
                },
            )
            .await?;
        if result.get("errorText").is_some() || result["isDownload"] == true {
            return Ok(false);
        }
        let frame = result["frameId"]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or_else(|| cdp_error("navigation response lacks a frame"))?;
        let Some(loader) = result.get("loaderId") else {
            // Chromium omits the loader ID for same-document navigation.
            return Ok(!require_document);
        };
        let loader = loader
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or_else(|| cdp_error("navigation response has an invalid loader"))?;
        if loaded
            .iter()
            .any(|(f, l)| (f.as_str(), l.as_str()) == (frame, loader))
        {
            return Ok(true);
        }
        loop {
            let event = self.read_event().await?;
            if dom_ready(&event, session) == Some((frame, loader)) {
                return Ok(true);
            }
        }
    }

    async fn reload(
        &mut self,
        id: u64,
        session: &str,
        frame: &str,
        previous_loader: &str,
    ) -> Result<(), HostError> {
        // Reload has no loader in its response. Ignore late events from the previous
        // document and child frames, including events received before the response.
        let document_ready = |event: &Value| {
            dom_ready(event, session).is_some_and(|(loaded_frame, loader)| {
                loaded_frame == frame && !loader.is_empty() && loader != previous_loader
            })
        };
        let mut ready = false;
        self.exchange(
            id,
            browser_command(Some(session), page::Reload::default()),
            |event| {
                ready |= document_ready(&event);
            },
        )
        .await?;
        while !ready {
            ready = document_ready(&self.read_event().await?);
        }
        Ok(())
    }

    async fn exchange(
        &mut self,
        id: u64,
        request: Value,
        on_event: impl FnMut(Value) + Send,
    ) -> Result<Value, HostError> {
        self.exchange_bounded(id, request, MAX_BUFFER, on_event)
            .await
    }

    async fn exchange_bounded(
        &mut self,
        id: u64,
        mut request: Value,
        limit: usize,
        mut on_event: impl FnMut(Value) + Send,
    ) -> Result<Value, HostError> {
        request["id"] = id.into();
        let mut wire = request.to_string().into_bytes();
        wire.push(0);
        self.input
            .write_all(&wire)
            .await
            .map_err(|_| cdp_error("pipe write failed"))?;
        loop {
            let mut message = self.read_frame_bounded(limit).await?;
            if is_cdp_event(&message) {
                on_event(message);
                continue;
            }
            // Chromium can evict a response between logging its URL and a
            // subsequent read. This command-specific miss leaves the pipe in sync.
            if request["method"] == <cdp::network::GetResponseBody<'_> as cdp::Command>::METHOD
                && message["id"].as_u64() == Some(id)
                && message["sessionId"] == request["sessionId"]
                && message["error"]["code"] == -32000
                && message.get("result").is_none()
            {
                return Ok(Value::Null);
            }
            if message["id"].as_u64() == Some(id)
                && message["sessionId"] == request["sessionId"]
                && message.get("error").is_none()
                && let Some(result) = message
                    .as_object_mut()
                    .and_then(|object| object.remove("result"))
            {
                return Ok(result);
            }
            return Err(cdp_error("invalid command response"));
        }
    }

    async fn read_event(&mut self) -> Result<Value, HostError> {
        let event = self.read_frame_bounded(MAX_BUFFER).await?;
        if !is_cdp_event(&event) {
            return Err(cdp_error("unexpected message while waiting for an event"));
        }
        Ok(event)
    }

    async fn read_frame_bounded(&mut self, limit: usize) -> Result<Value, HostError> {
        loop {
            if let Some(message) = self.read_wire_frame(limit, false).await? {
                return Ok(message);
            }
        }
    }

    async fn read_wire_frame(
        &mut self,
        limit: usize,
        idle: bool,
    ) -> Result<Option<Value>, HostError> {
        loop {
            if let Some(message) = &self.pending_event {
                if let Some(capture) = &mut self.capture
                    && self
                        .page
                        .as_ref()
                        .is_some_and(|page| message["sessionId"] == page.session_id)
                {
                    capture.observe(message).await;
                }
                return Ok(self.pending_event.take());
            }
            let chunk = self
                .output
                .fill_buf()
                .await
                .map_err(|_| cdp_error("pipe read failed"))?;
            if chunk.is_empty() {
                return Err(cdp_error("pipe ended before a response"));
            }
            let end = chunk.iter().position(|byte| *byte == 0);
            let length = end.unwrap_or(chunk.len());
            if idle && self.frame.is_empty() && matches!(self.frame_state, CdpFrameState::Command) {
                self.frame_state = CdpFrameState::Idle;
            }
            let frame_len = self.frame.len().saturating_add(length);
            match self.frame_state {
                CdpFrameState::Command if frame_len > limit => {
                    return Err(cdp_error("frame exceeds the byte limit"));
                }
                CdpFrameState::Idle if frame_len > MAX_BUFFER => {
                    // The frame began before a command was sent, so a valid reply
                    // cannot be lost by draining it through the next delimiter.
                    self.frame.clear();
                    self.frame_state = CdpFrameState::DiscardingIdle;
                }
                CdpFrameState::DiscardingIdle => {}
                _ => self.frame.extend_from_slice(&chunk[..length]),
            }
            self.output.consume(length + usize::from(end.is_some()));
            if end.is_some() {
                let state = std::mem::replace(&mut self.frame_state, CdpFrameState::Command);
                if matches!(state, CdpFrameState::DiscardingIdle) {
                    return Ok(None);
                }
                let message = serde_json::from_slice::<Value>(&self.frame);
                self.frame.clear();
                let message = message.map_err(|_| cdp_error("malformed frame"))?;
                if matches!(state, CdpFrameState::Idle) && !is_cdp_event(&message) {
                    return Err(cdp_error("unexpected idle message"));
                }
                if is_cdp_event(&message)
                    && message.get("sessionId").is_none()
                    && message["method"] == "Target.detachedFromTarget"
                    && self
                        .page
                        .as_ref()
                        .is_some_and(|page| message["params"]["sessionId"] == page.session_id)
                {
                    self.page = None;
                    if let Some(capture) = &mut self.capture {
                        capture.detached();
                    }
                } else if is_cdp_event(&message)
                    && self.capture.is_some()
                    && self
                        .page
                        .as_ref()
                        .is_some_and(|page| message["sessionId"] == page.session_id)
                    && message["method"].as_str().is_some_and(|method| {
                        method.starts_with("Network.") || method.starts_with("Runtime.")
                    })
                {
                    self.pending_event = Some(message);
                    continue;
                }
                return Ok(Some(message));
            }
        }
    }
}

struct PreviewHistory<'a> {
    io: &'a mut PreviewCdpIo,
    id: &'a mut u64,
    session: &'a str,
    frame: &'a str,
    page: HistoryPage,
    cancel: &'a ProcessCancellation,
}

#[derive(Default)]
struct HistoryPage {
    url: String,
    commits: usize,
    loading: Option<String>,
}

impl HistoryPage {
    fn observe(&mut self, session: &str, frame: &str, event: &Value) {
        if event["sessionId"] != session {
            return;
        }
        let params = &event["params"];
        let url = match event["method"].as_str() {
            Some("Page.frameNavigated") if params["frame"]["id"] == frame => {
                let document = &params["frame"];
                self.loading = if params["type"] == "BackForwardCacheRestore" {
                    None
                } else {
                    document["loaderId"].as_str().map(str::to_owned)
                };
                document["url"].as_str().map(|url| {
                    let fragment = document["urlFragment"].as_str().unwrap_or_default();
                    format!("{url}{fragment}")
                })
            }
            Some("Page.navigatedWithinDocument") if params["frameId"] == frame => {
                params["url"].as_str().map(str::to_owned)
            }
            _ => {
                if dom_ready(event, session).is_some_and(|(loaded_frame, loader)| {
                    loaded_frame == frame && self.loading.as_deref() == Some(loader)
                }) {
                    self.loading = None;
                }
                None
            }
        };
        if let Some(url) = url.filter(|url| *url != self.url) {
            self.url = url;
            self.commits += 1;
        }
    }
}

impl PreviewHistory<'_> {
    async fn go(
        &mut self,
        direction: HistoryDirection,
        origin: &url::Origin,
        authority: &dyn PreviewBrowserAuthority,
    ) -> Result<(), HostError> {
        let step = match direction {
            HistoryDirection::Back => -1,
            HistoryDirection::Forward => 1,
        };
        let mut skipped = HashSet::new();
        for _ in 0..8 {
            if self.cancel.is_cancelled() {
                return Ok(());
            }
            let history = self.command(page::GetNavigationHistory {}).await?;
            let (Some(entries), Some(index)) = (
                history["entries"].as_array(),
                history["currentIndex"]
                    .as_u64()
                    .and_then(|index| usize::try_from(index).ok()),
            ) else {
                return Err(cdp_error("invalid history response"));
            };
            let Some(current_url) = entries.get(index).and_then(|entry| entry["url"].as_str())
            else {
                return Err(cdp_error("invalid current history entry"));
            };
            let mut candidates = std::iter::successors(index.checked_add_signed(step), |index| {
                index.checked_add_signed(step)
            })
            .map_while(|index| entries.get(index));
            let Some(entry) = candidates.find(|entry| {
                entry["url"] != current_url
                    && !entry["id"].as_i64().is_some_and(|id| skipped.contains(&id))
            }) else {
                return Ok(());
            };
            let Some((entry_id, target)) = entry["id"].as_i64().zip(entry["url"].as_str()) else {
                return Err(cdp_error("invalid history entry"));
            };
            // Avoid leaving the admitted preview through history or entering the blank start page.
            if !url::Url::parse(target).is_ok_and(|url| {
                url.origin() == *origin && url.username().is_empty() && url.password().is_none()
            }) {
                return Ok(());
            }

            let before = self.view().await?;
            authority.authorize_start().await?;
            if self.cancel.is_cancelled() {
                return Ok(());
            }
            self.page.url = current_url.to_owned();
            let previous = self.page.commits;
            self.command(page::NavigateToHistoryEntry { entry_id })
                .await?;
            if !self
                .until(|page| page.commits > previous && page.loading.is_none())
                .await?
            {
                return Ok(());
            }

            let landed = previous + 1;
            if self.page.commits == landed
                && let Some(before) = before
                && self
                    .view()
                    .await?
                    .is_some_and(|after| after[0] == before[0])
            {
                tokio::select! {
                    biased;
                    () = self.cancel.wait_cancelled() => return Ok(()),
                    () = tokio::time::sleep(Duration::from_millis(150)) => {},
                }
                if self.view().await?.as_ref() == Some(&before) && self.page.commits == landed {
                    skipped.insert(entry_id);
                    continue;
                }
            }
            for _ in 0..5 {
                let observed = self.page.commits;
                match timeout(
                    HISTORY_BOUNCE_WINDOW,
                    self.until(|page| page.commits > observed),
                )
                .await
                {
                    Ok(Ok(true)) => {}
                    Ok(Ok(false)) => return Ok(()),
                    Ok(Err(error)) => return Err(error),
                    Err(_) => break,
                }
                if !self.until(|page| page.loading.is_none()).await? {
                    return Ok(());
                }
            }
            if self.page.commits == landed {
                return Ok(());
            }
            skipped.insert(entry_id);
        }
        Ok(())
    }

    async fn view(&mut self) -> Result<Option<Value>, HostError> {
        let result = self
            .command(runtime::Evaluate {
                expression: HISTORY_VIEW,
                return_by_value: Some(true),
                context_id: None,
                await_promise: None,
                user_gesture: None,
                silent: None,
            })
            .await?;
        Ok(result["result"]["value"]
            .as_array()
            .filter(|view| view.len() == 5 && view[0].is_number())
            .map(|view| Value::Array(view.clone())))
    }

    async fn command(&mut self, command: impl cdp::Command + Send) -> Result<Value, HostError> {
        *self.id += 1;
        timeout(
            CDP_TIMEOUT,
            self.io.exchange(
                *self.id,
                browser_command(Some(self.session), command),
                |event| self.page.observe(self.session, self.frame, &event),
            ),
        )
        .await
        .map_err(|_| cdp_error("history request timed out"))?
    }

    // A reply has already been consumed when we wait for events. The frame
    // buffer survives interruption, so the actor can still detach cleanly.
    async fn until(&mut self, condition: impl Fn(&HistoryPage) -> bool) -> Result<bool, HostError> {
        while !condition(&self.page) {
            let event = tokio::select! {
                biased;
                () = self.cancel.wait_cancelled() => return Ok(false),
                event = self.io.read_event() => event?,
            };
            self.page.observe(self.session, self.frame, &event);
        }
        Ok(!self.cancel.is_cancelled())
    }
}

fn is_cdp_event(message: &Value) -> bool {
    message.get("id").is_none() && message["method"].is_string()
}

fn dom_ready<'a>(event: &'a Value, session: &str) -> Option<(&'a str, &'a str)> {
    let params = &event["params"];
    if event["sessionId"] != session
        || event["method"] != "Page.lifecycleEvent"
        || params["name"] != "DOMContentLoaded"
    {
        return None;
    }
    params["frameId"].as_str().zip(params["loaderId"].as_str())
}

fn cdp_error(message: &str) -> HostError {
    HostError::Error(format!("Preview CDP: {message}"))
}

fn path_error(error: std::io::Error) -> HostError {
    HostError::Error(format!("Preview Docker path: {error}"))
}

impl PreviewPipeControl for PreviewCdpPipe {
    fn probe(&mut self) -> BoxFuture<'_, Result<(), HostError>> {
        Box::pin(PreviewCdpPipe::probe(self))
    }

    fn navigate<'a>(&'a mut self, url: &'a url::Url) -> BoxFuture<'a, Result<(), HostError>> {
        Box::pin(PreviewCdpPipe::navigate(self, url, true))
    }

    fn navigate_page<'a>(&'a mut self, url: &'a url::Url) -> BoxFuture<'a, Result<(), HostError>> {
        Box::pin(PreviewCdpPipe::navigate(self, url, false))
    }

    fn navigate_shared<'a>(
        &'a mut self,
        url: &'a url::Url,
        authority: &'a dyn PreviewBrowserAuthority,
        revoked: &'a ProcessCancellation,
        cancel: &'a ProcessCancellation,
    ) -> BoxFuture<'a, Result<(), HostError>> {
        Box::pin(async move {
            let session = self.attach_page().await?;
            // Attachment can take several exchanges. Check the grant just before dispatch.
            authority.authorize_capture().await?;
            if revoked.is_cancelled() || cancel.is_cancelled() {
                return Err(cdp_error("shared navigation cancelled"));
            }
            self.navigate_attached(&session, url, false).await
        })
    }

    fn reload(&mut self) -> BoxFuture<'_, Result<(), HostError>> {
        Box::pin(PreviewCdpPipe::reload(self))
    }

    fn history<'a>(
        &'a mut self,
        direction: HistoryDirection,
        origin: &'a url::Origin,
        authority: &'a dyn PreviewBrowserAuthority,
        cancel: &'a ProcessCancellation,
    ) -> BoxFuture<'a, Result<(), HostError>> {
        Box::pin(PreviewCdpPipe::history(
            self, direction, origin, authority, cancel,
        ))
    }

    fn screenshot<'a>(
        &'a mut self,
        origin: &'a url::Origin,
    ) -> BoxFuture<'a, Result<Option<String>, HostError>> {
        Box::pin(PreviewCdpPipe::screenshot(self, origin))
    }

    fn screenshot_full_page<'a>(
        &'a mut self,
        origin: &'a url::Origin,
    ) -> BoxFuture<'a, Result<Option<String>, HostError>> {
        Box::pin(PreviewCdpPipe::screenshot_full_page(self, origin))
    }

    fn inspect<'a>(
        &'a mut self,
        origin: &'a url::Origin,
        selector: Option<&'a str>,
        interaction: Option<&'a PreviewInteraction>,
        authority: &'a dyn PreviewBrowserAuthority,
    ) -> BoxFuture<'a, Result<Option<Value>, HostError>> {
        Box::pin(PreviewCdpPipe::inspect(
            self,
            origin,
            selector,
            interaction,
            authority,
        ))
    }

    fn editable_focus<'a>(
        &'a mut self,
        origin: &'a url::Origin,
        authority: &'a dyn PreviewBrowserAuthority,
    ) -> BoxFuture<'a, Result<bool, HostError>> {
        Box::pin(self.read_editable_focus(origin, authority))
    }

    fn configure_event_capture(
        &mut self,
        origin: url::Origin,
        authority: Arc<dyn PreviewBrowserAuthority>,
    ) {
        if let Some(io) = &mut self.io {
            io.capture = Some(PreviewEventCapture {
                public: super::preview_origin_relay::public_browser_url(
                    &origin.ascii_serialization(),
                )
                .is_some(),
                event_grant: authority.network_grant(),
                origin,
                authority,
                requests: VecDeque::new(),
                network: NetworkHistory::default(),
                events: VecDeque::new(),
                next_id: 0,
                contexts: HashMap::new(),
                runtime_ready: false,
                console: ConsoleCaptureGuard::default(),
            });
        }
    }

    fn network<'a>(
        &'a mut self,
        origin: &'a url::Origin,
        request: &'a PreviewInteraction,
        authority: &'a dyn PreviewBrowserAuthority,
    ) -> BoxFuture<'a, Result<Option<Value>, HostError>> {
        Box::pin(self.network_entries(origin, request, authority))
    }

    fn browser_events(&mut self) -> BoxFuture<'_, Vec<Value>> {
        Box::pin(async {
            let Some(capture) = self.io.as_mut().and_then(|io| io.capture.as_mut()) else {
                return Vec::new();
            };
            if capture.authority.authorize_capture().await.is_err() || !capture.events_allowed(None)
            {
                capture.clear();
            }
            capture.events.iter().cloned().collect()
        })
    }

    fn receive_idle_event(&mut self) -> BoxFuture<'_, Result<(), HostError>> {
        Box::pin(async {
            // Borrow the reader so an incoming request can preempt this wait while
            // retaining any partial frame that arrived before the request.
            let io = self
                .io
                .as_mut()
                .ok_or_else(|| cdp_error("pipe is closed"))?;
            io.read_wire_frame(MAX_BUFFER, true).await.map(|_| ())
        })
    }

    fn page_metrics(&mut self) -> BoxFuture<'_, Result<Option<PreviewPageMetrics>, HostError>> {
        Box::pin(self.read_page_metrics())
    }
}

impl PreviewDockerHost for LocalPreviewDockerHost {
    fn start_preview_attached(&self, id: &str) -> Result<Box<dyn PreviewPipeControl>, HostError> {
        Ok(Box::new(self.start_attached(id)?))
    }

    fn open_preview_rfb(
        &self,
        id: &str,
        lifetime: watch::Receiver<()>,
    ) -> BoxFuture<'static, Result<DuplexStream, HostError>> {
        let result = self.open_rfb(id, lifetime);
        Box::pin(async move { result?.await.map_err(|_| rfb_error("supervisor closed"))? })
    }

    fn run_docker(
        &self,
        args: Vec<String>,
        timeout_ms: u64,
    ) -> BoxFuture<'static, Result<String, HostError>> {
        let permitted = matches!(args.as_slice(), [flag, endpoint, verb, ..]
            if flag == "--host"
                && endpoint == &self.endpoint
                && (matches!(verb.as_str(), "create" | "inspect" | "rm")
                    || (verb == "start" && args.len() == 4 && is_full_container_id(&args[3]))));
        if !permitted {
            return Box::pin(async {
                Err(HostError::Error("Invalid preview Docker command".into()))
            });
        }
        self.run_local(args, timeout_ms, None)
    }

    fn supervise_preview(&self, task: BoxFuture<'static, Result<(), HostError>>) {
        self.supervisor.spawn(task);
    }
}

#[cfg(test)]
mod tests {
    mod chromium;

    use super::*;
    use std::{os::unix::fs::PermissionsExt, task::Poll};

    #[test]
    fn click_snapshot_reads_controls_immediately_but_preserves_navigation_settling() {
        let retries = [Duration::from_millis(80); 5];
        let review = json!({"kind": "control"});
        let mut control = click_snapshot_delays(&review);
        assert_eq!(control.next(), Some(Duration::ZERO));
        assert!(control.eq(retries));
        for review in [
            json!({"kind": "link"}),
            json!({"kind": "submit"}),
            Value::Null,
        ] {
            assert!(click_snapshot_delays(&review).eq(retries));
        }
    }

    #[test]
    fn full_page_clip_uses_css_content_size() {
        // Playwright full-page capture sizes the clip from the CSS content
        // size; fall back to the device-pixel content size when absent.
        let metrics = json!({
            "cssContentSize": {"width": 800.0, "height": 5000.0},
            "contentSize": {"width": 800.0, "height": 600.0},
        });
        let clip = full_page_clip(&metrics).expect("clip");
        assert_eq!(
            (clip.x, clip.y, clip.width, clip.height, clip.scale),
            (0.0, 0.0, 800.0, 5000.0, 1.0)
        );
        let fallback = json!({"contentSize": {"width": 1024.0, "height": 768.0}});
        assert_eq!(full_page_clip(&fallback).map(|c| c.height), Some(768.0));
        assert!(full_page_clip(&json!({})).is_none());
        let zero = json!({"cssContentSize": {"width": 0.0, "height": 10.0}});
        assert!(full_page_clip(&zero).is_none());
        // Present-but-unusable CSS size falls back to contentSize
        // instead of degrading to a viewport capture.
        let unusable_css = json!({
            "cssContentSize": {"width": 0.0, "height": 10.0},
            "contentSize": {"width": 1024.0, "height": 768.0},
        });
        assert_eq!(full_page_clip(&unusable_css).map(|c| c.height), Some(768.0));
    }

    #[test]
    fn console_flood_guard_env_uses_parse_positive_integer_semantics() {
        // TS `parsePositiveIntegerEnv`: BOM-skipping parseInt prefix wins
        // ("45abc" -> 45, "4.9" -> 4); a NEL prefix is not JS whitespace.
        let guard = ConsoleCaptureGuard::from_lookup(|name| match name {
            "BROWSER_CONSOLE_FLOOD_WINDOW_MS" => Some("\u{feff}45abc".to_string()),
            "BROWSER_CONSOLE_FLOOD_THRESHOLD" => Some("4.9".to_string()),
            "BROWSER_CONSOLE_FLOOD_COOLDOWN_MS" => Some("\u{85}9000".to_string()),
            _ => None,
        });
        assert_eq!(guard.window, Duration::from_millis(45));
        assert_eq!(guard.threshold, 4);
        assert_eq!(guard.cooldown, Duration::from_millis(30_000));
        // TS applies no cap to the env threshold; an operator-raised
        // threshold above the old Rust 4096 clamp is honoured as-is.
        let raised = ConsoleCaptureGuard::from_lookup(|name| match name {
            "BROWSER_CONSOLE_FLOOD_THRESHOLD" => Some("100000".to_string()),
            _ => None,
        });
        assert_eq!(raised.threshold, 100_000);
    }

    #[test]
    fn console_flood_guard_huge_cooldown_saturates_instead_of_ending_pause() {
        // An env cooldown beyond u64 range saturates the parser; the
        // pause must then hold (TS float arithmetic never overflows)
        // rather than silently expiring on the next console event.
        let mut guard = ConsoleCaptureGuard::from_lookup(|name| match name {
            "BROWSER_CONSOLE_FLOOD_THRESHOLD" => Some("1".to_string()),
            "BROWSER_CONSOLE_FLOOD_COOLDOWN_MS" => Some("99999999999999999999999".to_string()),
            _ => None,
        });
        let now = Instant::now();
        let (emit, notice) = guard.record(now);
        assert!(!emit);
        assert!(notice.is_some());
        let (emit, notice) = guard.record(now + Duration::from_secs(1));
        assert!(!emit);
        assert!(notice.is_none());
    }

    #[test]
    fn console_flood_guard_keeps_future_arrivals_without_panicking() {
        // TS keeps arrivals with negative age (`at - recent[0]` is not
        // > windowMs); `Instant::duration_since` would panic on them.
        let mut guard = ConsoleCaptureGuard::from_lookup(|_| None);
        let now = Instant::now();
        guard.arrivals.push_back(now + Duration::from_secs(60));
        let (emit, notice) = guard.record(now);
        assert!(emit);
        assert!(notice.is_none());
        assert_eq!(guard.arrivals.len(), 2);
    }

    #[test]
    fn console_arg_formatting_uses_js_number_string() {
        assert_eq!(format_console_arg(&json!({"value": "hi"})), "hi");
        assert_eq!(format_console_arg(&json!({"value": 42})), "42");
        // JS String(1e21) === "1e+21"; serde Number display gives "1e21".
        assert_eq!(format_console_arg(&json!({"value": 1e21})), "1e+21");
        assert_eq!(format_console_arg(&json!({"value": true})), "true");
        assert_eq!(format_console_arg(&json!({"value": null})), "null");
        assert_eq!(format_console_arg(&json!({"value": {"a": 1}})), "{\"a\":1}");
        assert_eq!(
            format_console_arg(&json!({"type": "number", "unserializableValue": "NaN"})),
            "NaN"
        );
        assert_eq!(
            format_console_arg(&json!({"type": "undefined"})),
            "undefined"
        );
    }

    const SOCKET: &str = "/run/jait preview/docker.sock";
    const ENDPOINT: &str = "unix:///run/jait preview/docker.sock";
    const CONTAINER_ID: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    struct Fixture(PathBuf);

    impl Fixture {
        fn new() -> Self {
            let root = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../..")
                .canonicalize()
                .unwrap()
                .join(".jait/artifacts/disposable")
                .join(format!("preview-docker-test-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(&root).unwrap();
            Self(root)
        }

        fn host(&self) -> LocalPreviewDockerHost {
            LocalPreviewDockerHost::new(
                &Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("tests/fixtures/fake-preview-docker.sh"),
                &self.0,
                Path::new(SOCKET),
            )
            .unwrap()
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            for attempt in 0..20 {
                match fs::remove_dir_all(&self.0) {
                    Ok(()) => return,
                    Err(error) if error.kind() == io::ErrorKind::NotFound => return,
                    Err(error)
                        if error.kind() == io::ErrorKind::DirectoryNotEmpty && attempt < 19 =>
                    {
                        std::thread::sleep(Duration::from_millis(25));
                    }
                    Err(_) if std::thread::panicking() => return,
                    Err(error) => panic!("remove fixture {:?}: {error}", self.0),
                }
            }
        }
    }

    fn args(verb: &str, reference: &str) -> Vec<String> {
        ["--host", ENDPOINT, verb, reference]
            .map(str::to_owned)
            .into()
    }

    #[tokio::test]
    async fn image_build_accepts_only_the_fixed_docker_browser_request() {
        let fixture = Fixture::new();
        let host = Arc::new(fixture.host());
        let authority = LocalPreviewImageBuilder::new(host.clone());
        for (runtime, kind) in [
            (ContainerRuntime::Podman, SandboxKind::Browser),
            (ContainerRuntime::Docker, SandboxKind::LinuxDesktop),
            (ContainerRuntime::Docker, SandboxKind::Windows),
        ] {
            assert!(matches!(
                authority.build(BrowserImageBuild::new(runtime, kind)).await,
                Err(HostError::Error(message)) if message == "Invalid preview image build request"
            ));
        }
        assert!(host.run_docker(args("build", "."), 2_000).await.is_err());
        let request = BrowserImageBuild::new(ContainerRuntime::Docker, SandboxKind::Browser);
        let result = authority.build(request).await.unwrap();
        assert_eq!(result.exit_code, Some(0.0));
        assert_eq!(String::from_utf16_lossy(&result.output.0), "image built");
        fs::write(fixture.0.join("fail-build"), "").unwrap();
        let result = authority.build(request).await.unwrap();
        assert_eq!(result.exit_code, Some(29.0));
        assert_eq!(
            String::from_utf16_lossy(&result.output.0),
            "image build failed"
        );
        host.drain().await;
        assert!(fs::read_dir(&host.workdir.0).unwrap().next().is_none());
    }

    #[tokio::test]
    async fn cancelling_an_image_build_reaps_the_client_before_releasing_its_workspace() {
        let fixture = Fixture::new();
        let host = Arc::new(fixture.host());
        let authority = LocalPreviewImageBuilder::new(host.clone());
        let request = BrowserImageBuild::new(ContainerRuntime::Docker, SandboxKind::Browser);
        let marker = fixture.0.join("wait-for-build");
        fs::write(&marker, "").unwrap();
        let mut build = tokio::spawn(authority.build(request));
        let pid = timeout(Duration::from_secs(3), async {
            loop {
                if let Ok(pid) = fs::read_to_string(fixture.0.join("image-build.pid"))
                    && let Ok(pid) = pid.parse::<i32>()
                {
                    break pid;
                }
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_millis(10)) => {},
                    _ = &mut build => panic!("image build exited before cancellation"),
                }
            }
        })
        .await
        .expect("fake Docker build must start");
        build.abort();
        assert!(matches!(build.await, Err(error) if error.is_cancelled()));
        timeout(Duration::from_secs(3), host.drain()).await.unwrap();
        assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
        assert_eq!(io::Error::last_os_error().raw_os_error(), Some(libc::ESRCH));
        assert!(fs::read_dir(&host.workdir.0).unwrap().next().is_none());
        fs::remove_file(marker).unwrap();
        assert_eq!(authority.build(request).await.unwrap().exit_code, Some(0.0));
        host.drain().await;
    }

    #[tokio::test]
    async fn uses_scoped_argv_config_and_working_directory() {
        let fixture = Fixture::new();
        let host = fixture.host();
        let workdir = host.workdir.0.clone();
        assert_eq!(
            fs::metadata(&workdir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            host.run_docker(args("inspect", "id with spaces"), 2_000)
                .await,
            Ok("id with spaces".into())
        );
        let mut wrong_host = args("inspect", "id");
        wrong_host[1] = "tcp://127.0.0.1:2375".into();
        for rejected in [wrong_host, args("context", "id")] {
            assert_eq!(
                host.run_docker(rejected, 2_000).await,
                Err(HostError::Error("Invalid preview Docker command".into()))
            );
        }
        drop(host);
        assert!(!workdir.exists());
    }

    #[tokio::test]
    async fn bounds_output_and_time_and_preserves_docker_failure() {
        let fixture = Fixture::new();
        let host = fixture.host();
        assert_eq!(
            host.run_docker(args("create", "image"), 2_000).await,
            Err(HostError::Error("stdout maxBuffer length exceeded".into()))
        );
        let result = tokio::time::timeout(
            Duration::from_secs(2),
            host.run_docker(args("start", CONTAINER_ID), 50),
        )
        .await
        .expect("subprocess is cancelled on timeout");
        assert!(
            matches!(result, Err(HostError::Error(message)) if message.starts_with("Command failed:"))
        );
        let result = host.run_docker(args("rm", "id"), 2_000).await;
        assert!(
            matches!(result, Err(HostError::Error(message)) if message.ends_with("No such container\n"))
        );
    }

    #[tokio::test]
    async fn attached_start_uses_only_a_full_id_and_exchanges_framed_messages() {
        let fixture = Fixture::new();
        let host = fixture.host();
        for invalid in ["abc", "--attach", &"A".repeat(64), &"g".repeat(64)] {
            assert!(matches!(
                host.start_attached(invalid),
                Err(HostError::Error(_))
            ));
        }
        let bypass = [
            "--host",
            ENDPOINT,
            "start",
            "--attach",
            "--interactive",
            CONTAINER_ID,
        ];
        assert_eq!(
            host.run_docker(bypass.map(str::to_owned).into(), 2_000)
                .await,
            Err(HostError::Error("Invalid preview Docker command".into()))
        );
        let child_pid_path = host.workdir.0.join("child.pid");
        assert!(!child_pid_path.exists());
        let mut pipe = host.start_attached(CONTAINER_ID).unwrap();
        assert_eq!(pipe.probe().await, Ok(()));
        assert_eq!(pipe.probe().await, Ok(()));
        let drain = host.drain();
        tokio::pin!(drain);
        assert_eq!(futures_util::poll!(&mut drain), Poll::Pending);
        let pid = fs::read_to_string(child_pid_path).unwrap().parse().unwrap();
        drop(pipe);
        timeout(Duration::from_secs(2), drain).await.unwrap();
        // The supervisor has reaped the fake Docker client.
        assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
    }

    #[tokio::test]
    async fn attached_pipe_fails_closed_on_oversize_mismatched_and_partial_frames() {
        let fixture = Fixture::new();
        let host = fixture.host();
        for (byte, error) in [
            ("b", "frame exceeds the byte limit"),
            ("c", "invalid command response"),
            ("d", "pipe ended before a response"),
        ] {
            let mut pipe = host.start_attached(&byte.repeat(64)).unwrap();
            assert_eq!(pipe.probe().await, Err(cdp_error(error)));
            assert_eq!(pipe.probe().await, Err(cdp_error("pipe is closed")));
        }
        timeout(Duration::from_secs(2), host.drain()).await.unwrap();
    }

    #[tokio::test]
    async fn attached_pipe_rejects_replies_in_post_response_event_waits() {
        let fixture = Fixture::new();
        let host = fixture.host();
        let mut pipe = host.start_attached(&"f".repeat(64)).unwrap();
        pipe.probe().await.unwrap();

        let mut io = pipe.take_io().unwrap();
        let event = io.read_event().await.unwrap();
        assert_eq!(dom_ready(&event, "page"), Some(("main", "document")));
        assert_eq!(
            io.read_event().await,
            Err(cdp_error("unexpected message while waiting for an event"))
        );
    }

    #[tokio::test]
    async fn attached_pipe_cancellation_or_timeout_closes_client_and_reaps_it() {
        let fixture = Fixture::new();
        let host = fixture.host();
        let id = "e".repeat(64);
        let mut pipe = host.start_attached(&id).unwrap();
        assert!(
            timeout(Duration::from_millis(100), pipe.probe())
                .await
                .is_err()
        );
        assert_eq!(pipe.probe().await, Err(cdp_error("pipe is closed")));
        timeout(Duration::from_secs(2), host.drain()).await.unwrap();
        let mut pipe = host.start_attached(&id).unwrap();
        assert_eq!(pipe.probe().await, Err(cdp_error("request timed out")));
        assert_eq!(pipe.probe().await, Err(cdp_error("pipe is closed")));
        timeout(Duration::from_secs(2), host.drain()).await.unwrap();
    }

    #[tokio::test]
    async fn rfb_relays_binary_data_and_closes_at_lease_end() {
        let fixture = Fixture::new();
        let host = fixture.host();
        let (lease, lifetime) = watch::channel(());
        let mut client = host
            .open_preview_rfb(CONTAINER_ID, lifetime.clone())
            .await
            .unwrap();
        let mut greeting = [0; 12];
        client.read_exact(&mut greeting).await.unwrap();
        assert_eq!(&greeting, b"RFB 003.008\n");
        client.write_all(&greeting).await.unwrap();
        let mut security = [0; 2];
        client.read_exact(&mut security).await.unwrap();
        assert_eq!(security, [1, 1]);
        drop(lease);
        assert_eq!(
            timeout(Duration::from_secs(2), client.read(&mut greeting))
                .await
                .unwrap()
                .unwrap(),
            0
        );
        timeout(Duration::from_secs(3), host.drain()).await.unwrap();
        assert_eq!(
            host.open_preview_rfb(CONTAINER_ID, lifetime)
                .await
                .unwrap_err(),
            rfb_error("invalid or closed lease")
        );
    }

    #[tokio::test]
    async fn rfb_rejects_bad_ids_and_greetings_and_bounds_pending_clients() {
        let fixture = Fixture::new();
        let mut host = fixture.host();
        host.rfb_streams = Arc::new(Semaphore::new(1));
        let (_lease, lifetime) = watch::channel(());
        assert_eq!(
            host.open_preview_rfb("preview-name", lifetime.clone())
                .await
                .unwrap_err(),
            rfb_error("invalid or closed lease")
        );
        assert_eq!(
            host.open_preview_rfb(&"b".repeat(64), lifetime.clone())
                .await
                .unwrap_err(),
            rfb_error("invalid or missing protocol greeting")
        );
        timeout(Duration::from_secs(3), host.drain()).await.unwrap();

        let pending = host.open_preview_rfb(&"c".repeat(64), lifetime.clone());
        assert_eq!(
            host.open_preview_rfb(CONTAINER_ID, lifetime.clone())
                .await
                .unwrap_err(),
            rfb_error("connection capacity reached")
        );
        drop(pending);
        timeout(Duration::from_secs(3), host.drain()).await.unwrap();
        let client = host.open_preview_rfb(CONTAINER_ID, lifetime).await.unwrap();
        drop(client);
        timeout(Duration::from_secs(3), host.drain()).await.unwrap();
    }

    #[tokio::test]
    async fn drains_teardown_submitted_by_an_in_flight_task() {
        let fixture = Fixture::new();
        let host = Arc::new(fixture.host());
        let (finish_launch, launch) = oneshot::channel();
        let (teardown_started, teardown) = oneshot::channel();
        let (finish_teardown, release) = oneshot::channel();
        let active_host = host.clone();
        host.supervise_preview(Box::pin(async move {
            launch.await.unwrap();
            active_host.supervise_preview(Box::pin(async move {
                teardown_started.send(()).unwrap();
                release.await.unwrap();
                Ok(())
            }));
            Ok(())
        }));
        let drain = host.drain();
        tokio::pin!(drain);
        assert_eq!(futures_util::poll!(&mut drain), Poll::Pending);
        finish_launch.send(()).unwrap();
        teardown.await.unwrap();
        assert_eq!(futures_util::poll!(&mut drain), Poll::Pending);
        finish_teardown.send(()).unwrap();
        drain.await;
    }
}
