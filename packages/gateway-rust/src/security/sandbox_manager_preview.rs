//! Local Docker lease for a session-owned visual preview. The runtime supplies
//! session authorization and a host that supervises engine work through shutdown.
use super::{BrowserProbe, ContainerRuntime, Result, SandboxKind, SandboxManager, error};
use futures_util::future::BoxFuture;
use serde::Deserialize;
use std::{
    collections::HashMap,
    net::Ipv4Addr,
    num::NonZeroU16,
    path::{Component, Path},
    sync::Arc,
};
use tokio::sync::oneshot;

const ATTEMPT_LABEL: &str = "dev.jait.preview-attempt";
const PUBLISHED_PORTS: [u16; 3] = [6080, 5900, 9223];
const INSPECT_FORMAT: &str = r#"{"id":{{json .Id}},"name":{{json .Name}},"attempt":{{json (index .Config.Labels "dev.jait.preview-attempt")}},"ports":{{json .NetworkSettings.Ports}}}"#;

/// The composed runtime must bind this capability to the authenticated session,
/// a local Docker host and an admitted launch. Probes must disable proxying and
/// redirects and let cancellation close the request.
pub trait PreviewBrowserAuthority: Send + Sync + 'static {
    fn authorize_start(&self) -> Result<()>;
    fn probe(&self, target: BrowserProbe, timeout_ms: u64) -> BoxFuture<'static, Result<bool>>;
}

/// Gateway-owned Docker capability for preview leases. Run the fixed Docker
/// executable with these arguments in a pinned working directory and with no
/// ambient Docker context overrides. Bound output and subprocess lifetime.
/// Retain supervised work through shutdown, including teardown it submits.
pub trait PreviewDockerHost: Send + Sync + 'static {
    fn run_docker(&self, args: Vec<String>, timeout_ms: u64) -> BoxFuture<'static, Result<String>>;
    fn supervise_preview(&self, task: BoxFuture<'static, Result<()>>);
}

/// Keep the lease in the owning preview session for as long as it uses the
/// endpoints. Automatic and explicit teardown address the full container ID.
pub struct OwnedPreviewBrowser {
    container: PreviewContainer,
    pub novnc_port: NonZeroU16,
    pub vnc_port: NonZeroU16,
    pub cdp_port: NonZeroU16,
}

impl OwnedPreviewBrowser {
    pub async fn stop(self) -> Result<()> {
        self.container.stop().await
    }
}

/// Launches preview browsers through one configured Unix socket. The runtime
/// supplies the socket at bootstrap and freshly authorizes each session launch.
#[derive(Clone)]
pub struct PreviewBrowserLauncher {
    host: Arc<dyn PreviewDockerHost>,
    endpoint: String,
}

impl PreviewBrowserLauncher {
    pub fn new(host: Arc<dyn PreviewDockerHost>, socket: &Path) -> Result<Self> {
        Ok(Self {
            host,
            endpoint: docker_socket_endpoint(socket)?,
        })
    }

    async fn run(&self, args: Vec<String>, timeout_ms: u64) -> Result<String> {
        let mut argv = vec!["--host".into(), self.endpoint.clone()];
        argv.extend(args);
        self.host.run_docker(argv, timeout_ms).await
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

fn is_full_container_id(id: &str) -> bool {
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

#[derive(Deserialize)]
struct ContainerInspect {
    id: String,
    name: String,
    attempt: Option<String>,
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

    fn loopback_ports(&self) -> Option<[NonZeroU16; 3]> {
        let ports = self.ports.as_ref()?;
        if ports.values().filter(|binding| binding.is_some()).count() != PUBLISHED_PORTS.len() {
            return None;
        }
        let lookup = |port| {
            let [binding] = ports.get(&format!("{port}/tcp"))?.as_deref()? else {
                return None;
            };
            (binding.host_ip == Ipv4Addr::LOCALHOST).then(|| binding.host_port.parse().ok())?
        };
        let [novnc, vnc, cdp] = PUBLISHED_PORTS.map(lookup);
        let (novnc, vnc, cdp) = (novnc?, vnc?, cdp?);
        (novnc != vnc && novnc != cdp && vnc != cdp).then_some([novnc, vnc, cdp])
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
        authority.authorize_start()?;
        self.start_authorized(authority).await
    }

    async fn start_authorized(
        &self,
        authority: Arc<dyn PreviewBrowserAuthority>,
    ) -> Result<OwnedPreviewBrowser> {
        let docker = self.clone();
        let (mut send, receive) = oneshot::channel();
        self.host.supervise_preview(Box::pin(async move {
            let startup = start(docker, authority.as_ref(), &mut send).await;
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
        authority.authorize_start()?;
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
    authority: &dyn PreviewBrowserAuthority,
    send: &mut oneshot::Sender<Result<OwnedPreviewBrowser>>,
) -> Result<OwnedPreviewBrowser> {
    let validate = |send: &oneshot::Sender<_>| {
        if send.is_closed() {
            return Err(error("Preview browser startup cancelled"));
        }
        authority.authorize_start()
    };
    validate(send)?;
    let attempt = uuid::Uuid::new_v4().simple().to_string();
    let name = format!("jait-preview-browser-{attempt}");
    let container = create(docker.clone(), &name, &attempt).await?;
    validate(send)?;
    let id = container
        .id
        .as_deref()
        .expect("created preview container ID");
    docker
        .run(["start", id].map(str::to_owned).into(), 30_000)
        .await?;
    validate(send)?;
    let inspected = docker
        .inspect(id)
        .await?
        .filter(|report| report.id == id && report.matches_attempt(&name, &attempt))
        .ok_or_else(|| error("Docker preview container did not match its launch attempt"))?;
    let [novnc_port, vnc_port, cdp_port] = inspected
        .loopback_ports()
        .ok_or_else(|| error("Docker preview endpoints were not bound to loopback"))?;
    let readiness = async {
        let probe = |target, timeout| authority.probe(target, timeout);
        SandboxManager::wait_browser_ready(
            probe,
            BrowserProbe::Http(format!("http://127.0.0.1:{novnc_port}/vnc_lite.html")),
        )
        .await?;
        SandboxManager::wait_browser_ready(
            probe,
            BrowserProbe::Http(format!("http://127.0.0.1:{cdp_port}/json/version")),
        )
        .await
    };
    tokio::select! {
        biased;
        _ = send.closed() => return Err(error("Preview browser startup cancelled")),
        result = readiness => result?,
    }
    validate(send)?;
    Ok(OwnedPreviewBrowser {
        container,
        novnc_port,
        vnc_port,
        cdp_port,
    })
}

async fn create(
    docker: PreviewBrowserLauncher,
    name: &str,
    attempt: &str,
) -> Result<PreviewContainer> {
    let mut args = vec![
        "create".into(),
        "--rm".into(),
        "--pull=never".into(),
        "--name".into(),
        name.into(),
        "--label".into(),
        "dev.jait.kind=preview-browser".into(),
        "--label".into(),
        format!("{ATTEMPT_LABEL}={attempt}"),
    ];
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
