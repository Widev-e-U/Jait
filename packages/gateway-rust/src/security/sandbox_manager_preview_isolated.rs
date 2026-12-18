//! The isolated browser uses a relay for origin traffic, an attached pipe for
//! CDP, and a private Unix socket for RFB. The engine is gateway-owned and local.
use super::{
    ContainerInspect, PreviewBrowserAuthority, PreviewBrowserLauncher, PreviewContainer, Result,
    SandboxKind, authorize_start, create_args, error,
};
use crate::{execution::process_runner::ProcessCancellation, routes::preview::HistoryDirection};
use futures_util::future::BoxFuture;
use serde::Deserialize;
use serde_json::Value;
use std::{collections::HashMap, fs, os::unix::fs::FileTypeExt, path::Path, sync::Arc};
use tokio::{
    io::DuplexStream,
    sync::{mpsc, oneshot, watch},
};
use url::{Host, Url};

const UID: &str = "65534:65534";
const SOURCE_TARGET: &str = "/run/jait-preview-origin.sock";
const TMPFS: &str = "rw,nosuid,nodev,size=128m,mode=1777";
const ENTRYPOINT: &str = "/bin/bash";
const SCRIPT: &str = include_str!("sandbox_managed_preview.sh");
const INSPECT_ISOLATED: &str = r#"{"id":{{json .Id}},"name":{{json .Name}},"attempt":{{json (index .Config.Labels "dev.jait.preview-attempt")}},"running":{{json .State.Running}},"ports":{{json .NetworkSettings.Ports}},"config":{{json .Config}},"host":{{json .HostConfig}},"mounts":{{json .Mounts}},"networks":{{json .NetworkSettings.Networks}}}"#;

pub struct PreviewPageMetrics {
    pub url: String,
    pub title: String,
}

/// Only the owner-scoped tool registry can create an interaction. Its sharing
/// grant and cancellation follow the request through the browser worker.
pub struct PreviewInteraction {
    pub(crate) operation: Value,
    pub(crate) revoked: ProcessCancellation,
    pub(crate) cancel: ProcessCancellation,
}

impl PreviewInteraction {
    pub(crate) fn cancelled(&self) -> bool {
        self.revoked.is_cancelled() || self.cancel.is_cancelled()
    }
}

pub trait PreviewPipeControl: Send {
    fn editable_focus<'a>(
        &'a mut self,
        _origin: &'a url::Origin,
        _authority: &'a dyn PreviewBrowserAuthority,
    ) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async { Ok(false) })
    }
    fn configure_event_capture(
        &mut self,
        _origin: url::Origin,
        _authority: Arc<dyn PreviewBrowserAuthority>,
    ) {
    }
    fn network<'a>(
        &'a mut self,
        _origin: &'a url::Origin,
        _request: &'a PreviewInteraction,
        _authority: &'a dyn PreviewBrowserAuthority,
    ) -> BoxFuture<'a, Result<Option<Value>>> {
        Box::pin(async { Ok(None) })
    }
    fn browser_events(&mut self) -> BoxFuture<'_, Vec<Value>> {
        Box::pin(async { Vec::new() })
    }
    fn probe(&mut self) -> BoxFuture<'_, Result<()>>;
    fn navigate<'a>(&'a mut self, url: &'a Url) -> BoxFuture<'a, Result<()>>;
    fn navigate_page<'a>(&'a mut self, url: &'a Url) -> BoxFuture<'a, Result<()>> {
        self.navigate(url)
    }
    fn navigate_shared<'a>(
        &'a mut self,
        _url: &'a Url,
        _authority: &'a dyn PreviewBrowserAuthority,
        _revoked: &'a ProcessCancellation,
        _cancel: &'a ProcessCancellation,
    ) -> BoxFuture<'a, Result<()>> {
        Box::pin(async { Err(error("Shared preview navigation is unavailable")) })
    }
    fn reload(&mut self) -> BoxFuture<'_, Result<()>> {
        Box::pin(async { Err(error("Preview browser reload is unavailable")) })
    }
    fn history<'a>(
        &'a mut self,
        _direction: HistoryDirection,
        _origin: &'a url::Origin,
        _authority: &'a dyn PreviewBrowserAuthority,
        _cancel: &'a ProcessCancellation,
    ) -> BoxFuture<'a, Result<()>> {
        Box::pin(async { Err(error("Preview browser history is unavailable")) })
    }
    fn screenshot<'a>(
        &'a mut self,
        _origin: &'a url::Origin,
    ) -> BoxFuture<'a, Result<Option<String>>> {
        Box::pin(async { Ok(None) })
    }
    fn screenshot_full_page<'a>(
        &'a mut self,
        origin: &'a url::Origin,
    ) -> BoxFuture<'a, Result<Option<String>>> {
        self.screenshot(origin)
    }
    fn inspect<'a>(
        &'a mut self,
        _origin: &'a url::Origin,
        _selector: Option<&'a str>,
        _interaction: Option<&'a PreviewInteraction>,
        _authority: &'a dyn PreviewBrowserAuthority,
    ) -> BoxFuture<'a, Result<Option<serde_json::Value>>> {
        Box::pin(async { Ok(None) })
    }
    fn receive_idle_event(&mut self) -> BoxFuture<'_, Result<()>> {
        Box::pin(std::future::pending())
    }
    fn page_metrics(&mut self) -> BoxFuture<'_, Result<Option<PreviewPageMetrics>>>;
}

pub struct IsolatedPreviewBrowser {
    rfb_lifetime: watch::Sender<()>,
    rfb_access: PreviewRfbAccess,
    // Drop the attached client before submitting container removal.
    control: Box<dyn PreviewPipeControl>,
    initial_page: Option<PreviewPageMetrics>,
    container: PreviewContainer,
}

impl IsolatedPreviewBrowser {
    pub fn rfb_access(&self) -> PreviewRfbAccess {
        self.rfb_access.clone()
    }

    pub(crate) fn take_initial_page(&mut self) -> Option<PreviewPageMetrics> {
        self.initial_page.take()
    }

    pub(crate) async fn navigate_page(&mut self, url: &Url) -> Result<Option<PreviewPageMetrics>> {
        self.rfb_access.authority.authorize_start().await?;
        self.control.navigate_page(url).await?;
        self.page_metrics().await
    }

    pub(crate) async fn navigate_shared(
        &mut self,
        url: &Url,
        revoked: &ProcessCancellation,
        cancel: &ProcessCancellation,
    ) -> Result<Option<PreviewPageMetrics>> {
        let authority = self.rfb_access.authority.as_ref();
        authority.authorize_start().await?;
        self.control
            .navigate_shared(url, authority, revoked, cancel)
            .await?;
        if revoked.is_cancelled() || cancel.is_cancelled() {
            return Ok(None);
        }
        self.page_metrics().await
    }

    pub(crate) async fn reload(&mut self) -> Result<Option<PreviewPageMetrics>> {
        self.rfb_access.authority.authorize_start().await?;
        self.control.reload().await?;
        self.page_metrics().await
    }

    pub(crate) async fn history(
        &mut self,
        direction: HistoryDirection,
        origin: &url::Origin,
        cancel: &ProcessCancellation,
    ) -> Result<Option<PreviewPageMetrics>> {
        self.rfb_access.authority.authorize_start().await?;
        self.control
            .history(
                direction,
                origin,
                self.rfb_access.authority.as_ref(),
                cancel,
            )
            .await?;
        if cancel.is_cancelled() {
            return Ok(None);
        }
        self.page_metrics().await
    }

    pub(crate) async fn screenshot(&mut self, origin: &url::Origin) -> Result<Option<String>> {
        self.control.screenshot(origin).await
    }

    pub(crate) async fn screenshot_full_page(
        &mut self,
        origin: &url::Origin,
    ) -> Result<Option<String>> {
        self.control.screenshot_full_page(origin).await
    }

    pub(crate) async fn inspect(
        &mut self,
        origin: &url::Origin,
        selector: Option<&str>,
        interaction: Option<&PreviewInteraction>,
    ) -> Result<Option<serde_json::Value>> {
        self.control
            .inspect(
                origin,
                selector,
                interaction,
                self.rfb_access.authority.as_ref(),
            )
            .await
    }

    pub(crate) async fn network(
        &mut self,
        origin: &url::Origin,
        request: &PreviewInteraction,
    ) -> Result<Option<Value>> {
        self.control
            .network(origin, request, self.rfb_access.authority.as_ref())
            .await
    }

    pub(crate) async fn editable_focus(&mut self, origin: &url::Origin) -> Result<bool> {
        self.control
            .editable_focus(origin, self.rfb_access.authority.as_ref())
            .await
    }

    pub(crate) async fn browser_events(&mut self) -> Vec<Value> {
        self.control.browser_events().await
    }

    pub(crate) async fn receive_idle_event(&mut self) -> Result<()> {
        self.control.receive_idle_event().await
    }

    pub(crate) async fn page_metrics(&mut self) -> Result<Option<PreviewPageMetrics>> {
        self.rfb_access.authority.authorize_start().await?;
        let metrics = self.control.page_metrics().await?;
        self.rfb_access.authority.authorize_start().await?;
        Ok(metrics.filter(|metrics| super::cdp::can_publish_url(&metrics.url)))
    }

    pub async fn stop(self) -> Result<()> {
        drop(self.rfb_lifetime);
        drop(self.control);
        self.container.stop().await
    }
}

/// Capabilities cloned from a verified lease expire with the owning browser.
#[derive(Clone)]
pub struct PreviewRfbAccess {
    focus: Option<mpsc::Sender<oneshot::Sender<bool>>>,
    host: Arc<dyn super::PreviewDockerHost>,
    id: String,
    authority: Arc<dyn PreviewBrowserAuthority>,
    lifetime: watch::Receiver<()>,
}

impl PreviewRfbAccess {
    pub(crate) fn with_focus(mut self, sender: mpsc::Sender<oneshot::Sender<bool>>) -> Self {
        self.focus = Some(sender);
        self
    }

    pub(crate) fn same_browser(&self, other: &Self) -> bool {
        self.lifetime.same_channel(&other.lifetime)
    }

    pub(crate) async fn editable_focus(&self) -> bool {
        let Some(sender) = &self.focus else {
            return false;
        };
        let (reply, result) = oneshot::channel();
        if !self.is_open() || sender.try_send(reply).is_err() {
            return false;
        }
        tokio::select! {
            biased;
            () = self.closed() => false,
            result = result => result.unwrap_or(false),
        }
    }

    pub(crate) fn is_open(&self) -> bool {
        self.lifetime.has_changed().is_ok()
    }

    pub(crate) async fn closed(&self) {
        let _ = self.lifetime.clone().changed().await;
    }

    pub async fn open(&self) -> Result<DuplexStream> {
        require_rfb_lease(&self.lifetime)?;
        self.authority.authorize_start().await?;
        let stream = self
            .host
            .open_preview_rfb(&self.id, self.lifetime.clone())
            .await?;
        self.authority.authorize_start().await?;
        require_rfb_lease(&self.lifetime)?;
        Ok(stream)
    }
}

fn require_rfb_lease(lifetime: &watch::Receiver<()>) -> Result<()> {
    lifetime
        .has_changed()
        .map_err(|_| error("Preview browser lease has closed"))?;
    Ok(())
}

impl PreviewBrowserLauncher {
    /// Lease the prepared browser image for a gateway-owned relay. The caller
    /// owns the relay and binds the same origin and authority to both leases.
    pub async fn start_isolated(
        &self,
        authority: Arc<dyn PreviewBrowserAuthority>,
        relay_socket: &Path,
        origin: &Url,
    ) -> Result<IsolatedPreviewBrowser> {
        authority.authorize_start().await?;
        self.launch_isolated(
            authority,
            IsolatedLaunch::new(relay_socket, origin, SandboxKind::Browser.image())?,
        )
        .await
    }

    async fn launch_isolated(
        &self,
        authority: Arc<dyn PreviewBrowserAuthority>,
        launch: IsolatedLaunch,
    ) -> Result<IsolatedPreviewBrowser> {
        let docker = self.clone();
        let (mut send, receive) = oneshot::channel();
        self.host.supervise_preview(Box::pin(async move {
            let startup = start(docker, authority, launch, &mut send).await;
            let _ = send.send(startup);
            Ok(())
        }));
        receive
            .await
            .map_err(|_| error("Preview browser supervisor stopped during startup"))?
    }
}

struct IsolatedLaunch {
    source: String,
    image: &'static str,
    origin: Url,
    command: [String; 5],
}

impl IsolatedLaunch {
    fn new(relay_socket: &Path, origin: &Url, image: &'static str) -> Result<Self> {
        let source = relay_socket
            .to_str()
            .filter(|path| !path.contains([',', '"']) && !path.chars().any(char::is_control))
            .filter(|_| relay_socket.is_absolute())
            .filter(|_| fs::canonicalize(relay_socket).is_ok_and(|path| path == relay_socket))
            .filter(|_| {
                fs::symlink_metadata(relay_socket).is_ok_and(|info| info.file_type().is_socket())
            })
            .ok_or_else(|| error("Invalid managed preview relay socket path"))?;
        let address = match origin.host() {
            Some(Host::Domain("localhost")) => Some("localhost".to_owned()),
            Some(Host::Ipv4(ip)) if ip.is_loopback() => Some(ip.to_string()),
            Some(Host::Ipv6(ip)) if ip.is_loopback() => Some(ip.to_string()),
            _ => None,
        };
        let port = origin.port_or_known_default().filter(|port| *port != 0);
        if origin.scheme() != "http" || !origin.username().is_empty() || origin.password().is_some()
        {
            return Err(error("Managed preview requires a local HTTP origin"));
        }
        let (address, port) = address
            .zip(port)
            .ok_or_else(|| error("Managed preview requires a local HTTP origin"))?;
        Ok(Self {
            source: source.into(),
            image,
            origin: origin.clone(),
            command: [
                "-c".into(),
                SCRIPT.into(),
                "managed-preview".into(),
                address,
                port.to_string(),
            ],
        })
    }

    fn create_args(&self, name: &str, attempt: &str) -> Vec<String> {
        let mut args = create_args(name, attempt);
        args.extend(
            [
                "--interactive",
                "--init",
                "--network=none",
                "--ipc=private",
                "--cap-drop=ALL",
                "--security-opt=no-new-privileges",
                "--read-only",
                "--tmpfs",
            ]
            .map(str::to_owned),
        );
        args.push(format!("/tmp:{TMPFS}"));
        args.extend(
            [
                "--memory=384m",
                "--pids-limit=180",
                "--user",
                UID,
                "--mount",
            ]
            .map(str::to_owned),
        );
        args.push(format!(
            "type=bind,source={},target={SOURCE_TARGET},readonly",
            self.source
        ));
        args.extend(["--entrypoint", ENTRYPOINT, self.image].map(str::to_owned));
        args.extend(self.command.iter().cloned());
        args
    }
}

async fn start(
    docker: PreviewBrowserLauncher,
    authority: Arc<dyn PreviewBrowserAuthority>,
    launch: IsolatedLaunch,
    send: &mut oneshot::Sender<Result<IsolatedPreviewBrowser>>,
) -> Result<IsolatedPreviewBrowser> {
    authorize_start(authority.as_ref(), send).await?;
    let attempt = uuid::Uuid::new_v4().simple().to_string();
    let name = format!("jait-preview-browser-{attempt}");
    let created = docker
        .run(launch.create_args(&name, &attempt), 30_000)
        .await;
    // Reconcile even if the caller cancelled during create or the daemon
    // returned an error. Never remove by name or use an unverified ID.
    let report = docker.inspect(&name).await?;
    let container = report
        .filter(|report| report.matches_attempt(&name, &attempt))
        .map(|report| PreviewContainer {
            docker: docker.clone(),
            id: Some(report.id),
        });
    let created = created?;
    let container = container
        .filter(|container| created.trim() == container.id())
        .ok_or_else(|| error("Docker did not return the ID of the managed preview attempt"))?;
    let id = container.id();
    verify_isolation(&docker, &launch, id, &name, &attempt, false).await?;
    authorize_start(authority.as_ref(), send).await?;
    let mut control = docker.host.start_preview_attached(id)?;
    tokio::select! {
        biased;
        _ = send.closed() => return Err(error("Preview browser startup cancelled")),
        result = control.probe() => result?,
    }
    verify_isolation(&docker, &launch, id, &name, &attempt, true).await?;
    authorize_start(authority.as_ref(), send).await?;
    control.configure_event_capture(launch.origin.origin(), authority.clone());
    let initial_page = tokio::select! {
        biased;
        _ = send.closed() => return Err(error("Preview browser startup cancelled")),
        result = async {
            control.navigate(&launch.origin).await?;
            Ok::<_, crate::tools::core_io::HostError>(control.page_metrics().await.ok().flatten()
                .filter(|page| super::cdp::can_publish_url(&page.url) && page.url != "about:blank"))
        } => result?,
    };
    authorize_start(authority.as_ref(), send).await?;
    let (rfb_lifetime, lifetime) = watch::channel(());
    let rfb_access = PreviewRfbAccess {
        focus: None,
        host: docker.host.clone(),
        id: id.to_owned(),
        authority,
        lifetime,
    };
    Ok(IsolatedPreviewBrowser {
        rfb_lifetime,
        rfb_access,
        control,
        initial_page,
        container,
    })
}

async fn verify_isolation(
    docker: &PreviewBrowserLauncher,
    launch: &IsolatedLaunch,
    id: &str,
    name: &str,
    attempt: &str,
    running: bool,
) -> Result<()> {
    let output = docker
        .run(
            [
                "inspect",
                "--type",
                "container",
                "--format",
                INSPECT_ISOLATED,
                id,
            ]
            .map(str::to_owned)
            .into(),
            15_000,
        )
        .await?;
    let actual: IsolatedInspect = serde_json::from_str(&output)
        .map_err(|_| error("Invalid managed preview container inspection"))?;
    if actual.container.id != id
        || !actual.container.matches_attempt(name, attempt)
        || actual.container.running != running
        || !actual.matches_launch(launch)
    {
        return Err(error(
            "Docker managed preview isolation did not match its launch",
        ));
    }
    Ok(())
}

#[derive(Deserialize)]
struct IsolatedInspect {
    #[serde(flatten)]
    container: ContainerInspect,
    config: IsolatedConfig,
    host: IsolatedHostConfig,
    mounts: Vec<IsolatedMount>,
    networks: Option<HashMap<String, Value>>,
}

impl IsolatedInspect {
    fn matches_launch(&self, launch: &IsolatedLaunch) -> bool {
        let [mount] = self.mounts.as_slice() else {
            return false;
        };
        self.config.image == launch.image
            && self.config.user == UID
            && !self.config.tty
            && self.config.open_stdin
            && self.config.entrypoint == [ENTRYPOINT]
            && self.config.cmd == launch.command
            && self.host.network_mode == "none"
            && self.host.ipc_mode == "private"
            && self.host.pid_mode.is_empty()
            && self.host.readonly_rootfs
            && !self.host.privileged
            && self.host.cap_add.as_ref().is_none_or(Vec::is_empty)
            && self.host.cap_drop == ["ALL"]
            && self.host.security_opt == ["no-new-privileges"]
            && !self.host.publish_all_ports
            && self
                .host
                .port_bindings
                .as_ref()
                .is_none_or(HashMap::is_empty)
            && self
                .container
                .ports
                .as_ref()
                .is_none_or(|ports| ports.values().all(Option::is_none))
            && self
                .networks
                .as_ref()
                .is_none_or(|networks| networks.keys().all(|network| network == "none"))
            && self.host.tmpfs.len() == 1
            && self
                .host
                .tmpfs
                .get("/tmp")
                .is_some_and(|options| options == TMPFS)
            && self.host.devices.as_ref().is_none_or(Vec::is_empty)
            && self.host.device_requests.as_ref().is_none_or(Vec::is_empty)
            && mount.kind == "bind"
            && mount.source == launch.source
            && mount.destination == SOURCE_TARGET
            && mount.propagation == "rprivate"
            && !mount.rw
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct IsolatedConfig {
    image: String,
    user: String,
    tty: bool,
    open_stdin: bool,
    entrypoint: Vec<String>,
    cmd: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct IsolatedHostConfig {
    network_mode: String,
    ipc_mode: String,
    pid_mode: String,
    readonly_rootfs: bool,
    privileged: bool,
    cap_add: Option<Vec<String>>,
    cap_drop: Vec<String>,
    security_opt: Vec<String>,
    publish_all_ports: bool,
    port_bindings: Option<HashMap<String, Value>>,
    tmpfs: HashMap<String, String>,
    devices: Option<Vec<Value>>,
    device_requests: Option<Vec<Value>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct IsolatedMount {
    #[serde(rename = "Type")]
    kind: String,
    source: String,
    destination: String,
    propagation: String,
    #[serde(rename = "RW")]
    rw: bool,
}

#[cfg(test)]
mod tests {
    use super::super::PreviewDockerHost;
    use super::*;
    use serde_json::json;
    use std::{
        future::pending,
        sync::{
            Mutex,
            atomic::{AtomicUsize, Ordering},
        },
        time::Duration,
    };
    use tokio::{sync::Notify, time::timeout};

    const ID: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const OTHER_ID: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    struct Authority(AtomicUsize);

    impl PreviewBrowserAuthority for Authority {
        fn authorize_start(&self) -> BoxFuture<'_, Result<()>> {
            Box::pin(async {
                self.0
                    .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |remaining| {
                        remaining.checked_sub(1)
                    })
                    .map(|_| ())
                    .map_err(|_| error("Preview authority revoked"))
            })
        }
    }

    #[derive(Default)]
    struct Engine {
        report: Mutex<Value>,
        removed: Mutex<Vec<String>>,
        cleanup: Arc<Notify>,
        pause_first_remove: Mutex<Option<oneshot::Sender<()>>>,
        attached: AtomicUsize,
        probing: Arc<Notify>,
        pending_create: Mutex<Option<(oneshot::Sender<()>, oneshot::Receiver<()>)>>,
        block_probe: bool,
        fail_navigation: bool,
        wrong_label: bool,
        wrong_id: bool,
        publish_port: bool,
        connect_network_after_start: bool,
    }

    impl PreviewDockerHost for Engine {
        fn run_docker(&self, args: Vec<String>, _: u64) -> BoxFuture<'static, Result<String>> {
            assert_eq!(args[0..2], ["--host", "unix:///run/docker.sock"]);
            let response = match args[2].as_str() {
                "create" => {
                    let value = |flag| &args[args.iter().position(|arg| arg == flag).unwrap() + 1];
                    let name = value("--name");
                    let attempt = name.strip_prefix("jait-preview-browser-").unwrap();
                    assert!(args.contains(&format!("dev.jait.preview-attempt={attempt}")));
                    assert!(args.contains(&"--network=none".into()));
                    assert!(args.contains(&"--read-only".into()));
                    assert!(!args.iter().any(|arg| arg.starts_with("--publish")));
                    let mount = value("--mount").strip_prefix("type=bind,source=").unwrap();
                    let (source, target) = mount.split_once(",target=").unwrap();
                    assert_eq!(target, format!("{SOURCE_TARGET},readonly"));
                    let start = args.iter().position(|arg| arg == "--entrypoint").unwrap();
                    *self.report.lock().unwrap() = json!({
                        "id": ID, "name": format!("/{name}"),
                        "attempt": if self.wrong_label { "another-attempt" } else { attempt },
                        "running": false, "ports": null, "networks": {},
                        "config": {"Image": args[start + 2], "User": value("--user"), "Tty": false,
                            "OpenStdin": true, "Entrypoint": [args[start + 1]], "Cmd": args[start + 3..]},
                        "host": {"NetworkMode": "none", "IpcMode": "private", "PidMode": "",
                            "ReadonlyRootfs": true, "Privileged": false, "CapDrop": ["ALL"],
                            "SecurityOpt": ["no-new-privileges"], "PublishAllPorts": self.publish_port,
                            "Tmpfs": {"/tmp": TMPFS}},
                        "mounts": [{"Type": "bind", "Source": source, "Destination": SOURCE_TARGET,
                            "Propagation": "rprivate", "RW": false}],
                    });
                    if let Some((created, release)) = self.pending_create.lock().unwrap().take() {
                        created.send(()).unwrap();
                        return Box::pin(async move {
                            release.await.unwrap();
                            Err(error("Docker create reply lost"))
                        });
                    }
                    if self.wrong_id { OTHER_ID } else { ID }.into()
                }
                "inspect" => self.report.lock().unwrap().to_string(),
                "rm" => {
                    assert_eq!(args[3..], ["-f", ID]);
                    if let Some(started) = self.pause_first_remove.lock().unwrap().take() {
                        started.send(()).unwrap();
                        return Box::pin(pending());
                    }
                    self.removed.lock().unwrap().push(args[4].clone());
                    self.cleanup.notify_one();
                    ID.into()
                }
                command => panic!("Unexpected Docker command {command}"),
            };
            Box::pin(async move { Ok(response) })
        }

        fn start_preview_attached(&self, id: &str) -> Result<Box<dyn PreviewPipeControl>> {
            assert_eq!(id, ID);
            self.attached.fetch_add(1, Ordering::SeqCst);
            let mut report = self.report.lock().unwrap();
            report["running"] = json!(true);
            if self.connect_network_after_start {
                report["networks"] = json!({"bridge": {}});
            }
            Ok(Box::new(Probe(
                self.probing.clone(),
                self.block_probe,
                self.fail_navigation,
            )))
        }

        fn supervise_preview(&self, task: BoxFuture<'static, Result<()>>) {
            tokio::spawn(async move { task.await.unwrap() });
        }
    }

    struct Probe(Arc<Notify>, bool, bool);

    impl PreviewPipeControl for Probe {
        fn probe(&mut self) -> BoxFuture<'_, Result<()>> {
            Box::pin(async {
                self.0.notify_one();
                if self.1 {
                    pending().await
                }
                Ok(())
            })
        }

        fn navigate<'a>(&'a mut self, url: &'a Url) -> BoxFuture<'a, Result<()>> {
            Box::pin(async move {
                assert_eq!(url.as_str(), "http://[::1]:8000/home");
                if self.2 {
                    return Err(error("Startup navigation failed"));
                }
                Ok(())
            })
        }

        fn page_metrics(&mut self) -> BoxFuture<'_, Result<Option<PreviewPageMetrics>>> {
            Box::pin(async { Ok(None) })
        }
    }

    fn fixture(engine: Engine) -> (Arc<Engine>, PreviewBrowserLauncher, IsolatedLaunch) {
        let engine = Arc::new(engine);
        let launcher =
            PreviewBrowserLauncher::new(engine.clone(), Path::new("/run/docker.sock")).unwrap();
        let launch = IsolatedLaunch {
            source: "/state/relay/origin.sock".into(),
            image: SandboxKind::Browser.image(),
            origin: Url::parse("http://[::1]:8000/home").unwrap(),
            command: [
                "-c".into(),
                SCRIPT.into(),
                "managed-preview".into(),
                "::1".into(),
                "8000".into(),
            ],
        };
        (engine, launcher, launch)
    }

    impl IsolatedPreviewBrowser {
        pub(crate) async fn for_viewer_test() -> Self {
            let (_, launcher, launch) = fixture(Engine::default());
            launcher
                .launch_isolated(Arc::new(Authority(AtomicUsize::new(usize::MAX))), launch)
                .await
                .unwrap()
        }
    }

    async fn assert_removed(engine: &Engine) {
        timeout(Duration::from_secs(2), engine.cleanup.notified())
            .await
            .unwrap();
        assert_eq!(*engine.removed.lock().unwrap(), [ID]);
    }

    #[tokio::test]
    async fn releases_the_verified_lease_by_exact_id() {
        let (engine, launcher, launch) = fixture(Engine::default());
        let lease = launcher
            .launch_isolated(Arc::new(Authority(AtomicUsize::new(4))), launch)
            .await
            .unwrap();
        assert_eq!(engine.attached.load(Ordering::SeqCst), 1);
        assert!(engine.removed.lock().unwrap().is_empty());
        lease.stop().await.unwrap();
        assert_removed(&engine).await;
    }

    #[tokio::test]
    async fn cancelled_stop_revokes_viewer_and_finishes_owned_removal() {
        let (started, removing) = oneshot::channel();
        let (engine, launcher, launch) = fixture(Engine {
            pause_first_remove: Mutex::new(Some(started)),
            ..Engine::default()
        });
        let lease = launcher
            .launch_isolated(Arc::new(Authority(AtomicUsize::new(4))), launch)
            .await
            .unwrap();
        let viewer = lease.rfb_access();
        assert!(viewer.is_open());

        let mut stop = Box::pin(lease.stop());
        tokio::select! {
            result = &mut stop => panic!("removal finished before cancellation: {result:?}"),
            result = timeout(Duration::from_secs(2), removing) => result.unwrap().unwrap(),
        }
        assert!(!viewer.is_open());
        assert!(engine.removed.lock().unwrap().is_empty());
        drop(stop);
        assert_removed(&engine).await;
    }

    #[tokio::test]
    async fn rejects_prestart_isolation_and_cleans_up_only_owned_attempts() {
        for (engine, owns_attempt) in [
            (
                Engine {
                    publish_port: true,
                    ..Engine::default()
                },
                true,
            ),
            (
                Engine {
                    wrong_id: true,
                    ..Engine::default()
                },
                true,
            ),
            (
                Engine {
                    wrong_label: true,
                    ..Engine::default()
                },
                false,
            ),
        ] {
            let (engine, launcher, launch) = fixture(engine);
            assert!(
                launcher
                    .launch_isolated(Arc::new(Authority(AtomicUsize::new(4))), launch)
                    .await
                    .is_err()
            );
            assert_eq!(engine.attached.load(Ordering::SeqCst), 0);
            if owns_attempt {
                assert_removed(&engine).await;
            } else {
                assert!(engine.removed.lock().unwrap().is_empty());
            }
        }
    }

    #[tokio::test]
    async fn rejects_isolation_drift_and_revoked_authority() {
        for (checks, drift, attaches) in [(1, false, 0), (2, false, 1), (3, false, 1), (4, true, 1)]
        {
            let (engine, launcher, launch) = fixture(Engine {
                connect_network_after_start: drift,
                ..Engine::default()
            });
            assert!(
                launcher
                    .launch_isolated(Arc::new(Authority(AtomicUsize::new(checks))), launch)
                    .await
                    .is_err()
            );
            assert_eq!(engine.attached.load(Ordering::SeqCst), attaches);
            assert_removed(&engine).await;
        }
    }

    #[tokio::test]
    async fn cancelled_start_reconciles_an_unacknowledged_create() {
        let (created, daemon_created) = oneshot::channel();
        let (release, create_reply) = oneshot::channel();
        let (engine, launcher, launch) = fixture(Engine {
            pending_create: Mutex::new(Some((created, create_reply))),
            ..Engine::default()
        });
        let mut start = Box::pin(launcher.launch_isolated(
            Arc::new(Authority(AtomicUsize::new(4))),
            launch,
        ));
        tokio::select! {
            _ = &mut start => panic!("start completed before the create reply"),
            ready = timeout(Duration::from_secs(2), daemon_created) => ready.unwrap().unwrap(),
        }
        drop(start);
        assert!(engine.removed.lock().unwrap().is_empty());
        release.send(()).unwrap();
        assert_removed(&engine).await;
        assert_eq!(engine.attached.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn failed_navigation_releases_the_container_before_exposing_a_lease() {
        let (engine, launcher, launch) = fixture(Engine {
            fail_navigation: true,
            ..Engine::default()
        });
        assert!(
            launcher
                .launch_isolated(Arc::new(Authority(AtomicUsize::new(4))), launch)
                .await
                .is_err()
        );
        assert_removed(&engine).await;
    }

    #[tokio::test]
    async fn cancels_an_attached_start_and_releases_the_container() {
        let (engine, launcher, launch) = fixture(Engine {
            block_probe: true,
            ..Engine::default()
        });
        let start = tokio::spawn(async move {
            launcher
                .launch_isolated(Arc::new(Authority(AtomicUsize::new(4))), launch)
                .await
        });
        timeout(Duration::from_secs(2), engine.probing.notified())
            .await
            .unwrap();
        start.abort();
        assert!(matches!(start.await, Err(error) if error.is_cancelled()));
        assert_removed(&engine).await;
    }
}
