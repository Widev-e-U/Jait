//! Local Docker lease for a session-owned visual preview. The runtime supplies
//! session authorization and a host that supervises engine work through shutdown.
use super::{ContainerRuntime, Result, SandboxKind, SandboxManager, error};
use futures_util::future::BoxFuture;
use serde::Deserialize;
use std::{
    collections::HashMap,
    net::Ipv4Addr,
    num::NonZeroU16,
    path::{Component, Path},
    sync::Arc,
};
use tokio::sync::{oneshot, watch};

#[path = "sandbox_manager_preview_cdp.rs"]
mod cdp;
pub use cdp::{PreviewBrowserProbe, PreviewCdpTarget};

#[cfg(unix)]
#[path = "sandbox_manager_preview_isolated.rs"]
mod isolated;
#[cfg(unix)]
pub use isolated::{
    IsolatedPreviewBrowser, PreviewInteraction, PreviewPageMetrics, PreviewPipeControl,
    PreviewRfbAccess,
};

const ATTEMPT_LABEL: &str = "dev.jait.preview-attempt";
const PUBLISHED_PORTS: [u16; 3] = [6080, 5900, 9223];
const INSPECT_FORMAT: &str = r#"{"id":{{json .Id}},"name":{{json .Name}},"attempt":{{json (index .Config.Labels "dev.jait.preview-attempt")}},"running":{{json .State.Running}},"ports":{{json .NetworkSettings.Ports}}}"#;

/// Shared identity and lower time bound for a single preview sharing interval.
#[cfg(unix)]
pub struct PreviewNetworkGrant {
    pub started_at: std::time::SystemTime,
    pub revoked: crate::execution::process_runner::ProcessCancellation,
}

/// The composed runtime must bind this capability to the authenticated session,
/// a local Docker host and an admitted launch. Each check must use current
/// session ownership. The default probe uses direct, bounded loopback HTTP.
pub trait PreviewBrowserAuthority: Send + Sync + 'static {
    fn authorize_start(&self) -> BoxFuture<'_, Result<()>>;

    fn authorize_capture(&self) -> BoxFuture<'_, Result<()>> {
        Box::pin(async { Err(error("Preview capture is unavailable")) })
    }

    /// Event capture for the agent is opt-in and belongs to a single sharing interval.
    #[cfg(unix)]
    fn network_grant(&self) -> Option<Arc<PreviewNetworkGrant>> {
        None
    }

    fn probe(
        &self,
        target: PreviewBrowserProbe,
        timeout_ms: u64,
    ) -> BoxFuture<'static, Result<bool>> {
        Box::pin(target.ready(timeout_ms))
    }
}

/// Gateway-owned Docker capability for preview leases. Run the fixed Docker
/// executable with these arguments in a pinned working directory and with no
/// ambient Docker context overrides. Bound output and subprocess lifetime.
/// Retain supervised work through shutdown, including teardown it submits.
pub trait PreviewDockerHost: Send + Sync + 'static {
    fn run_docker(&self, args: Vec<String>, timeout_ms: u64) -> BoxFuture<'static, Result<String>>;
    #[cfg(unix)]
    fn start_preview_attached(&self, _id: &str) -> Result<Box<dyn PreviewPipeControl>> {
        Err(error(
            "Preview Docker host does not support attached startup",
        ))
    }

    #[cfg(unix)]
    fn open_preview_rfb(
        &self,
        _id: &str,
        _lifetime: watch::Receiver<()>,
    ) -> BoxFuture<'static, Result<tokio::io::DuplexStream>> {
        Box::pin(async { Err(error("Preview Docker host does not support private RFB")) })
    }

    fn supervise_preview(&self, task: BoxFuture<'static, Result<()>>);
}

/// Keep the lease in the owning preview session for as long as it uses the
/// endpoints. Automatic and explicit teardown address the full container ID.
pub struct OwnedPreviewBrowser {
    // Dropped before the container so samplers see teardown when it begins.
    sampling: watch::Sender<()>,
    container: PreviewContainer,
    authority: Arc<dyn PreviewBrowserAuthority>,
    ports: PreviewPorts,
}

impl OwnedPreviewBrowser {
    pub fn novnc_port(&self) -> NonZeroU16 {
        self.ports.novnc
    }

    pub fn vnc_port(&self) -> NonZeroU16 {
        self.ports.vnc
    }

    /// Select the single page of this live lease. Keep the lease and recheck
    /// session authority when attaching or sampling after discovery.
    pub async fn discover_cdp_target(&self) -> Result<PreviewCdpTarget> {
        self.authority.authorize_start().await?;
        self.verify_bindings().await?;
        self.authority.authorize_start().await?;
        let target = cdp::discover(self.ports.cdp, self.container.id()).await?;
        self.verify_bindings().await?;
        self.authority.authorize_start().await?;
        Ok(target)
    }

    /// Read the address of the same page under current lease authority.
    pub async fn current_page_url(&self, target: &PreviewCdpTarget) -> Result<Option<String>> {
        self.url_sampler(target)?.current_page_url().await
    }

    /// Snapshot a read-only handle without borrowing the session or keeping
    /// the container alive. The caller must recheck the preview generation and
    /// session authority before applying the result.
    pub fn url_sampler(&self, target: &PreviewCdpTarget) -> Result<PreviewUrlSampler> {
        let id = self.container.id();
        if !target.belongs_to(self.ports.cdp, id) {
            return Err(error("Preview CDP target does not belong to this lease"));
        }
        Ok(PreviewUrlSampler {
            lifetime: self.sampling.subscribe(),
            docker: self.container.docker.clone(),
            authority: self.authority.clone(),
            ports: self.ports,
            container_id: id.to_owned(),
            target: target.clone(),
        })
    }

    async fn verify_bindings(&self) -> Result<()> {
        self.container
            .docker
            .verify_bindings(self.container.id(), self.ports)
            .await
    }

    pub async fn stop(self) -> Result<()> {
        drop(self.sampling);
        self.container.stop().await
    }
}

/// A read-only CDP sampler for the page of one live preview browser lease.
#[derive(Clone)]
pub struct PreviewUrlSampler {
    lifetime: watch::Receiver<()>,
    docker: PreviewBrowserLauncher,
    authority: Arc<dyn PreviewBrowserAuthority>,
    ports: PreviewPorts,
    container_id: String,
    target: PreviewCdpTarget,
}

impl PreviewUrlSampler {
    /// A missing or sensitive address leaves the last published address intact.
    pub async fn current_page_url(&self) -> Result<Option<String>> {
        let mut lifetime = self.lifetime.clone();
        let query = tokio::time::timeout(cdp::QUERY_TIMEOUT, async {
            self.authority.authorize_start().await?;
            self.docker
                .verify_bindings(&self.container_id, self.ports)
                .await?;
            self.authority.authorize_start().await?;
            let url = self.target.current_url().await?;
            self.docker
                .verify_bindings(&self.container_id, self.ports)
                .await?;
            self.authority.authorize_start().await?;
            Ok(url)
        });
        let result = tokio::select! {
            biased;
            // The sender never sends a value. Its closure revokes the sampler.
            _ = lifetime.changed() => return Err(error("Preview browser lease ended")),
            result = query => result,
        };
        if lifetime.has_changed().is_err() {
            return Err(error("Preview browser lease ended"));
        }
        result.map_err(|_| error("Preview CDP page URL query timed out"))?
    }
}

/// Launches preview browsers through one configured Unix socket. The runtime
/// supplies the socket at bootstrap and freshly authorizes each session launch.
#[derive(Clone)]
pub struct PreviewBrowserLauncher {
    host: Arc<dyn PreviewDockerHost>,
    endpoint: String,
    #[cfg(unix)]
    public_engine: isolated::PublicBrowserEngine,
}

impl PreviewBrowserLauncher {
    pub fn new(host: Arc<dyn PreviewDockerHost>, socket: &Path) -> Result<Self> {
        Ok(Self {
            host,
            endpoint: docker_socket_endpoint(socket)?,
            #[cfg(unix)]
            public_engine: Default::default(),
        })
    }

    async fn run(&self, args: Vec<String>, timeout_ms: u64) -> Result<String> {
        let mut argv = vec!["--host".into(), self.endpoint.clone()];
        argv.extend(args);
        self.host.run_docker(argv, timeout_ms).await
    }

    #[cfg(unix)]
    pub(crate) async fn inspect_profile(
        &self,
        name: &str,
        attempt: &str,
    ) -> Result<Option<(String, Option<NonZeroU16>)>> {
        let Some(report) = self
            .inspect(name)
            .await?
            .filter(|r| r.matches_attempt(name, attempt))
        else {
            return Ok(None);
        };
        let port = report
            .running
            .then(|| report.loopback_port(6080, 1))
            .flatten();
        Ok(Some((report.id, port)))
    }

    #[cfg(unix)]
    pub(crate) async fn wait_for_profile(port: NonZeroU16) -> Result<()> {
        SandboxManager::wait_browser_ready(
            |target: PreviewBrowserProbe, timeout| Box::pin(target.ready(timeout)),
            PreviewBrowserProbe::novnc(port),
        )
        .await
    }

    async fn inspect(&self, reference: &str) -> Result<Option<ContainerInspect>> {
        let response = self
            .run(
                [
                    "inspect",
                    "--type",
                    "container",
                    "--format",
                    INSPECT_FORMAT,
                    reference,
                ]
                .map(str::to_owned)
                .into(),
                15_000,
            )
            .await;
        match response {
            Ok(output) => serde_json::from_str(&output)
                .map(Some)
                .map_err(|_| error("Invalid Docker preview container inspection")),
            Err(failure) if no_such_container(&failure) => Ok(None),
            Err(failure) => Err(failure),
        }
    }

    async fn verify_bindings(&self, id: &str, ports: PreviewPorts) -> Result<()> {
        let inspected = self.inspect(id).await?;
        if inspected.is_some_and(|report| {
            report.id == id && report.running && report.loopback_ports() == Some(ports)
        }) {
            return Ok(());
        }
        Err(error("Preview browser lease no longer owns its endpoints"))
    }

    async fn remove(&self, id: &str) -> Result<()> {
        match self
            .run(["rm", "-f", id].map(str::to_owned).into(), 15_000)
            .await
        {
            Ok(_) => Ok(()),
            Err(failure) if no_such_container(&failure) => Ok(()),
            Err(failure) => Err(failure),
        }
    }
}

pub(crate) fn docker_socket_endpoint(socket: &Path) -> Result<String> {
    let path = socket
        .to_str()
        .filter(|path| !path.chars().any(char::is_control))
        .filter(|_| {
            socket.is_absolute()
                && socket.file_name().is_some()
                && !socket.components().any(|part| part == Component::ParentDir)
        })
        .ok_or_else(|| error("Preview browser requires an absolute local Docker socket"))?;
    Ok(format!("unix://{path}"))
}

fn no_such_container(failure: &crate::tools::core_io::HostError) -> bool {
    let crate::tools::core_io::HostError::Error(message) = failure else {
        return false;
    };
    message.to_ascii_lowercase().contains("no such container")
}

pub(crate) fn is_full_container_id(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

struct PreviewContainer {
    docker: PreviewBrowserLauncher,
    id: Option<String>,
}

impl PreviewContainer {
    fn id(&self) -> &str {
        self.id.as_deref().expect("leased preview container ID")
    }

    async fn stop(mut self) -> Result<()> {
        if let Some(id) = self.id.as_deref() {
            self.docker.remove(id).await?;
            self.id = None;
        }
        Ok(())
    }
}

impl Drop for PreviewContainer {
    fn drop(&mut self) {
        if let Some(id) = self.id.take() {
            let docker = self.docker.clone();
            self.docker
                .host
                .supervise_preview(Box::pin(async move { docker.remove(&id).await }));
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct PreviewPorts {
    novnc: NonZeroU16,
    vnc: NonZeroU16,
    cdp: NonZeroU16,
}

#[derive(Deserialize)]
struct ContainerInspect {
    id: String,
    name: String,
    attempt: Option<String>,
    running: bool,
    ports: Option<HashMap<String, Option<Vec<PortBinding>>>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct PortBinding {
    #[serde(rename = "HostIp")]
    host_ip: Ipv4Addr,
    host_port: String,
}

impl ContainerInspect {
    fn matches_attempt(&self, name: &str, attempt: &str) -> bool {
        is_full_container_id(&self.id)
            && self.name.strip_prefix('/') == Some(name)
            && self.attempt.as_deref() == Some(attempt)
    }

    fn loopback_port(&self, port: u16, expected: usize) -> Option<NonZeroU16> {
        let ports = self.ports.as_ref()?;
        if ports.values().filter(|binding| binding.is_some()).count() != expected {
            return None;
        }
        let [binding] = ports.get(&format!("{port}/tcp"))?.as_deref()? else {
            return None;
        };
        (binding.host_ip == Ipv4Addr::LOCALHOST).then(|| binding.host_port.parse().ok())?
    }

    fn loopback_ports(&self) -> Option<PreviewPorts> {
        let [novnc, vnc, cdp] =
            PUBLISHED_PORTS.map(|port| self.loopback_port(port, PUBLISHED_PORTS.len()));
        let (novnc, vnc, cdp) = (novnc?, vnc?, cdp?);
        (novnc != vnc && novnc != cdp && vnc != cdp).then_some(PreviewPorts { novnc, vnc, cdp })
    }
}

impl PreviewBrowserLauncher {
    /// Lease the prepared browser image without a project path, mount, caller
    /// supplied port, or remote engine. The caller must enforce browser network
    /// policy before allowing navigation.
    pub async fn start(
        &self,
        authority: Arc<dyn PreviewBrowserAuthority>,
    ) -> Result<OwnedPreviewBrowser> {
        authority.authorize_start().await?;
        self.start_authorized(authority).await
    }

    async fn start_authorized(
        &self,
        authority: Arc<dyn PreviewBrowserAuthority>,
    ) -> Result<OwnedPreviewBrowser> {
        let docker = self.clone();
        let (mut send, receive) = oneshot::channel();
        self.host.supervise_preview(Box::pin(async move {
            let startup = start(docker, authority, &mut send).await;
            // A dropped receiver drops the lease even if startup just completed.
            let _ = send.send(startup);
            Ok(())
        }));
        receive
            .await
            .map_err(|_| error("Preview browser supervisor stopped during startup"))?
    }
}

impl SandboxManager {
    pub async fn start_preview_browser(
        &self,
        socket: &Path,
        authority: Arc<dyn PreviewBrowserAuthority>,
    ) -> Result<OwnedPreviewBrowser> {
        authority.authorize_start().await?;
        if !matches!(self.runtime, ContainerRuntime::Docker) {
            return Err(error("Preview browser requires a local Docker engine"));
        }
        PreviewBrowserLauncher::new(
            Arc::new(ManagedPreviewDockerHost(self.host.clone())),
            socket,
        )?
        .start_authorized(authority)
        .await
    }
}

pub(super) struct ManagedPreviewDockerHost(pub(super) Arc<dyn super::Host>);

impl PreviewDockerHost for ManagedPreviewDockerHost {
    fn run_docker(&self, args: Vec<String>, timeout_ms: u64) -> BoxFuture<'static, Result<String>> {
        let mut argv = vec!["docker".into()];
        argv.extend(args);
        let run = self.0.run(argv, timeout_ms);
        Box::pin(async move {
            let output = run.await?;
            let text = String::from_utf16_lossy(&output.output.0);
            if output.exit_code == Some(0.0) && !output.timed_out {
                Ok(text)
            } else {
                Err(error(text))
            }
        })
    }

    fn supervise_preview(&self, task: BoxFuture<'static, Result<()>>) {
        self.0.supervise(task);
    }
}

async fn start(
    docker: PreviewBrowserLauncher,
    authority: Arc<dyn PreviewBrowserAuthority>,
    send: &mut oneshot::Sender<Result<OwnedPreviewBrowser>>,
) -> Result<OwnedPreviewBrowser> {
    authorize_start(authority.as_ref(), send).await?;
    let attempt = uuid::Uuid::new_v4().simple().to_string();
    let name = format!("jait-preview-browser-{attempt}");
    let container = create(docker.clone(), &name, &attempt).await?;
    authorize_start(authority.as_ref(), send).await?;
    let id = container.id();
    docker
        .run(["start", id].map(str::to_owned).into(), 30_000)
        .await?;
    authorize_start(authority.as_ref(), send).await?;
    let inspected = docker
        .inspect(id)
        .await?
        .filter(|report| {
            report.id == id && report.running && report.matches_attempt(&name, &attempt)
        })
        .ok_or_else(|| {
            error("Docker preview container did not match its running launch attempt")
        })?;
    let ports = inspected
        .loopback_ports()
        .ok_or_else(|| error("Docker preview endpoints were not bound to loopback"))?;
    authorize_start(authority.as_ref(), send).await?;
    let readiness = async {
        let probe = |target, timeout| authority.probe(target, timeout);
        SandboxManager::wait_browser_ready(probe, PreviewBrowserProbe::novnc(ports.novnc)).await?;
        SandboxManager::wait_browser_ready(probe, PreviewBrowserProbe::cdp(ports.cdp)).await
    };
    tokio::select! {
        biased;
        _ = send.closed() => return Err(error("Preview browser startup cancelled")),
        result = readiness => result?,
    }
    authorize_start(authority.as_ref(), send).await?;
    Ok(OwnedPreviewBrowser {
        sampling: watch::channel(()).0,
        container,
        authority,
        ports,
    })
}

async fn authorize_start<T>(
    authority: &dyn PreviewBrowserAuthority,
    send: &mut oneshot::Sender<Result<T>>,
) -> Result<()> {
    tokio::select! {
        biased;
        _ = send.closed() => Err(error("Preview browser startup cancelled")),
        result = authority.authorize_start() => result,
    }
}

async fn create(
    docker: PreviewBrowserLauncher,
    name: &str,
    attempt: &str,
) -> Result<PreviewContainer> {
    let mut args = create_args(name, attempt);
    for port in PUBLISHED_PORTS {
        args.extend(["--publish".into(), format!("127.0.0.1::{port}/tcp")]);
    }
    args.push(SandboxKind::Browser.image().into());

    // Create first so a lost daemon response cannot leave a running browser.
    // Never lease the name: a collision may belong to a different attempt.
    let failure = match docker.run(args, 30_000).await {
        Ok(reply) if is_full_container_id(reply.trim()) => {
            return Ok(PreviewContainer {
                docker,
                id: Some(reply.trim().to_owned()),
            });
        }
        Ok(_) => error("Docker did not return a full preview container ID"),
        Err(failure) => failure,
    };
    // Even on cancellation, reconcile a partial create using exact attempt
    // ownership and remove only the proven full ID. A collision is left intact.
    if let Some(inspected) = docker
        .inspect(name)
        .await?
        .filter(|report| report.matches_attempt(name, attempt))
    {
        PreviewContainer {
            docker,
            id: Some(inspected.id),
        }
        .stop()
        .await?;
    }
    Err(failure)
}

fn create_args(name: &str, attempt: &str) -> Vec<String> {
    vec![
        "create".into(),
        "--rm".into(),
        "--pull=never".into(),
        "--name".into(),
        name.into(),
        "--label".into(),
        "dev.jait.kind=preview-browser".into(),
        "--label".into(),
        format!("{ATTEMPT_LABEL}={attempt}"),
    ]
}
