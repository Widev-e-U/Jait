//! Production runtime mount for local preview process management and native browser sessions.
//! Connects `routes/preview.rs`, `routes/browser_devtools.rs`, and `routes/preview_proxy.rs` to
//! `LocalPreviewScope`, `LocalPreviewRunner`, `PreviewHost`, `PreviewPortRegistry`, and
//! owner-scoped `preview.session`, `browser.session`, and `browser.intervention` WS events.
#[cfg(not(unix))]
use crate::routes::browser_devtools::{DevToolsActiveQuery, DevToolsConnection};
use crate::routes::{
    auth::AuthState, browser_devtools::DevToolsHost, preview::PreviewRoutes,
    preview_proxy::PreviewPortRegistry,
};
use crate::security::consent_manager::ConsentManager;
use std::sync::{Arc, Mutex};

#[cfg(not(unix))]
struct EmptyDevToolsHost;
#[cfg(not(unix))]
impl DevToolsHost for EmptyDevToolsHost {
    fn connection(&self, _session_id: &str) -> Option<DevToolsConnection> {
        None
    }
    fn is_active(&self, _query: &DevToolsActiveQuery<'_>) -> bool {
        false
    }
}

#[cfg(not(unix))]
pub fn preview_routes(
    auth: AuthState,
    _consent: ConsentManager,
    _preview_ports: PreviewPortRegistry,
    _ws_hub: Arc<Mutex<Option<Arc<crate::ws::WsHub>>>>,
) -> PreviewRoutes {
    PreviewRoutes::new(auth)
}

#[cfg(not(unix))]
pub fn preview_routes_with_host(
    auth: AuthState,
    _consent: ConsentManager,
    _preview_ports: PreviewPortRegistry,
    _live_view_ports: PreviewPortRegistry,
    _ws_hub: Arc<Mutex<Option<Arc<crate::ws::WsHub>>>>,
) -> (PreviewRoutes, Arc<dyn DevToolsHost>) {
    (PreviewRoutes::new(auth), Arc::new(EmptyDevToolsHost))
}

#[cfg(unix)]
pub fn preview_routes(
    auth: AuthState,
    consent: ConsentManager,
    preview_ports: PreviewPortRegistry,
    ws_hub: Arc<Mutex<Option<Arc<crate::ws::WsHub>>>>,
) -> PreviewRoutes {
    unix_impl::preview_routes_with_host(
        auth,
        consent,
        preview_ports,
        PreviewPortRegistry::default(),
        ws_hub,
        None,
    )
    .0
}

#[cfg(unix)]
pub fn preview_routes_with_host(
    auth: AuthState,
    consent: ConsentManager,
    preview_ports: PreviewPortRegistry,
    live_view_ports: PreviewPortRegistry,
    ws_hub: Arc<Mutex<Option<Arc<crate::ws::WsHub>>>>,
) -> (PreviewRoutes, Arc<dyn DevToolsHost>) {
    let (routes, devtools, _) = unix_impl::preview_routes_with_host(
        auth,
        consent,
        preview_ports,
        live_view_ports,
        ws_hub,
        None,
    );
    (routes, devtools)
}

#[cfg(unix)]
pub(super) use unix_impl::{
    ManagedPreviewConfig, PreviewRuntime, preview_routes_with_host as mount_preview,
};

#[cfg(unix)]
mod unix_impl {
    use super::super::browser_tools::PageAction;
    #[cfg(target_os = "linux")]
    use super::super::browser_tools::{PendingScreenshot, RecordedFrame};
    use super::super::{
        blocking::BlockingLane,
        preview_authority::{LocalPreviewScope, LocalPreviewSessionAuthority},
        preview_docker::LocalPreviewDockerHost,
        preview_managed::{ManagedPageChange, ManagedPreviewLease, ManagedPreviewMetrics},
        preview_origin_relay::{PreviewOriginRelay, loopback_destinations, public_browser_url},
    };
    use crate::tools::browser_handoff::{
        self as handoff, BrowserPreview, HandoffContext, PendingHandoff, ReturnedControl,
    };
    use crate::{
        execution::process_runner::{ProcessCancellation, ProcessPool},
        routes::{
            auth::AuthState,
            browser_devtools::{
                DevToolsActiveQuery, DevToolsConnection, DevToolsHost, valid_endpoint,
                valid_target_id,
            },
            preview::{
                HistoryDirection, PreviewCall, PreviewFailure, PreviewOperation, PreviewPort,
                PreviewReply, PreviewRoutes,
            },
            preview_proxy::{ManagedLiveViewRegistration, PreviewPortRegistry},
        },
        security::{
            consent_manager::ConsentManager,
            sandbox_manager::{
                IsolatedPreviewBrowser, PreviewBrowserAuthority, PreviewBrowserLauncher,
                PreviewDockerHost, PreviewInteraction, PreviewPageMetrics, PreviewRfbAccess,
            },
        },
        services::{
            preview::{OwnedPreview, PreviewGeneration, PreviewLogStream, PreviewStatus},
            preview_host::{LocalStart, PreviewHost, ReadyPreviewOrigin},
            preview_process::LocalPreviewRunner,
        },
        ws::WsHub,
    };
    use futures_util::StreamExt;
    use regex::Regex;
    use serde_json::{Value, json};
    use std::{
        collections::HashMap,
        net::IpAddr,
        num::NonZeroU16,
        path::{Path, PathBuf},
        sync::{Arc, Mutex, OnceLock, Weak},
        time::Duration,
    };
    use tokio::{
        sync::{Mutex as AsyncMutex, RwLock, watch},
        time::{Instant, MissedTickBehavior, interval_at},
    };

    #[cfg(test)]
    mod public_tests {
        include!("preview_mount/public_tests.rs");
    }

    const MAX_SESSIONS_PER_OWNER: usize = 4;
    const MAX_CONCURRENT_PROCESSES: u16 = 8;
    const MAX_PAGE_BYTES: usize = 512 * 1024;
    /// Valid 1x1 transparent PNG (67 bytes), base64-encoded, for headless fallback captures.

    #[derive(Clone)]
    struct StartParams {
        project_root: Option<String>,
        target: Option<String>,
        command: Option<String>,
        port: Option<u16>,
        framework_hint: Option<String>,
        shared_with_agent: bool,
    }

    struct SessionMeta {
        created_at: String,
        updated_at: String,
        project_root: String,
        target: Option<String>,
        command: Option<String>,
        port: Option<u16>,
        url: Option<String>,
        registered_port: Option<u16>,
        // Public sessions have no project process to restart. Opening a URL
        // again must pass through individual navigation review.
        last_start: Option<StartParams>,
        sharing_revoked: ProcessCancellation,
        control_revision: u64,
        managed_viewer: Option<ManagedViewer>,
    }

    impl Drop for SessionMeta {
        fn drop(&mut self) {
            self.sharing_revoked.cancel();
        }
    }

    struct SampledPage {
        page: PreviewPageMetrics,
        sampled_at: String,
    }

    fn managed_target(
        target: &str,
        origin: &ReadyPreviewOrigin,
    ) -> Result<url::Url, PreviewFailure> {
        let url = url::Url::parse(target)
            .ok()
            .filter(|url| {
                matches!(url.scheme(), "http" | "https")
                    && url.username().is_empty()
                    && url.password().is_none()
                    && !target.chars().any(char::is_control)
            })
            .ok_or_else(|| {
                PreviewFailure::NavigateMessage(
                    "Enter an HTTP or HTTPS URL without credentials.".into(),
                )
            })?;
        if origin.peer().is_none() && public_browser_url(target).is_none() {
            return Err(PreviewFailure::InvalidDestination);
        }
        if url.origin() != origin.url().origin() {
            return Err(PreviewFailure::NavigateMessage(
                "This browser is limited to the approved origin. Request a separate navigation to change sites.".into(),
            ));
        }
        Ok(url)
    }

    enum ManagedPageRequest<'a> {
        Navigate(&'a str),
        History(HistoryDirection),
        Reload,
    }

    enum ManagedViewer {
        Starting(ProcessCancellation),
        Ready {
            lease: Box<ManagedPreviewLease>,
            handle: u64,
            started_at: String,
            metrics: Option<SampledPage>,
        },
        Failed,
    }

    const VIEWER_START_ERROR: &str = "Unable to start the managed preview browser";
    const VIEWER_CLOSED: &str = "Managed preview browser closed";

    pub(crate) struct StandaloneBrowserRequest {
        pub(crate) owner: String,
        pub(crate) session: String,
        pub(crate) browser_id: String,
        pub(crate) url: String,
    }

    struct StandaloneInspection {
        selector: Option<String>,
        reply: tokio::sync::oneshot::Sender<Option<Value>>,
    }

    /// A trusted launcher's single-use result. Dropping `stop` must close the
    /// private transports and terminate this browser, including active viewers.
    pub(crate) struct StandaloneBrowserLease {
        pub(crate) request: StandaloneBrowserRequest,
        pub(crate) viewer: Option<PreviewRfbAccess>,
        pub(crate) lifetime: watch::Receiver<()>,
        pub(crate) stop: tokio::sync::oneshot::Sender<()>,
        inspections: Option<tokio::sync::mpsc::Sender<StandaloneInspection>>,
    }

    /// Navigate once through the supervised transport. The result contains the
    /// bounded snapshot of that browser's authorized main document. The
    /// producer enforces network policy on redirects and subresources and
    /// owns cleanup if its future is cancelled during startup.
    pub(crate) type StandaloneBrowserSource = Arc<
        dyn Fn(
                StandaloneBrowserRequest,
            ) -> futures_util::future::BoxFuture<
                'static,
                Result<(StandaloneBrowserLease, PageSnapshot), PreviewFailure>,
            > + Send
            + Sync,
    >;

    struct StandaloneBinding {
        started_at: String,
        viewer: Option<(ManagedLiveViewRegistration, PreviewRfbAccess)>,
        lifetime: watch::Receiver<()>,
        _stop: tokio::sync::oneshot::Sender<()>,
        inspections: Option<tokio::sync::mpsc::Sender<StandaloneInspection>>,
    }

    impl StandaloneBrowserLease {
        fn bind(
            self,
            record: &BrowserSessionRecord,
            requested_url: &str,
            ports: &PreviewPortRegistry,
        ) -> Option<StandaloneBinding> {
            if self.request.owner != record.owner_id
                || self.request.session != record.session_id
                || self.request.browser_id != record.browser_id
                || self.request.url != requested_url
                || self.lifetime.has_changed().is_err()
            {
                return None;
            }
            let viewer = self.viewer.filter(PreviewRfbAccess::is_open).map(|access| {
                (
                    ports.register_managed(self.request.owner, access.clone()),
                    access,
                )
            });
            Some(StandaloneBinding {
                started_at: record.updated_at.clone(),
                viewer,
                lifetime: self.lifetime,
                _stop: self.stop,
                inspections: self.inspections,
            })
        }
    }

    /// Per-launch authority for the production standalone producer. Every
    /// start and capture rechecks that the admitted chat is still an active
    /// owned local session.
    struct StandaloneAuthority {
        session: LocalPreviewSessionAuthority,
    }

    impl PreviewBrowserAuthority for StandaloneAuthority {
        fn authorize_start(
            &self,
        ) -> futures_util::future::BoxFuture<'_, Result<(), crate::tools::core_io::HostError>>
        {
            self.session.authorize_start()
        }

        fn authorize_capture(
            &self,
        ) -> futures_util::future::BoxFuture<'_, Result<(), crate::tools::core_io::HostError>>
        {
            let session = &self.session;
            Box::pin(async move {
                if session.capture_allowed().await {
                    Ok(())
                } else {
                    Err(crate::tools::core_io::HostError::Error(
                        "Preview capture is unavailable".into(),
                    ))
                }
            })
        }
    }

    /// Bounded snapshot of the isolated browser's landed document. Text and
    /// element bounds mirror the legacy fetch path; capture is refused when
    /// the session authority no longer allows it.
    async fn standalone_snapshot(
        browser: &mut IsolatedPreviewBrowser,
        url: &url::Url,
        authority: &dyn PreviewBrowserAuthority,
    ) -> Option<PageSnapshot> {
        let metrics = match browser.take_initial_page() {
            Some(metrics) => Some(metrics),
            None => match browser.page_metrics().await.ok().flatten() {
                Some(metrics) => Some(metrics),
                None => browser.navigate_page(url).await.ok().flatten(),
            },
        }?;
        let payload = if authority.authorize_capture().await.is_ok() {
            browser
                .inspect(&url.origin(), None, None)
                .await
                .ok()
                .flatten()
        } else {
            None
        };
        // Inspection may outlive the session's permission to capture content.
        let payload = if payload.is_some() && authority.authorize_capture().await.is_err() {
            None
        } else {
            payload
        };
        let page = payload.as_ref().and_then(|value| value.get("page"));
        let text = page
            .and_then(|page| page.get("text"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .chars()
            .take(4000)
            .collect::<String>();
        let title = page
            .and_then(|page| page.get("title"))
            .and_then(Value::as_str)
            .unwrap_or(&metrics.title)
            .to_owned();
        let elements: Vec<Value> = page
            .and_then(|page| page.get("elements"))
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter(|item| item.is_object())
                    .take(64)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        // A password field alone does not require transferring control.
        Some(PageSnapshot {
            url: metrics.url,
            status_code: 200,
            title,
            text,
            elements,
            intervention_reason: None,
        })
    }

    /// Production standalone browser source backed by the isolated preview
    /// browser: a network-none container whose only egress is the origin
    /// relay socket, bound to the admitted loopback destination. Only
    /// loopback HTTP URLs are launched; any other destination fails closed
    /// before a browser starts. The supervised task owns the relay, browser
    /// and lease lifetime, so caller cancellation, stop-sender loss, viewer
    /// exit or relay exit all terminate the browser and close the lease.
    fn standalone_producer(
        state_dir: PathBuf,
        launcher: PreviewBrowserLauncher,
        docker: Arc<LocalPreviewDockerHost>,
        auth: AuthState,
    ) -> StandaloneBrowserSource {
        Arc::new(move |request: StandaloneBrowserRequest| {
            let state_dir = state_dir.clone();
            let launcher = launcher.clone();
            let docker = docker.clone();
            let auth = auth.clone();
            Box::pin(async move {
                let url = url::Url::parse(&request.url).map_err(|_| PreviewFailure::Failed)?;
                if url.scheme() != "http" || !url.username().is_empty() || url.password().is_some()
                {
                    return Err(PreviewFailure::Failed);
                }
                let port = url
                    .port_or_known_default()
                    .filter(|port| *port != 0)
                    .ok_or(PreviewFailure::Failed)?;
                let destination = loopback_destinations(&url, port)
                    .map_err(|_| PreviewFailure::Failed)?
                    .into_iter()
                    .next()
                    .ok_or(PreviewFailure::Failed)?;
                let authority: Arc<dyn PreviewBrowserAuthority> = Arc::new(StandaloneAuthority {
                    session: LocalPreviewSessionAuthority::new(
                        auth.worker(),
                        request.owner.clone(),
                        request.session.clone(),
                    ),
                });
                let (lifetime_tx, lifetime_rx) = watch::channel(());
                let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
                let (inspections, mut requests) =
                    tokio::sync::mpsc::channel::<StandaloneInspection>(1);
                let (ready_tx, ready_rx) = tokio::sync::oneshot::channel::<
                    Result<(StandaloneBrowserLease, PageSnapshot), PreviewFailure>,
                >();
                docker.supervise_preview(Box::pin(async move {
                    let mut relay = match PreviewOriginRelay::start(
                        &state_dir,
                        &url,
                        port,
                        destination,
                        authority.clone(),
                    )
                    .await
                    {
                        Ok(relay) => relay,
                        Err(_) => {
                            let _ = ready_tx.send(Err(PreviewFailure::Failed));
                            drop(lifetime_tx);
                            return Ok(());
                        }
                    };
                    let mut browser =
                        match launcher.start_isolated(authority.clone(), relay.socket_path(), &url).await {
                            Ok(browser) => browser,
                            Err(_) => {
                                let _ = ready_tx.send(Err(PreviewFailure::Failed));
                                relay.stop().await;
                                drop(lifetime_tx);
                                return Ok(());
                            }
                        };
                    let viewer = browser.rfb_access();
                    let Some(page) = standalone_snapshot(&mut browser, &url, authority.as_ref()).await
                    else {
                        let _ = ready_tx.send(Err(PreviewFailure::Failed));
                        let _ = browser.stop().await;
                        relay.stop().await;
                        drop(lifetime_tx);
                        return Ok(());
                    };
                    let lease = StandaloneBrowserLease {
                        request,
                        viewer: Some(viewer.clone()),
                        lifetime: lifetime_rx,
                        stop: stop_tx,
                        inspections: Some(inspections),
                    };
                    if ready_tx.send(Ok((lease, page))).is_err() {
                        // The caller was cancelled during startup: the
                        // dropped receiver must not leave a live browser.
                        let _ = browser.stop().await;
                        relay.stop().await;
                        drop(lifetime_tx);
                        return Ok(());
                    }
                    let origin = url.origin();
                    tokio::select! {
                        biased;
                        _ = stop_rx => {},
                        _ = viewer.closed() => {},
                        _ = relay.closed() => {},
                        _ = async {
                            while let Some(StandaloneInspection { selector, mut reply }) = requests.recv().await {
                                tokio::select! {
                                    biased;
                                    _ = reply.closed() => {},
                                    result = browser.inspect(&origin, selector.as_deref(), None) => {
                                        let _ = reply.send(result.ok().flatten());
                                    },
                                }
                            }
                        } => {},
                    }
                    let _ = browser.stop().await;
                    relay.stop().await;
                    drop(lifetime_tx);
                    Ok(())
                }));
                ready_rx.await.map_err(|_| PreviewFailure::Failed)?
            })
        })
    }

    #[derive(Clone)]
    struct BrowserSessionRecord {
        owner_id: String,
        session_id: String,
        project_root: Option<String>,
        browser_id: String,
        revision: u64,
        control_revision: u64,
        shared_with_agent: bool,
        history: Vec<String>,
        history_index: usize,
        title: String,
        text: String,
        elements: Vec<Value>,
        status_code: u16,
        // Cloned page snapshots cannot keep the backend alive after replacement.
        backend: Option<Weak<StandaloneBinding>>,
        configured_debugger: Option<(String, String)>,
        intervention: Option<Value>,
        created_at: String,
        updated_at: String,
    }

    fn viewer_metadata(handle: u64, started_at: &str) -> Value {
        json!({
            "containerName": "live-view",
            "novncUrl": format!("/noVNC/vnc_lite.html?path=api/live-view/{handle}/websockify"),
            "novncPort": handle,
            "vncPort": Value::Null,
            "startedAt": started_at,
        })
    }

    impl BrowserSessionRecord {
        fn binding(&self) -> Option<Arc<StandaloneBinding>> {
            self.backend.as_ref()?.upgrade().filter(|binding| {
                binding.lifetime.has_changed().is_ok()
                    && binding
                        .viewer
                        .as_ref()
                        .is_none_or(|(_, access)| access.is_open())
            })
        }

        fn backend_stopped(&self) -> bool {
            self.backend.is_some() && self.binding().is_none()
        }

        fn debugger(&self) -> Option<(String, String)> {
            // A launched browser needs a private transport to expose DevTools.
            if self.backend.is_some() {
                return None;
            }
            self.configured_debugger.clone()
        }

        fn remote_browser(&self) -> Option<Value> {
            let binding = self.binding()?;
            let (registration, access) = binding.viewer.as_ref()?;
            if !access.is_open() {
                return None;
            }
            let handle = registration.handle;
            let mut remote = viewer_metadata(handle, &binding.started_at);
            remote["liveViewUrl"] = json!(format!("/api/live-view/{handle}/websockify"));
            remote["focusUrl"] = json!(format!("/api/live-view/{handle}/focus"));
            Some(remote)
        }

        fn current_url(&self) -> &str {
            self.history
                .get(self.history_index)
                .map(String::as_str)
                .unwrap_or("about:blank")
        }

        fn revision_str(&self) -> String {
            self.revision.to_string()
        }

        fn devtools_revision(&self) -> String {
            format!("{}:{}", self.revision, self.control_revision)
        }

        fn browser_json(&self) -> Value {
            let stopped = self.backend_stopped();
            let remote = self.remote_browser();
            json!({
                "id": self.browser_id,
                "sessionId": self.session_id,
                "url": self.current_url(),
                "title": self.title,
                "status": if stopped { "stopped" } else { "ready" },
                "statusCode": self.status_code,
                "revision": self.revision_str(),
                "canGoBack": self.history_index > 0,
                "canGoForward": self.history_index + 1 < self.history.len(),
                "devtoolsAvailable": self.debugger().is_some(),
                "remoteBrowser": remote,
                "updatedAt": self.updated_at,
            })
        }

        fn standalone_preview_json(&self) -> Value {
            let stopped = self.backend_stopped();
            let remote = self.remote_browser();
            let url = if self.backend.is_none() {
                Some(self.current_url())
            } else {
                remote
                    .as_ref()
                    .and_then(|viewer| viewer["novncUrl"].as_str())
            };
            json!({
                "id": self.session_id,
                "sessionId": self.session_id,
                "projectRoot": self.project_root,
                "mode": "local",
                "status": if stopped { "stopped" } else { "ready" },
                "target": Value::Null,
                "command": Value::Null,
                "port": Value::Null,
                "url": url,
                "title": self.title,
                "browserId": self.browser_id,
                "canGoBack": self.history_index > 0,
                "canGoForward": self.history_index + 1 < self.history.len(),
                "sharedWithAgent": self.shared_with_agent,
                "processId": Value::Null,
                "containerId": Value::Null,
                "logs": [],
                "browserEvents": [],
                "metrics": Value::Null,
                "remoteBrowser": remote,
                "lastError": Value::Null,
                "createdAt": self.created_at,
                "updatedAt": self.updated_at,
            })
        }
    }

    struct PreviewBrowserHost {
        browsers: Arc<Mutex<HashMap<String, BrowserSessionRecord>>>,
    }

    impl DevToolsHost for PreviewBrowserHost {
        fn connection(&self, session_id: &str) -> Option<DevToolsConnection> {
            let guard = self.browsers.lock().unwrap_or_else(|e| e.into_inner());
            let record = guard.get(session_id)?;
            let (endpoint, target_id) = record.debugger()?;
            Some(DevToolsConnection {
                browser_id: record.browser_id.clone(),
                revision: record.devtools_revision(),
                target_id,
                endpoint,
            })
        }

        fn is_active(&self, query: &DevToolsActiveQuery<'_>) -> bool {
            let guard = self.browsers.lock().unwrap_or_else(|e| e.into_inner());
            guard.get(query.session_id).is_some_and(|record| {
                record.debugger().is_some()
                    && !record.shared_with_agent
                    && record.browser_id == query.browser_id
                    && record.devtools_revision() == query.revision
            })
        }
    }

    #[cfg(test)]
    #[test]
    fn standalone_lease_cannot_use_configured_tcp_debugger() {
        let mut record = BrowserSessionRecord {
            owner_id: "owner".into(),
            session_id: "session".into(),
            browser_id: "browser".into(),
            project_root: None,
            revision: 1,
            control_revision: 0,
            shared_with_agent: false,
            history: vec!["https://example.test/".into()],
            history_index: 0,
            title: String::new(),
            text: String::new(),
            elements: Vec::new(),
            status_code: 200,
            backend: None,
            configured_debugger: Some(("http://127.0.0.1:49152".into(), "legacy-target".into())),
            intervention: None,
            created_at: String::new(),
            updated_at: String::new(),
        };
        assert_eq!(record.standalone_preview_json()["status"], "ready");
        assert_eq!(
            record.standalone_preview_json()["url"],
            record.current_url()
        );
        let (alive, lifetime) = watch::channel(());
        let make_lease = |owner: &str, session: &str, browser_id: &str| {
            let (stop, closed) = tokio::sync::oneshot::channel();
            (
                StandaloneBrowserLease {
                    request: StandaloneBrowserRequest {
                        owner: owner.into(),
                        session: session.into(),
                        browser_id: browser_id.into(),
                        url: "https://example.test/".into(),
                    },
                    viewer: None,
                    lifetime: lifetime.clone(),
                    stop,
                    inspections: None,
                },
                closed,
            )
        };
        let ports = PreviewPortRegistry::default();
        assert_eq!(record.browser_json()["devtoolsAvailable"], true);
        for (owner, session, browser_id) in [
            ("other", "session", "browser"),
            ("owner", "other", "browser"),
            ("owner", "session", "previous"),
        ] {
            let (lease, mut closed) = make_lease(owner, session, browser_id);
            assert!(lease.bind(&record, record.current_url(), &ports).is_none());
            assert_eq!(
                closed.try_recv(),
                Err(tokio::sync::oneshot::error::TryRecvError::Closed)
            );
        }
        let (lease, mut closed) = make_lease("owner", "session", "browser");
        let binding = Arc::new(lease.bind(&record, record.current_url(), &ports).unwrap());
        record.backend = Some(Arc::downgrade(&binding));
        assert_eq!(record.browser_json()["devtoolsAvailable"], false);
        let host = PreviewBrowserHost {
            browsers: Arc::new(Mutex::new(HashMap::from([(
                "session".into(),
                record.clone(),
            )]))),
        };
        let revision = record.devtools_revision();
        let query = DevToolsActiveQuery {
            session_id: "session",
            browser_id: &record.browser_id,
            revision: &revision,
        };
        assert!(host.connection("session").is_none());
        assert!(!host.is_active(&query));
        assert_eq!(record.standalone_preview_json()["status"], "ready");
        assert!(record.standalone_preview_json()["url"].is_null());
        assert_eq!(record.browser_json()["url"], record.current_url());
        drop(alive);
        let stopped = record.standalone_preview_json();
        assert_eq!(stopped["status"], "stopped");
        assert!(stopped["url"].is_null());
        assert!(stopped["remoteBrowser"].is_null());
        assert_eq!(stopped["browserId"], "browser");
        assert_eq!(record.browser_json()["status"], "stopped");
        assert!(!host.is_active(&query));
        assert!(host.connection("session").is_none());
        assert_eq!(record.browser_json()["devtoolsAvailable"], false);
        drop(binding);
        assert_eq!(record.standalone_preview_json()["status"], "stopped");
        assert_eq!(
            closed.try_recv(),
            Err(tokio::sync::oneshot::error::TryRecvError::Closed)
        );
    }

    #[test]
    fn validate_browser_url_blocks_link_local_literals_both_families() {
        // Cloud-metadata / link-local literals stay blocked in both
        // families; loopback preview targets remain allowed.
        for blocked in [
            "http://169.254.169.254/latest/meta-data/",
            "http://[fe80::1]/",
            // IPv4-mapped form of the same cloud-metadata address.
            "http://[::ffff:169.254.169.254]/",
            "http://0.0.0.0/",
            "http://[::]/",
        ] {
            assert!(validate_browser_url(blocked).is_err(), "{blocked}");
        }
        for allowed in [
            "http://127.0.0.1:5173/",
            "http://[::1]:5173/",
            "http://[::ffff:127.0.0.1]:5173/",
            "https://example.test/",
            "about:blank",
            // Private LAN targets stay allowed in both families (dev servers).
            "http://192.168.1.10:3000/",
            "http://[fd00::1]/",
        ] {
            assert!(validate_browser_url(allowed).is_ok(), "{allowed}");
        }
    }

    enum BrowserUpdate<'a> {
        Reopen {
            superseded: &'a ProcessCancellation,
            cancel: &'a ProcessCancellation,
            requested_url: &'a str,
            lease: Option<Box<StandaloneBrowserLease>>,
        },
        Revision(u64),
    }

    #[derive(PartialEq, Eq)]
    enum StartKind {
        Explicit,
        Restart,
    }

    type PreviewResult = Result<PreviewReply, PreviewFailure>;

    struct PendingRestart {
        result: watch::Receiver<Option<PreviewResult>>,
        cancel: ProcessCancellation,
    }

    impl Drop for PendingRestart {
        fn drop(&mut self) {
            self.cancel.cancel();
        }
    }

    struct OwnerPreviews {
        standalone: HashMap<String, Arc<StandaloneBinding>>,
        pending_restarts: HashMap<String, Weak<PendingRestart>>,
        pending_reopens: HashMap<String, Weak<ProcessCancellation>>,
        owner_id: String,
        host: PreviewHost,
        meta: HashMap<String, SessionMeta>,
        preview_ports: PreviewPortRegistry,
    }

    impl OwnerPreviews {
        fn new(
            owner_id: String,
            runner: Arc<LocalPreviewRunner>,
            preview_ports: PreviewPortRegistry,
        ) -> Result<Self, &'static str> {
            Ok(Self {
                owner_id: owner_id.clone(),
                host: PreviewHost::new(owner_id, MAX_SESSIONS_PER_OWNER, runner)?,
                meta: HashMap::new(),
                standalone: HashMap::new(),
                pending_restarts: HashMap::new(),
                pending_reopens: HashMap::new(),
                preview_ports,
            })
        }

        fn begin_reopen(&mut self, session_id: &str) -> Arc<ProcessCancellation> {
            // The request owns its cancellation signal, so abandoned fetches leave no live entry.
            self.pending_reopens
                .retain(|_, signal| signal.strong_count() > 0);
            let entry = self
                .pending_reopens
                .entry(session_id.to_owned())
                .or_default();
            if let Some(signal) = entry.upgrade() {
                return signal;
            }
            let signal = Arc::new(ProcessCancellation::default());
            *entry = Arc::downgrade(&signal);
            signal
        }

        fn cancel_restart(&mut self, session_id: &str) -> bool {
            let Some(restart) = self
                .pending_restarts
                .remove(session_id)
                .and_then(|entry| entry.upgrade())
            else {
                return false;
            };
            let result = restart.result.borrow();
            if result.is_some() {
                return false;
            }
            restart.cancel.cancel();
            true
        }

        fn cancel_reopen(&mut self, session_id: &str) -> bool {
            let Some(signal) = self
                .pending_reopens
                .remove(session_id)
                .and_then(|signal| signal.upgrade())
            else {
                return false;
            };
            signal.cancel();
            true
        }

        fn unregister_port(&mut self, session_id: &str) {
            if let Some(meta) = self.meta.get_mut(session_id)
                && let Some(port) = meta.registered_port.take()
            {
                self.preview_ports.unregister(&self.owner_id, port);
            }
        }

        fn remove_viewer(&mut self, session_id: &str) -> Option<ManagedPreviewLease> {
            match self.meta.get_mut(session_id)?.managed_viewer.take()? {
                ManagedViewer::Starting(cancel) => {
                    cancel.cancel();
                    None
                }
                ManagedViewer::Ready { lease, .. } => Some(*lease),
                ManagedViewer::Failed => None,
            }
        }

        fn sync_session(&mut self, session_id: &str) {
            let _ = self.host.collect_output(session_id);
            let exited = self.host.observe_exit(session_id);
            if exited {
                self.unregister_port(session_id);
                drop(self.remove_viewer(session_id));
                if let Some(meta) = self.meta.get_mut(session_id) {
                    meta.updated_at = now_iso();
                }
            } else if let Some((port, url, command)) = self.host.running_endpoint(session_id) {
                let url = url.to_owned();
                let command = command.to_owned();
                if let Some(meta) = self.meta.get_mut(session_id) {
                    if meta.registered_port != Some(port) {
                        if let Some(old) = meta.registered_port.take() {
                            self.preview_ports.unregister(&self.owner_id, old);
                        }
                        self.preview_ports.register(&self.owner_id, port);
                        meta.registered_port = Some(port);
                    }
                    meta.port = Some(port);
                    meta.url = Some(url);
                    meta.command = Some(command);
                    meta.updated_at = now_iso();
                }
            }
        }

        /// Manual sharing and handoff both rotate the same grant, including
        /// the network log. A repeated manual refusal also invalidates any
        /// outstanding request to return control, even without a state change.
        fn update_sharing(&mut self, session_id: &str, shared: bool, at: &str) -> bool {
            let changed = self
                .host
                .state(session_id)
                .is_some_and(|s| s.shared_with_agent != shared);
            if changed {
                self.host.set_shared(session_id, shared);
            }
            if let Some(meta) = self.meta.get_mut(session_id) {
                // Retrying Share(true) is not a private takeover. Repeated
                // refusals still invalidate any pending return of control.
                if changed || !shared {
                    meta.control_revision = meta.control_revision.wrapping_add(1);
                }
                if changed {
                    meta.sharing_revoked.cancel();
                    meta.sharing_revoked = ProcessCancellation::default();
                    if let Some(ManagedViewer::Ready { lease, .. }) = meta.managed_viewer.as_ref() {
                        lease
                            .metrics()
                            .set_network_grant(shared.then(|| meta.sharing_revoked.clone()));
                    }
                    if let Some(start) = &mut meta.last_start {
                        start.shared_with_agent = shared;
                    } else if !shared
                        && let Some(ManagedViewer::Starting(cancel)) = &meta.managed_viewer
                    {
                        cancel.cancel();
                    }
                    meta.updated_at = at.to_owned();
                }
            }
            changed
        }

        fn session_json(&self, session_id: &str, browser: Option<&BrowserSessionRecord>) -> Value {
            let Some(state) = self.host.state(session_id) else {
                return browser
                    .map(BrowserSessionRecord::standalone_preview_json)
                    .unwrap_or(Value::Null);
            };
            let meta = self.meta.get(session_id);
            let mut value = serialize_session(state, meta);
            // Public sessions have no project process, recovery URL or
            // debugger grant. Keep the same marker across control changes.
            if meta.is_some_and(|meta| meta.last_start.is_none()) {
                value["publicBrowser"] = json!(true);
            }
            if let Some(viewer) = meta.and_then(|m| m.managed_viewer.as_ref()) {
                match viewer {
                    ManagedViewer::Starting(_) if state.status == PreviewStatus::Ready => {
                        value["status"] = json!("starting");
                    }
                    ManagedViewer::Ready {
                        lease,
                        handle,
                        started_at,
                        metrics,
                    } if lease.is_open() => {
                        if meta.is_some_and(|meta| meta.last_start.is_none()) {
                            value["browserId"] = json!(format!("preview-{handle}"));
                        }
                        let remote = viewer_metadata(*handle, started_at);
                        value["url"] = remote["novncUrl"].clone();
                        value["remoteBrowser"] = remote;
                        if let Some(metrics) = metrics {
                            value["metrics"] = json!({
                                "url": metrics.page.url,
                                "title": metrics.page.title,
                                "sampledAt": metrics.sampled_at,
                            });
                        }
                    }
                    ManagedViewer::Ready { .. } => {
                        value["status"] = json!("error");
                        value["lastError"] = json!(VIEWER_CLOSED);
                    }
                    ManagedViewer::Failed | ManagedViewer::Starting(_) => {}
                }
                return value;
            }
            if let Some(browser) = browser {
                value["browserId"] = json!(browser.browser_id);
                value["url"] = json!(browser.current_url());
                value["title"] = json!(browser.title);
                value["canGoBack"] = json!(browser.history_index > 0);
                value["canGoForward"] = json!(browser.history_index + 1 < browser.history.len());
                if let Some(remote) = browser.remote_browser() {
                    value["url"] = remote["novncUrl"].clone();
                    value["remoteBrowser"] = remote;
                }
            }
            value
        }

        fn logs_json(&self, session_id: &str, since_id: i64) -> Value {
            let Some(state) = self.host.state(session_id) else {
                return json!([]);
            };
            let since = u64::try_from(since_id).unwrap_or(0);
            Value::Array(
                state
                    .logs
                    .since(since)
                    .into_iter()
                    .map(|entry| {
                        json!({
                            "id": entry.id,
                            "stream": stream_str(entry.stream),
                            "text": entry.text,
                            "timestamp": entry.timestamp,
                        })
                    })
                    .collect(),
            )
        }
    }

    impl Drop for OwnerPreviews {
        fn drop(&mut self) {
            for meta in self.meta.values_mut() {
                if let Some(ManagedViewer::Starting(cancel)) = &meta.managed_viewer {
                    cancel.cancel();
                }
                if let Some(port) = meta.registered_port.take() {
                    self.preview_ports.unregister(&self.owner_id, port);
                }
            }
        }
    }

    pub(crate) struct ManagedPreviewConfig {
        pub(in crate::runtime) state_dir: PathBuf,
        pub(in crate::runtime) docker: Option<(Arc<LocalPreviewDockerHost>, PreviewBrowserLauncher)>,
        #[cfg(target_os = "linux")]
        pub(in crate::runtime) native: Option<super::super::preview_native::NativePreviewHost>,
    }

    impl ManagedPreviewConfig {
        pub(crate) fn profile_launcher(
            &self,
        ) -> Option<Arc<dyn crate::routes::browser_profiles::ProfileBrowserLauncher>> {
            let (docker, launcher) = self.docker.as_ref()?;
            Some(Arc::new(super::super::preview_docker::DockerProfileLauncher::new(
                docker.clone(),
                launcher.clone(),
                std::env::var("JAIT_MAX_BROWSER_SANDBOXES").ok().as_deref(),
            )))
        }

        pub(crate) fn has_docker(&self) -> bool {
            self.docker.is_some()
        }

        pub(crate) fn new(
            state_dir: &Path,
            executable: &Path,
            socket: &Path,
        ) -> Result<Self, crate::tools::core_io::HostError> {
            let docker = Arc::new(LocalPreviewDockerHost::new(executable, state_dir, socket)?);
            let launcher = PreviewBrowserLauncher::new(docker.clone(), socket)?
                .with_public_engine(std::env::var_os("JAIT_RUST_PUBLIC_BROWSER").as_deref())?;
            Ok(Self {
                state_dir: state_dir.to_path_buf(),
                docker: Some((docker, launcher)),
                #[cfg(target_os = "linux")]
                native: None,
            })
        }

        pub(crate) fn with_bundled(
            configured: Option<Self>,
            #[cfg_attr(not(target_os = "linux"), allow(unused_variables))] state_dir: &Path,
        ) -> Option<Self> {
            #[cfg(target_os = "linux")]
            if std::env::var_os("JAIT_RUST_PUBLIC_BROWSER")
                .is_none_or(|engine| engine == "obscura")
                && let Some(native) =
                    super::super::preview_native::NativePreviewHost::discover(state_dir)
            {
                return Some(Self {
                    state_dir: state_dir.to_path_buf(),
                    docker: configured.and_then(|config| config.docker),
                    native: Some(native),
                });
            }
            configured
        }
    }

    pub(crate) struct PreviewRuntime {
        auth: AuthState,
        scope: LocalPreviewScope,
        runner: Arc<LocalPreviewRunner>,
        preview_ports: PreviewPortRegistry,
        live_view_ports: PreviewPortRegistry,
        ws_hub: Arc<Mutex<Option<Arc<WsHub>>>>,
        owners: AsyncMutex<HashMap<String, Arc<AsyncMutex<OwnerPreviews>>>>,
        managed: Option<ManagedPreviewConfig>,
        closed: ProcessCancellation,
        browser_admission: RwLock<()>,
        standalone_source: Option<StandaloneBrowserSource>,
        browsers: Arc<Mutex<HashMap<String, BrowserSessionRecord>>>,
    }

    impl handoff::PreviewPort for Weak<PreviewRuntime> {
        fn relinquish<'a>(
            &'a self,
            ctx: &'a HandoffContext<'a>,
        ) -> handoff::BoxFuture<'a, Option<BrowserPreview>> {
            Box::pin(async move { self.upgrade()?.handoff(ctx, None).await })
        }
        fn restore<'a>(
            &'a self,
            ctx: &'a HandoffContext<'a>,
            expected: &'a PendingHandoff,
        ) -> handoff::BoxFuture<'a, Option<ReturnedControl>> {
            Box::pin(async move {
                let browser = self.upgrade()?.handoff(ctx, Some(expected)).await?;
                Some(ReturnedControl {
                    session: Some(json!({
                        "id":ctx.session_id,"sessionId":ctx.session_id,"browserId":browser.browser_id,
                        "controller":"agent","secretSafe":false,"status":"ready"
                    })),
                })
            })
        }
    }

    pub(crate) struct PageSnapshot {
        pub(crate) url: String,
        pub(crate) status_code: u16,
        pub(crate) title: String,
        pub(crate) text: String,
        pub(crate) elements: Vec<Value>,
        pub(crate) intervention_reason: Option<String>,
    }

    fn confirmed_document_url(requested: &str, landed: &str) -> Result<String, PreviewFailure> {
        if landed.encode_utf16().count() > 4096 || landed.chars().any(char::is_control) {
            return Err(PreviewFailure::InvalidDestination);
        }
        let url = validate_browser_url(landed).map_err(|_| PreviewFailure::InvalidDestination)?;
        let parse =
            |s: &str| reqwest::Url::parse(s).map_err(|_| PreviewFailure::InvalidDestination);
        if parse(&url)?.origin() != parse(requested)?.origin() {
            return Err(PreviewFailure::InvalidDestination);
        }
        Ok(url)
    }

    fn http_client() -> &'static reqwest::Client {
        static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
        CLIENT.get_or_init(|| {
            reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .no_proxy()
                .connect_timeout(Duration::from_secs(3))
                .timeout(Duration::from_secs(8))
                .build()
                .expect("preview browser client")
        })
    }

    fn validate_browser_url(raw: &str) -> Result<String, String> {
        let trimmed = crate::text::js_trim(raw);
        if trimmed == "about:blank" {
            return Ok(trimmed.to_owned());
        }
        let parsed = reqwest::Url::parse(trimmed).map_err(|_| "Invalid URL.".to_owned())?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err("Only http and https URLs are allowed.".into());
        }
        if !parsed.username().is_empty() || parsed.password().is_some() {
            return Err("Credentials in browser URLs are not allowed.".into());
        }
        let Some(host) = parsed.host_str() else {
            return Err("URL host is required.".into());
        };
        let normalized_host = host.trim_start_matches('[').trim_end_matches(']');
        if let Ok(ip) = normalized_host.parse::<IpAddr>() {
            let blocked = match ip {
                IpAddr::V4(v4) => v4.is_unspecified() || v4.is_link_local(),
                // Mirror the v4 link-local block for fe80::/10 (incl. the
                // IPv6 cloud-metadata address); loopback stays allowed for
                // local preview targets.
                IpAddr::V6(v6) => {
                    v6.is_unspecified()
                        || v6.is_unicast_link_local()
                        // IPv4-mapped literals (::ffff:a.b.c.d) must obey
                        // the v4 block: a mapped link-local/metadata
                        // address is still that address once routed.
                        || {
                            let s = v6.segments();
                            s[0..5] == [0, 0, 0, 0, 0]
                                && s[5] == 0xffff
                                && {
                                    let v4 = std::net::Ipv4Addr::new(
                                        (s[6] >> 8) as u8,
                                        s[6] as u8,
                                        (s[7] >> 8) as u8,
                                        s[7] as u8,
                                    );
                                    v4.is_unspecified() || v4.is_link_local()
                                }
                        }
                }
            };
            if blocked {
                return Err("Blocked destination address.".into());
            }
        }
        Ok(parsed.to_string())
    }

    async fn fetch_page(url: &str) -> Result<PageSnapshot, String> {
        if url == "about:blank" {
            return Ok(PageSnapshot {
                url: url.to_owned(),
                status_code: 200,
                title: String::new(),
                text: String::new(),
                elements: Vec::new(),
                intervention_reason: None,
            });
        }
        let response = http_client()
            .get(url)
            .send()
            .await
            .map_err(|_| "Could not reach destination URL.".to_owned())?;
        let status_code = response.status().as_u16();
        let mut bytes = Vec::new();
        let mut stream = response.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|_| "Failed reading destination response.".to_owned())?;
            let remaining = MAX_PAGE_BYTES.saturating_sub(bytes.len());
            if remaining == 0 {
                break;
            }
            bytes.extend_from_slice(&chunk[..chunk.len().min(remaining)]);
        }
        Ok(html_snapshot(
            url,
            status_code,
            &String::from_utf8_lossy(&bytes),
        ))
    }

    fn html_snapshot(url: &str, status_code: u16, html: &str) -> PageSnapshot {
        let title_re = Regex::new(r"(?is)<title[^>]*>(.*?)</title>").expect("title regex");
        let title = title_re
            .captures(html)
            .and_then(|c| c.get(1))
            .map(|m| {
                m.as_str()
                    .split(crate::text::js_whitespace)
                    .filter(|part| !part.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .unwrap_or_default();
        let tag_re = Regex::new(r"(?is)<[^>]+>").expect("tag regex");
        let text = tag_re
            .replace_all(html, " ")
            .split(crate::text::js_whitespace)
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(4000)
            .collect::<String>();
        let elem_re = Regex::new(
            r#"(?is)<(a|button|input|form|h1|h2)\b([^>]*)>(.*?)</(?:a|button|form|h1|h2)>|<(input)\b([^>]*)>"#,
        )
        .expect("elem regex");
        let id_re = Regex::new(r#"(?i)\bid\s*=\s*["']([^"']+)["']"#).expect("id regex");
        let href_re = Regex::new(r#"(?i)\bhref\s*=\s*["']([^"']+)["']"#).expect("href regex");
        let type_re = Regex::new(r#"(?i)\btype\s*=\s*["']([^"']+)["']"#).expect("type regex");
        let mut elements = Vec::new();
        for cap in elem_re.captures_iter(html).take(64) {
            let tag = cap
                .get(1)
                .or_else(|| cap.get(4))
                .map(|m| m.as_str().to_ascii_lowercase())
                .unwrap_or_default();
            let attrs = cap
                .get(2)
                .or_else(|| cap.get(5))
                .map(|m| m.as_str())
                .unwrap_or("");
            let inner = cap
                .get(3)
                .map(|m| {
                    tag_re
                        .replace_all(m.as_str(), " ")
                        .split(crate::text::js_whitespace)
                        .filter(|part| !part.is_empty())
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .unwrap_or_default();
            let id = id_re
                .captures(attrs)
                .and_then(|c| c.get(1))
                .map(|m| m.as_str().to_owned());
            let href = href_re
                .captures(attrs)
                .and_then(|c| c.get(1))
                .map(|m| m.as_str().to_owned());
            let input_type = type_re
                .captures(attrs)
                .and_then(|c| c.get(1))
                .map(|m| m.as_str().to_ascii_lowercase());
            elements.push(json!({
                "tag": tag,
                "id": id,
                "href": href,
                "type": input_type,
                "text": inner,
            }));
        }
        let intervention_reason = if matches!(status_code, 401 | 403 | 407) {
            Some("authentication_required".to_owned())
        } else if html.contains("data-jait-intervention") {
            Some("user_handoff_required".to_owned())
        } else {
            None
        };
        PageSnapshot {
            url: url.to_owned(),
            status_code,
            title,
            text,
            elements,
            intervention_reason,
        }
    }

    #[test]
    fn password_entry_alone_does_not_trigger_a_handoff() {
        let snapshot = |status, html| html_snapshot("https://example.test/", status, html);
        let field = r#"<input type="password" value="fixture-secret">"#;
        let page = snapshot(200, field);
        assert!(page.intervention_reason.is_none());
        assert_eq!(page.elements[0]["type"], "password");
        assert!(!page.text.contains("fixture-secret"));
        assert!(!json!(page.elements).to_string().contains("fixture-secret"));
        for status in [401, 403, 407] {
            assert_eq!(
                snapshot(status, field).intervention_reason.as_deref(),
                Some("authentication_required")
            );
        }
        assert_eq!(
            snapshot(200, "<div data-jait-intervention></div>")
                .intervention_reason
                .as_deref(),
            Some("user_handoff_required")
        );
    }

    fn is_loopback_cdp_endpoint(endpoint: &str) -> bool {
        let Ok(parsed) = reqwest::Url::parse(endpoint) else {
            return false;
        };
        // Compare parsed host values, independent of IPv6 bracket formatting.
        match parsed.host() {
            Some(url::Host::Ipv4(ip)) => ip == std::net::Ipv4Addr::LOCALHOST,
            Some(url::Host::Ipv6(ip)) => ip == std::net::Ipv6Addr::LOCALHOST,
            Some(url::Host::Domain("localhost")) => true,
            _ => false,
        }
    }

    async fn resolve_configured_cdp() -> Option<(String, String)> {
        let raw = std::env::var("JAIT_BROWSER_CDP_URL").ok()?;
        let endpoint = crate::text::js_trim(&raw).trim_end_matches('/').to_owned();
        if !valid_endpoint(&endpoint) || !is_loopback_cdp_endpoint(&endpoint) {
            return None;
        }
        if let Ok(explicit) = std::env::var("JAIT_BROWSER_CDP_TARGET_ID") {
            let trimmed = crate::text::js_trim(&explicit);
            if valid_target_id(trimmed) {
                return Some((endpoint, trimmed.to_owned()));
            }
        }
        let list_url = format!("{endpoint}/json/list");
        let resp = http_client().get(&list_url).send().await.ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let items: Value = resp.json().await.ok()?;
        let target_id = items
            .as_array()?
            .iter()
            .find(|item| item.get("type").and_then(Value::as_str) == Some("page"))
            .or_else(|| items.as_array()?.first())
            .and_then(|item| item.get("id").and_then(Value::as_str))
            .filter(|id| valid_target_id(id))?
            .to_owned();
        Some((endpoint, target_id))
    }

    impl PreviewRuntime {
        async fn owner(
            &self,
            owner_id: &str,
        ) -> Result<Arc<AsyncMutex<OwnerPreviews>>, PreviewFailure> {
            let mut owners = self.owners.lock().await;
            if let Some(existing) = owners.get(owner_id) {
                return Ok(existing.clone());
            }
            let created = OwnerPreviews::new(
                owner_id.to_owned(),
                self.runner.clone(),
                self.preview_ports.clone(),
            )
            .map_err(|_| PreviewFailure::Failed)?;
            let handle = Arc::new(AsyncMutex::new(created));
            owners.insert(owner_id.to_owned(), handle.clone());
            Ok(handle)
        }

        fn broadcast(&self, owner_id: &str, session_id: &str, session: Value) {
            let hub = self.ws_hub.lock().ok().and_then(|guard| guard.clone());
            if let Some(hub) = hub {
                hub.broadcast_to_user_session(
                    owner_id,
                    session_id,
                    "preview.session",
                    json!({ "session": session }),
                );
            }
        }

        fn broadcast_browser_session(&self, owner_id: &str, session_id: &str, browser: Value) {
            let hub = self.ws_hub.lock().ok().and_then(|guard| guard.clone());
            if let Some(hub) = hub {
                hub.broadcast_to_user_session(
                    owner_id,
                    session_id,
                    "browser.session",
                    json!({ "session": browser }),
                );
            }
        }

        fn broadcast_browser_intervention(
            &self,
            owner_id: &str,
            session_id: &str,
            intervention: Value,
        ) {
            let hub = self.ws_hub.lock().ok().and_then(|guard| guard.clone());
            if let Some(hub) = hub {
                hub.broadcast_to_user_session(
                    owner_id,
                    session_id,
                    "browser.intervention",
                    json!({ "intervention": intervention }),
                );
            }
        }

        fn get_browser(&self, owner_id: &str, session_id: &str) -> Option<BrowserSessionRecord> {
            self.browsers
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(session_id)
                .filter(|rec| rec.owner_id == owner_id)
                .cloned()
        }

        fn browser_for_snapshot_navigation(
            &self,
            owner_id: &str,
            session_id: &str,
        ) -> Result<Option<BrowserSessionRecord>, PreviewFailure> {
            match self.get_browser(owner_id, session_id) {
                Some(record) if record.backend_stopped() => Ok(None),
                // The live viewer lease does not grant page control. An HTML
                // fetch would leave the browser at its previous document.
                Some(record) if record.backend.is_some() => Err(PreviewFailure::Unavailable),
                record => Ok(record),
            }
        }

        /// This path is reachable only after the tool executor reviews a URL.
        /// Project starts, preview reopen, shared reads and background jobs
        /// never confer permission to create a public browser.
        pub(in crate::runtime) async fn public_page(
            self: &Arc<Self>,
            ctx: &crate::security::consent_executor::ToolExecutionContext,
            input: &Value,
            url: url::Url,
        ) -> Result<Value, &'static str> {
            use crate::security::consent_executor::ExecutionOrigin;
            const DENIED: &str = "Public browsing needs an active, non-secret chat and control of the current browser. Keep local previews in their own chat.";
            const FAILED: &str = "The isolated browser could not load this site at its approved origin. Check the browser runtime and destination, including redirects.";
            let owner = &ctx.user_id;
            let id = &ctx.session_id;
            let cancel = &ctx.cancellation;
            if !matches!(
                ctx.origin,
                ExecutionOrigin::Agent
                    | ExecutionOrigin::User
                    | ExecutionOrigin::Mcp
                    | ExecutionOrigin::InteractiveBrowser
            ) || cancel.is_cancelled()
                || self.closed.is_cancelled()
                || !self.capture_allowed(owner, id).await
            {
                return Err(DENIED);
            }
            if self.managed.is_none() {
                return Err(
                    "Public browsing requires a Jait release with the bundled Obscura browser or a configured managed browser.",
                );
            }
            let root = self
                .scope
                .resolve(owner.clone(), id.clone(), Some(ctx.project_root.clone()))
                .await
                .map_err(|_| DENIED)?;
            let handle = self.owner(owner).await.map_err(|_| DENIED)?;
            let mut guard = handle.lock().await;
            if cancel.is_cancelled()
                || self.closed.is_cancelled()
                || self.get_browser(owner, id).is_some()
                || guard
                    .pending_reopens
                    .get(id)
                    .and_then(Weak::upgrade)
                    .is_some()
                || guard
                    .pending_restarts
                    .get(id)
                    .and_then(Weak::upgrade)
                    .is_some()
            {
                return Err(DENIED);
            }
            let mut pinned = input.clone();
            let requested = input.get("browserId");
            if let Some(state) = guard.host.state(id) {
                let meta = guard.meta.get(id).ok_or(DENIED)?;
                if meta.last_start.is_some()
                    || !state.shared_with_agent
                    || Path::new(&meta.project_root) != root
                {
                    return Err(DENIED);
                }
                match &meta.managed_viewer {
                    Some(ManagedViewer::Ready { handle, lease, .. }) if lease.is_open() => {
                        let browser_id = json!(format!("preview-{handle}"));
                        if requested.is_some_and(|id| id != &browser_id) {
                            return Err(DENIED);
                        }
                        let origin = guard
                            .host
                            .ready_origin(id, state.generation)
                            .ok_or(DENIED)?;
                        if origin.peer().is_some() || !origin.is_current() {
                            return Err(DENIED);
                        }
                        if url.origin() == origin.url().origin() {
                            pinned["browserId"] = browser_id;
                            drop(guard);
                            return self
                                .agent_page(
                                    owner,
                                    id,
                                    &pinned,
                                    PageAction::Navigate(url.as_str(), cancel),
                                )
                                .await
                                .ok_or(FAILED);
                        }
                    }
                    Some(ManagedViewer::Failed) if requested.is_none() => {}
                    _ => return Err(DENIED),
                }
                // A newly reviewed origin gets fresh storage and a new control
                // grant. Never transfer cookies, the live view or tool handles.
                drop(guard.remove_viewer(id));
                guard.host.stop(id).await.map_err(|_| FAILED)?;
            } else if requested.is_some() {
                return Err(DENIED);
            }
            let generation = guard.host.start_public(id, url).map_err(|_| FAILED)?;
            let now = now_iso();
            guard.meta.insert(
                id.clone(),
                SessionMeta {
                    created_at: now.clone(),
                    updated_at: now,
                    project_root: root.to_string_lossy().into_owned(),
                    target: None,
                    command: None,
                    port: None,
                    url: None,
                    registered_port: None,
                    last_start: None,
                    sharing_revoked: ProcessCancellation::default(),
                    control_revision: 0,
                    managed_viewer: Some(ManagedViewer::Starting(ProcessCancellation::default())),
                },
            );
            self.broadcast(owner, id, guard.session_json(id, None));
            drop(guard);
            let Ok(PreviewReply::Value(session)) = self
                .finish_start(
                    handle,
                    owner.clone(),
                    id.clone(),
                    generation,
                    cancel.clone(),
                )
                .await
            else {
                return Err(FAILED);
            };
            if session["status"] != "ready"
                || !session["browserId"].is_string()
                || cancel.is_cancelled()
            {
                return Err(FAILED);
            }
            // Startup already navigated and waited for the document. Inspect
            // that exact lease instead of causing a duplicate page load.
            pinned["browserId"] = session["browserId"].clone();
            let page = self
                .agent_page(owner, id, &pinned, PageAction::Read)
                .await
                .ok_or(FAILED)?;
            if cancel.is_cancelled() || self.closed.is_cancelled() {
                return Err(DENIED);
            }
            super::super::preview_chat::sync_panel(
                &self.auth, Arc::downgrade(&self.ws_hub), owner.clone(), id.clone(),
                json!({"open": true, "target": null, "projectRoot": root, "displayState": "connected", "displayTarget": null}),
                true,
            ).await;
            Ok(page)
        }

        /// One uninterrupted grant for all the observations and effects of a
        /// task. Replacing the preview drops its metadata and revokes this token.
        pub(in crate::runtime) async fn task_grant(
            &self,
            ctx: &crate::security::consent_executor::ToolExecutionContext,
        ) -> Option<ProcessCancellation> {
            let id = &ctx.session_id;
            let owner = self.owners.lock().await.get(&ctx.user_id).cloned()?;
            if !self.capture_allowed(&ctx.user_id, id).await {
                return None;
            }
            let guard = owner.lock().await;
            let state = guard.host.state(id)?;
            let meta = guard.meta.get(id)?;
            let ManagedViewer::Ready { lease, .. } = meta.managed_viewer.as_ref()? else {
                return None;
            };
            (state.shared_with_agent
                && !self.closed.is_cancelled()
                && lease.is_open()
                && Path::new(&meta.project_root) == ctx.project_root
                && guard.host.ready_origin(id, state.generation)?.is_current())
            .then(|| meta.sharing_revoked.clone())
        }

        async fn handoff(
            &self,
            ctx: &HandoffContext<'_>,
            expected: Option<&PendingHandoff>,
        ) -> Option<BrowserPreview> {
            let owner_id = ctx.user_id?;
            let id = ctx.session_id;
            let owner = self.owners.lock().await.get(owner_id).cloned()?;
            let mut guard = owner.lock().await;
            let restoring = expected.is_some();
            if self.closed.is_cancelled()
                || ctx.cancel.is_cancelled()
                || !self.capture_allowed(owner_id, id).await
            {
                return None;
            }
            let state = guard.host.state(id)?;
            if state.shared_with_agent == restoring {
                return None;
            }
            let meta = guard.meta.get(id)?;
            let ManagedViewer::Ready { lease, handle, .. } = meta.managed_viewer.as_ref()? else {
                return None;
            };
            if !lease.is_open()
                || !guard.host.ready_origin(id, state.generation)?.is_current()
                || Path::new(&meta.project_root) != ctx.project_root?
                || self.closed.is_cancelled()
                || ctx.cancel.is_cancelled()
            {
                return None;
            }
            let mut browser = BrowserPreview::ready(
                &format!("preview-{handle}"),
                &format!("/api/live-view/{handle}/websockify"),
                &meta.created_at,
            );
            browser.control_revision = meta.control_revision;
            if let Some(entry) = expected
                && (!entry.matches(&browser)
                    || entry.user_id.as_deref() != Some(owner_id)
                    || entry.session_id != id)
            {
                return None;
            }
            // No await between checking the viewer identity, changing control
            // and publishing the event. Never expose a cached page or log to a tool.
            if !guard.update_sharing(id, restoring, &now_iso()) {
                return None;
            }
            browser.control_revision = guard.meta.get(id)?.control_revision;
            self.broadcast(owner_id, id, guard.session_json(id, None));
            Some(browser)
        }

        async fn capture_allowed(&self, owner_id: &str, session_id: &str) -> bool {
            LocalPreviewSessionAuthority::new(
                self.auth.worker(),
                owner_id.to_owned(),
                session_id.to_owned(),
            )
            .capture_allowed()
            .await
        }

        async fn restart(
            self: Arc<Self>,
            owner_id: String,
            session_id: String,
            cancel: ProcessCancellation,
        ) -> PreviewResult {
            let owner = self.owner(&owner_id).await?;
            let pending = {
                let mut guard = owner.lock().await;
                if cancel.is_cancelled() || self.closed.is_cancelled() {
                    return Err(PreviewFailure::Failed);
                }
                guard
                    .pending_restarts
                    .retain(|_, entry| entry.strong_count() > 0);
                let current = guard
                    .pending_restarts
                    .get(&session_id)
                    .and_then(Weak::upgrade);
                if let Some(current) = current.filter(|entry| entry.result.borrow().is_none()) {
                    current
                } else {
                    let Some(params) = guard
                        .meta
                        .get(&session_id)
                        .and_then(|meta| meta.last_start.clone())
                    else {
                        return Ok(PreviewReply::Value(Value::Null));
                    };
                    let (send, result) = watch::channel(None);
                    // The last HTTP waiter cancels the shared restart on drop.
                    let pending = Arc::new(PendingRestart {
                        result,
                        cancel: ProcessCancellation::default(),
                    });
                    guard
                        .pending_restarts
                        .insert(session_id.clone(), Arc::downgrade(&pending));
                    let restart_cancel = pending.cancel.clone();
                    tokio::spawn(async move {
                        let result = self
                            .start_with_params(
                                owner_id,
                                session_id,
                                params,
                                StartKind::Restart,
                                restart_cancel,
                            )
                            .await;
                        let _ = send.send(Some(result));
                    });
                    pending
                }
            };
            let mut result = pending.result.clone();
            tokio::select! {
                biased;
                () = cancel.wait_cancelled() => Err(PreviewFailure::Failed),
                value = result.wait_for(Option::is_some) => {
                    value.ok().and_then(|result| result.as_ref().cloned()).unwrap_or(Err(PreviewFailure::Failed))
                }
            }
        }

        async fn start_with_params(
            self: &Arc<Self>,
            owner_id: String,
            session_id: String,
            params: StartParams,
            kind: StartKind,
            cancel: ProcessCancellation,
        ) -> Result<PreviewReply, PreviewFailure> {
            let requested = params.project_root.as_deref().map(PathBuf::from);
            let snapshot = self
                .scope
                .snapshot(owner_id.clone(), session_id.clone(), requested)
                .await
                .map_err(|_| PreviewFailure::InvalidDestination)?;
            let resolved_root = snapshot.root.to_string_lossy().into_owned();
            let owner_handle = self.owner(&owner_id).await?;

            // Stop any previous preview for this session before starting a new generation.
            let generation = {
                let mut guard = owner_handle.lock().await;
                if cancel.is_cancelled() || self.closed.is_cancelled() {
                    return Err(PreviewFailure::Failed);
                }
                // A project launch must never replace a private public browser.
                if guard
                    .meta
                    .get(&session_id)
                    .is_some_and(|meta| meta.last_start.is_none())
                    && guard
                        .host
                        .state(&session_id)
                        .is_some_and(|state| !state.shared_with_agent)
                {
                    return Err(PreviewFailure::Unavailable);
                }
                if kind == StartKind::Explicit {
                    guard.cancel_restart(&session_id);
                }
                if guard.host.state(&session_id).is_some() {
                    guard.unregister_port(&session_id);
                    drop(guard.remove_viewer(&session_id));
                    guard
                        .host
                        .stop(&session_id)
                        .await
                        .map_err(|_| PreviewFailure::Failed)?;
                }
                let now = now_iso();
                let target_str = params.target.clone().unwrap_or_default();
                if cancel.is_cancelled() || self.closed.is_cancelled() {
                    return Err(PreviewFailure::Failed);
                }
                let generation = guard
                    .host
                    .start(LocalStart {
                        session_id: session_id.clone(),
                        project: snapshot,
                        command: params.command.clone(),
                        target: target_str,
                        port: params.port,
                        framework_hint: params.framework_hint.clone(),
                        shared_with_agent: params.shared_with_agent,
                    })
                    .map_err(|_| PreviewFailure::Failed)?;
                guard.cancel_reopen(&session_id);
                guard.standalone.remove(&session_id);
                guard.meta.insert(
                    session_id.clone(),
                    SessionMeta {
                        created_at: now.clone(),
                        updated_at: now,
                        project_root: resolved_root,
                        target: params.target.clone(),
                        command: params.command.clone(),
                        port: params.port,
                        url: None,
                        registered_port: None,
                        last_start: Some(params),
                        sharing_revoked: ProcessCancellation::default(),
                        control_revision: 0,
                        managed_viewer: self
                            .managed
                            .as_ref()
                            .filter(|config| config.has_docker())
                            .map(|_| ManagedViewer::Starting(ProcessCancellation::default())),
                    },
                );
                let browser = self.get_browser(&owner_id, &session_id);
                let starting = guard.session_json(&session_id, browser.as_ref());
                self.broadcast(&owner_id, &session_id, starting);
                generation
            };

            self.finish_start(owner_handle, owner_id, session_id, generation, cancel)
                .await
        }

        async fn finish_start(
            self: &Arc<Self>,
            owner_handle: Arc<AsyncMutex<OwnerPreviews>>,
            owner_id: String,
            session_id: String,
            generation: PreviewGeneration,
            cancel: ProcessCancellation,
        ) -> PreviewResult {
            // The route cancels on drop. Leave a task to reap that generation
            // even if the HTTP caller has already stopped polling its future.
            let runtime = self.clone();
            tokio::spawn(async move {
                loop {
                    {
                        let mut guard = owner_handle.lock().await;
                        if !guard
                            .host
                            .state(&session_id)
                            .is_some_and(|state| state.generation == generation)
                        {
                            return Err(PreviewFailure::Failed);
                        }
                        if cancel.is_cancelled() {
                            guard.unregister_port(&session_id);
                            drop(guard.remove_viewer(&session_id));
                            let _ = guard.host.stop(&session_id).await;
                            return Err(PreviewFailure::Failed);
                        }
                        let completed = guard
                            .host
                            .complete_start(&session_id)
                            .await
                            .map_err(|_| PreviewFailure::Failed)?;
                        guard.sync_session(&session_id);
                        let status = guard.host.state(&session_id).map(|s| s.status);
                        if completed || !matches!(status, Some(PreviewStatus::Starting)) {
                            let mut initial_events = None;
                            if let Some(config) = &runtime.managed
                                && matches!(status, Some(PreviewStatus::Ready))
                                && guard.meta.get(&session_id)
                                    .is_some_and(|meta| meta.managed_viewer.is_some())
                            {
                                let origin = guard.host.ready_origin(&session_id, generation);
                                let Some(ManagedViewer::Starting(replaced)) = guard
                                    .meta
                                    .get(&session_id)
                                    .and_then(|meta| meta.managed_viewer.as_ref())
                                else {
                                    return Err(PreviewFailure::Failed);
                                };
                                let replaced = replaced.clone();
                                // An approved public launch is shared from the first request.
                                // Preserve that interval so browser.network includes initial loads.
                                let public_grant = guard
                                    .meta
                                    .get(&session_id)
                                    .filter(|meta| meta.last_start.is_none())
                                    .map(|meta| meta.sharing_revoked.clone());
                                drop(guard);
                                let _admitted = runtime.browser_admission.read().await;
                                let launch = runtime
                                    .start_viewer(config, origin, &cancel, &replaced, public_grant)
                                    .await;
                                if let Some(lease) = &launch {
                                    initial_events = lease.metrics().browser_events().await;
                                }
                                guard = owner_handle.lock().await;
                                if !guard
                                    .host
                                    .state(&session_id)
                                    .is_some_and(|state| state.generation == generation)
                                    || runtime.closed.is_cancelled()
                                {
                                    return Err(PreviewFailure::Failed);
                                }
                                if cancel.is_cancelled() || replaced.is_cancelled() {
                                    guard.unregister_port(&session_id);
                                    drop(guard.remove_viewer(&session_id));
                                    let _ = guard.host.stop(&session_id).await;
                                    return Err(PreviewFailure::Failed);
                                }
                                let updated_at = now_iso();
                                let viewer = match launch {
                                    Some(mut lease)
                                        if lease.is_open()
                                            && guard
                                                .host
                                                .ready_origin(&session_id, generation)
                                                .is_some() =>
                                    {
                                        if guard
                                            .host
                                            .state(&session_id)
                                            .is_some_and(|s| s.shared_with_agent)
                                            && let Some(meta) = guard.meta.get(&session_id)
                                            && meta.last_start.is_some()
                                        {
                                            lease.metrics().set_network_grant(Some(
                                                meta.sharing_revoked.clone(),
                                            ));
                                        }
                                        let handle =
                                            lease.register_live_view(&runtime.live_view_ports);
                                        runtime.watch_viewer(
                                            &owner_handle,
                                            session_id.clone(),
                                            generation,
                                            lease.rfb_access(),
                                            lease.metrics(),
                                        );
                                        let metrics =
                                            lease.take_initial_page().map(|page| SampledPage {
                                                page,
                                                sampled_at: updated_at.clone(),
                                            });
                                        ManagedViewer::Ready {
                                            lease: Box::new(lease),
                                            handle,
                                            started_at: updated_at.clone(),
                                            metrics,
                                        }
                                    }
                                    _ => {
                                        guard.unregister_port(&session_id);
                                        if let Err(error) = guard
                                            .host
                                            .browser_failed(
                                                &session_id,
                                                generation,
                                                VIEWER_START_ERROR,
                                            )
                                            .await
                                        {
                                            eprintln!(
                                                "Managed preview origin cleanup failed: {error}"
                                            );
                                        }
                                        ManagedViewer::Failed
                                    }
                                };
                                if let Some(meta) = guard.meta.get_mut(&session_id) {
                                    meta.managed_viewer = Some(viewer);
                                    meta.updated_at = updated_at;
                                }
                            }
                            let browser = runtime.get_browser(&owner_id, &session_id);
                            let mut session = guard.session_json(&session_id, browser.as_ref());
                            if session["status"] == "ready"
                                && let Some(events) = initial_events
                            {
                                session["browserEvents"] = Value::Array(events);
                            }
                            runtime.broadcast(&owner_id, &session_id, session.clone());
                            return Ok(PreviewReply::Value(session));
                        }
                    }
                    tokio::select! {
                        () = cancel.wait_cancelled() => {},
                        () = tokio::time::sleep(Duration::from_millis(50)) => {},
                    }
                }
            })
            .await
            .map_err(|_| PreviewFailure::Failed)?
        }

        async fn start_viewer(
            &self,
            config: &ManagedPreviewConfig,
            origin: Option<ReadyPreviewOrigin>,
            caller: &ProcessCancellation,
            replaced: &ProcessCancellation,
            public_grant: Option<ProcessCancellation>,
        ) -> Option<ManagedPreviewLease> {
            let origin = origin?;
            tokio::select! {
                biased;
                () = self.closed.wait_cancelled() => None,
                () = caller.wait_cancelled() => None,
                () = replaced.wait_cancelled() => None,
                result = ManagedPreviewLease::start(
                    config, self.auth.worker(), origin, public_grant,
                ) => result.ok(),
            }
        }

        fn watch_viewer(
            self: &Arc<Self>,
            owner: &Arc<AsyncMutex<OwnerPreviews>>,
            session_id: String,
            generation: PreviewGeneration,
            access: PreviewRfbAccess,
            metrics: ManagedPreviewMetrics,
        ) {
            let runtime = Arc::downgrade(self);
            let owner = Arc::downgrade(owner);
            tokio::spawn(async move {
                let period = Duration::from_secs(3);
                let mut ticks = interval_at(Instant::now() + period, period);
                ticks.set_missed_tick_behavior(MissedTickBehavior::Skip);
                let refresh = async {
                    let mut last_event = None;
                    loop {
                        ticks.tick().await;
                        let (Some(runtime), Some(owner)) = (runtime.upgrade(), owner.upgrade())
                        else {
                            return;
                        };
                        runtime
                            .refresh_viewer(
                                &owner,
                                &session_id,
                                generation,
                                &metrics,
                                &mut last_event,
                            )
                            .await;
                    }
                };
                tokio::select! {
                    biased;
                    () = access.closed() => {},
                    () = refresh => return,
                }
                let (Some(runtime), Some(owner)) = (runtime.upgrade(), owner.upgrade()) else {
                    return;
                };
                let mut owner = owner.lock().await;
                if !owner
                    .host
                    .state(&session_id)
                    .is_some_and(|state| state.generation == generation)
                    || !matches!(
                        owner
                            .meta
                            .get(&session_id)
                            .and_then(|meta| meta.managed_viewer.as_ref()),
                        Some(ManagedViewer::Ready { .. })
                    )
                {
                    return;
                }
                owner.unregister_port(&session_id);
                drop(owner.remove_viewer(&session_id));
                if let Err(error) = owner
                    .host
                    .browser_failed(&session_id, generation, VIEWER_CLOSED)
                    .await
                {
                    eprintln!("Managed preview origin cleanup failed: {error}");
                }
                if let Some(meta) = owner.meta.get_mut(&session_id) {
                    meta.managed_viewer = Some(ManagedViewer::Failed);
                    meta.updated_at = now_iso();
                }
                let state = owner.session_json(&session_id, None);
                runtime.broadcast(&owner.owner_id, &session_id, state);
            });
        }

        async fn refresh_viewer(
            &self,
            owner: &AsyncMutex<OwnerPreviews>,
            session_id: &str,
            generation: PreviewGeneration,
            sampler: &ManagedPreviewMetrics,
            last_event: &mut Option<u64>,
        ) {
            let Some(hub) = self.ws_hub.lock().ok().and_then(|guard| guard.clone()) else {
                return;
            };
            let owner_id = owner.lock().await.owner_id.clone();
            if !hub.has_session_subscriber(&owner_id, session_id).await {
                return;
            }
            let Ok(_publication) = sampler.publication.try_lock() else {
                return;
            };
            let page = sampler.read().await;
            if !hub.has_session_subscriber(&owner_id, session_id).await {
                return;
            }
            let events = sampler.browser_events().await;
            let mut owner = owner.lock().await;
            if owner.host.ready_origin(session_id, generation).is_none() {
                return;
            }
            let Some(meta) = owner.meta.get_mut(session_id) else {
                return;
            };
            let Some(ManagedViewer::Ready { lease, metrics, .. }) = &mut meta.managed_viewer else {
                return;
            };
            if !lease.is_open() {
                return;
            }
            let page = page.filter(|page| {
                metrics
                    .as_ref()
                    .is_none_or(|previous| previous.page.url != page.url)
            });
            let events_changed = events
                .as_ref()
                .is_some_and(|events| browser_event_cursor(events) != *last_event);
            if page.is_none() && !events_changed {
                return;
            }
            let sampled_at = now_iso();
            meta.updated_at = sampled_at.clone();
            if let Some(page) = page {
                *metrics = Some(SampledPage { page, sampled_at });
            }
            let mut session = owner.session_json(session_id, None);
            if let Some(events) = events {
                *last_event = browser_event_cursor(&events);
                session["browserEvents"] = Value::Array(events);
            }
            self.broadcast(&owner_id, session_id, session);
        }

        async fn session_with_events(
            &self,
            owner: &AsyncMutex<OwnerPreviews>,
            session_id: &str,
            standalone_owner: Option<&str>,
        ) -> Value {
            let snapshot = |guard: &OwnerPreviews| {
                if guard.host.state(session_id).is_none()
                    && let Some(owner_id) = standalone_owner
                {
                    let browsers = self.browsers.lock().unwrap_or_else(|e| e.into_inner());
                    let browser = browsers
                        .get(session_id)
                        .filter(|record| record.owner_id == owner_id);
                    return guard.session_json(session_id, browser);
                }
                guard.session_json(session_id, None)
            };
            let guard = owner.lock().await;
            let sampler = guard.host.state(session_id).and_then(|state| {
                let origin = guard.host.ready_origin(session_id, state.generation)?;
                match guard.meta.get(session_id)?.managed_viewer.as_ref()? {
                    ManagedViewer::Ready { lease, .. } if lease.is_open() => {
                        Some((origin, lease.metrics()))
                    }
                    _ => None,
                }
            });
            let Some((origin, sampler)) = sampler else {
                return snapshot(&guard);
            };
            drop(guard);
            let events = sampler.browser_events().await;
            let guard = owner.lock().await;
            let mut session = snapshot(&guard);
            if origin.is_current()
                && session["status"] == "ready"
                && let Some(events) = events
            {
                session["browserEvents"] = Value::Array(events);
            }
            session
        }

        async fn tool_capture(
            &self,
            owner_id: &str,
            session_id: &str,
            inspect: Option<bool>,
        ) -> PreviewReply {
            let Some(owner) = self.owners.lock().await.get(owner_id).cloned() else {
                return PreviewReply::Value(Value::Null);
            };
            let guard = owner.lock().await;
            // A standalone browser record can contain a destination entered by the owner.
            let mut session = guard.session_json(session_id, None);
            let public = guard
                .meta
                .get(session_id)
                .is_some_and(|meta| meta.last_start.is_none());
            let grant = guard
                .host
                .state(session_id)
                .filter(|state| state.shared_with_agent)
                .and_then(|state| {
                    Some((
                        state.generation,
                        guard.meta.get(session_id)?.sharing_revoked.clone(),
                    ))
                });
            drop(guard);
            if session.is_null() {
                return PreviewReply::Value(session);
            }
            // A model needs an uninterrupted sharing grant for browser data. Use
            // the owner's ordinary preview lifecycle metadata when capture is denied.
            let Some((generation, revoked)) = grant else {
                crate::routes::preview::redact_tool_capture(&mut session);
                return if inspect.is_some() {
                    PreviewReply::Suppressed
                } else {
                    PreviewReply::Value(session)
                };
            };
            if self.capture_allowed(owner_id, session_id).await && !revoked.is_cancelled() {
                let mut captured = match inspect {
                    Some(screenshot) => self
                        .inspect_managed_page(owner_id, session_id, None, screenshot)
                        .await
                        .unwrap_or_else(|| preview_inspection(session.clone(), None, None)),
                    None => self.session_with_events(&owner, session_id, None).await,
                };
                if self.capture_allowed(owner_id, session_id).await
                    && !revoked.is_cancelled()
                    && !self.closed.is_cancelled()
                    && owner
                        .lock()
                        .await
                        .host
                        .state(session_id)
                        .is_some_and(|state| {
                            state.shared_with_agent && state.generation == generation
                        })
                    && !revoked.is_cancelled()
                {
                    if public && captured.is_object() {
                        // Owner-viewer metrics can outlive a page or a sharing
                        // interval. Only return details from an authorized read.
                        captured["metrics"] = Value::Null;
                        if inspect.is_some() && !captured["page"].is_object() {
                            return PreviewReply::Suppressed;
                        }
                    }
                    if inspect.is_some() && captured.is_object() {
                        captured["browserId"] = session["browserId"].clone();
                    }
                    return PreviewReply::Value(captured);
                }
            }
            crate::routes::preview::redact_tool_capture(&mut session);
            if inspect.is_some() {
                PreviewReply::Suppressed
            } else {
                PreviewReply::Value(session)
            }
        }

        // A preview can be unshared and shared again during a capture. Pin
        // both the viewer lease and the uninterrupted grant, then recheck the
        // database before returning any page content to a tool.
        pub(in crate::runtime) async fn agent_page(
            &self,
            owner_id: &str,
            session_id: &str,
            input: &Value,
            action: PageAction<'_>,
        ) -> Option<Value> {
            let owner = self.owners.lock().await.get(owner_id).cloned()?;
            let (origin, handle, revoked, browser) = {
                let guard = owner.lock().await;
                let state = guard.host.state(session_id)?;
                if !state.shared_with_agent || self.closed.is_cancelled() {
                    return None;
                }
                let meta = guard.meta.get(session_id)?;
                if matches!(action, PageAction::Evaluate(..))
                    && (meta.last_start.is_some() || meta.control_revision != 0)
                {
                    return None;
                }
                let ManagedViewer::Ready { lease, handle, .. } = meta.managed_viewer.as_ref()?
                else {
                    return None;
                };
                if !lease.is_open() {
                    return None;
                }
                (
                    guard.host.ready_origin(session_id, state.generation)?,
                    *handle,
                    meta.sharing_revoked.clone(),
                    lease.metrics(),
                )
            };
            let browser_id = format!("preview-{handle}");
            if input.get("browserId").is_some_and(|id| id != &browser_id) {
                return None;
            }
            // Keep the original sharing grant across waits, but let the owner
            // navigate or revoke access between samples.
            let delay = async |ms| {
                tokio::select! {
                    () = revoked.wait_cancelled() => None,
                    () = self.closed.wait_cancelled() => None,
                    () = tokio::time::sleep(Duration::from_millis(ms)) => Some(()),
                }
            };
            if let PageAction::Delay(ms) = action {
                if !self.capture_allowed(owner_id, session_id).await {
                    return None;
                }
                delay(ms).await?;
            }
            let mut publication = browser.publication.lock().await;
            if revoked.is_cancelled()
                || !origin.is_current()
                || !self.capture_allowed(owner_id, session_id).await
            {
                return None;
            }
            let navigated = if let PageAction::Navigate(target, cancel) = action {
                let url = managed_target(target, &origin).ok()?;
                let metrics = browser
                    .change(ManagedPageChange::NavigateShared {
                        url,
                        revoked: revoked.clone(),
                        cancel: cancel.clone(),
                    })
                    .await
                    .ok()??;
                if revoked.is_cancelled()
                    || cancel.is_cancelled()
                    || !origin.is_current()
                    || !url::Url::parse(&metrics.url)
                        .is_ok_and(|url| url.origin() == origin.url().origin())
                {
                    return None;
                }
                Some(metrics)
            } else {
                None
            };
            enum Sample {
                Inspection(Value),
                Network(Value),
                #[cfg(target_os = "linux")]
                Screenshot(PendingScreenshot),
            }
            let sample = loop {
                if let PageAction::Network(cancel) = action {
                    break Sample::Network(
                        browser
                            .network(PreviewInteraction {
                                operation: input.clone(),
                                revoked: revoked.clone(),
                                cancel: cancel.clone(),
                            })
                            .await?,
                    );
                }
                #[cfg(target_os = "linux")]
                if let PageAction::Screenshot(ctx) = action {
                    break Sample::Screenshot(
                        PendingScreenshot::capture(&self.scope, &browser, input, ctx, true).await?,
                    );
                }
                if let PageAction::RecordFrame(ctx, _, full_page) = action {
                    break Sample::Screenshot(
                        PendingScreenshot::capture(&self.scope, &browser, input, ctx, full_page)
                            .await?,
                    );
                }
                let interaction = match action {
                    PageAction::Click(operation, cancel, original)
                    | PageAction::Evaluate(operation, cancel, original) => {
                        if original.is_cancelled() {
                            return None;
                        }
                        Some(PreviewInteraction {
                            operation: operation.clone(),
                            revoked: original.clone(),
                            cancel: cancel.clone(),
                        })
                    }
                    PageAction::FastClickSnapshot(target, cancel, _) => Some(PreviewInteraction {
                        operation: json!({"kind":"fastClickSnapshot","target":target}),
                        revoked: revoked.clone(),
                        cancel: cancel.clone(),
                    }),
                    PageAction::ReviewClick(operation, cancel, _)
                    | PageAction::Interact(operation, cancel) => Some(PreviewInteraction {
                        operation: operation.clone(),
                        revoked: revoked.clone(),
                        cancel: cancel.clone(),
                    }),
                    _ => None,
                };
                let sample = browser
                    .inspect(input["selector"].as_str().map(str::to_owned), interaction)
                    .await?;
                if !matches!(action, PageAction::WaitForSelector(_))
                    || sample["target"]["visible"] == true
                {
                    break Sample::Inspection(sample);
                }
                drop(publication);
                delay(150).await?;
                publication = browser.publication.lock().await;
                if revoked.is_cancelled()
                    || !origin.is_current()
                    || !self.capture_allowed(owner_id, session_id).await
                {
                    return None;
                }
            };
            if !self.capture_allowed(owner_id, session_id).await {
                return None;
            }
            let mut guard = owner.lock().await;
            if !guard.host.state(session_id)?.shared_with_agent
                || revoked.is_cancelled()
                || !origin.is_current()
                || self.closed.is_cancelled()
            {
                return None;
            }
            let meta = guard.meta.get_mut(session_id)?;
            let ManagedViewer::Ready {
                lease,
                handle: current,
                metrics,
                ..
            } = meta.managed_viewer.as_mut()?
            else {
                return None;
            };
            if *current != handle || !lease.is_open() {
                return None;
            }
            let mut inspection = match sample {
                Sample::Inspection(value) => value,
                Sample::Network(mut data) => {
                    data["browserId"] = json!(browser_id);
                    return Some(data);
                }
                #[cfg(target_os = "linux")]
                Sample::Screenshot(capture) => {
                    drop(guard);
                    if let PageAction::RecordFrame(_, target, _) = action {
                        target
                            .set(RecordedFrame {
                                screenshot: capture,
                                browser_id,
                                origin,
                                revoked,
                                closed: self.closed.clone(),
                            })
                            .ok()?;
                        return Some(Value::Null);
                    }
                    return capture
                        .save(browser_id, origin, revoked, self.closed.clone())
                        .await;
                }
            };
            if let PageAction::Evaluate(_, cancel, original) = action {
                if cancel.is_cancelled() || original.is_cancelled() || meta.control_revision != 0 {
                    return None;
                }
                inspection["browserId"] = json!(browser_id);
                return Some(inspection);
            }
            if let Some(page) = navigated {
                let sampled_at = now_iso();
                meta.updated_at = sampled_at.clone();
                *metrics = Some(SampledPage { page, sampled_at });
                self.broadcast(owner_id, session_id, guard.session_json(session_id, None));
            }
            let mut page = inspection["page"].take();
            if !page.is_object() {
                return None;
            }
            if let PageAction::ReviewClick(_, cancel, pinned) = action {
                if cancel.is_cancelled() || !page["clickReview"].is_object() {
                    return None;
                }
                pinned.set(revoked.clone()).ok()?;
                return Some(json!({"browserId":browser_id,"review":page["clickReview"]}));
            }
            if let PageAction::FastClickSnapshot(_, cancel, pinned) = action {
                if cancel.is_cancelled() || !page["elements"].is_array() {
                    return None;
                }
                pinned.set(revoked).ok()?;
                return Some(json!({
                    "browserId": browser_id,
                    "documentUrl": page["url"].take(),
                    "documentTimeOrigin": page["documentTimeOrigin"].take(),
                    "elements": page["elements"].take(),
                }));
            }
            let max =
                crate::text::js_unsigned_integer(&input["maxElements"]).unwrap_or(10) as usize;
            let elements = page["elements"].take();
            page["interactiveElements"] = elements;
            let mut payload = crate::tools::browser_tools::snapshot_payload(
                &browser_id,
                &page,
                &json!({"secretSafe": false}),
                inspection.get_mut("target").map(Value::take),
                max,
            );
            if matches!(action, PageAction::Discovery) {
                payload["textPreview"] = page["text"].take();
            } else {
                payload["snapshot"] = json!(format_inspection_snapshot(&page));
            }
            payload["documentUrl"] = page["url"].take();
            for key in ["documentTimeOrigin", "scrollPosition", "visualContent"] {
                payload[key] = page[key].take();
            }
            match action {
                PageAction::Click(_, cancel, original) => {
                    if cancel.is_cancelled() || original.is_cancelled() {
                        return None;
                    }
                    payload["actionResult"] = json!({"selector":input["selector"]});
                }
                PageAction::Interact(operation, cancel) => {
                    if cancel.is_cancelled() {
                        return None;
                    }
                    payload["actionResult"] = match operation["kind"].as_str()? {
                        "scroll" => json!({"x":input["x"],"y":input["y"]}),
                        "select" => json!({"selector":input["selector"],"value":input["value"]}),
                        "fill" => json!({"selector":input["selector"]}),
                        _ => return None,
                    };
                }
                PageAction::Delay(ms) => payload["actionResult"] = json!({"durationMs":ms}),
                PageAction::WaitForSelector(ms) => {
                    payload["actionResult"] = json!({"selector":input["selector"],"timeoutMs":ms})
                }
                _ => {}
            }
            payload["controller"] = json!("agent");
            payload["browserSession"] = json!({
                "id": session_id, "sessionId": session_id, "browserId": browser_id,
                "controller": "agent", "secretSafe": false, "status": "ready",
            });
            if origin.peer().is_none() {
                payload["browserSession"]["publicBrowser"] = json!(true);
            }
            Some(payload)
        }

        async fn managed_screenshot(&self, owner_id: &str, session_id: &str) -> Option<String> {
            let owner = self.owners.lock().await.get(owner_id).cloned()?;
            let (origin, handle, browser) = {
                let owner = owner.lock().await;
                let ManagedViewer::Ready { lease, handle, .. } =
                    owner.meta.get(session_id)?.managed_viewer.as_ref()?
                else {
                    return None;
                };
                let generation = owner.host.state(session_id)?.generation;
                let origin = owner.host.ready_origin(session_id, generation)?;
                if !lease.is_open() {
                    return None;
                }
                (origin, *handle, lease.metrics())
            };
            let data = browser.screenshot_full_page().await?;
            let owner = owner.lock().await;
            match owner.meta.get(session_id)?.managed_viewer.as_ref()? {
                ManagedViewer::Ready {
                    lease,
                    handle: current,
                    ..
                } if *current == handle && lease.is_open() && origin.is_current() => Some(data),
                _ => None,
            }
        }

        async fn inspect_managed_page(
            &self,
            owner_id: &str,
            session_id: &str,
            selector: Option<String>,
            include_screenshot: bool,
        ) -> Option<Value> {
            let owner = self.owners.lock().await.get(owner_id).cloned()?;
            let (origin, handle, browser) = {
                let owner = owner.lock().await;
                let generation = owner.host.state(session_id)?.generation;
                let Some(ManagedViewer::Ready { lease, handle, .. }) = owner
                    .meta
                    .get(session_id)
                    .and_then(|meta| meta.managed_viewer.as_ref())
                else {
                    return Some(preview_inspection(
                        owner.session_json(session_id, None),
                        None,
                        None,
                    ));
                };
                let Some(origin) = owner.host.ready_origin(session_id, generation) else {
                    return Some(Value::Null);
                };
                (origin, *handle, lease.metrics())
            };
            let _publication = browser.publication.lock().await;
            if !origin.is_current() {
                return Some(Value::Null);
            }
            // Leave space for the page, formatted snapshot, and session metadata.
            let screenshot = if include_screenshot {
                browser
                    .screenshot()
                    .await
                    .filter(|image| image.len() <= 1024 * 1024)
            } else {
                None
            };
            let selector =
                selector.filter(|value| !value.is_empty() && value.encode_utf16().count() <= 4096);
            let inspection = browser.inspect(selector, None).await;
            let events = browser.browser_events().await;
            let owner = owner.lock().await;
            let current = owner
                .meta
                .get(session_id)
                .and_then(|meta| meta.managed_viewer.as_ref());
            if !matches!(current, Some(ManagedViewer::Ready { lease, handle: current, .. })
                if *current == handle && lease.is_open() && origin.is_current())
            {
                return Some(Value::Null);
            }
            let mut session = owner.session_json(session_id, None);
            if let Some(events) = events {
                session["browserEvents"] = Value::Array(events);
            }
            Some(preview_inspection(session, inspection, screenshot))
        }

        async fn change_managed_page(
            &self,
            owner_id: &str,
            session_id: &str,
            request: ManagedPageRequest<'_>,
            cancel: &ProcessCancellation,
        ) -> Result<Option<Value>, PreviewFailure> {
            let Some(owner) = self.owners.lock().await.get(owner_id).cloned() else {
                return Ok(None);
            };
            let (origin, handle, browser) = {
                let owner = owner.lock().await;
                let Some(viewer) = owner
                    .meta
                    .get(session_id)
                    .and_then(|m| m.managed_viewer.as_ref())
                else {
                    return Ok(None);
                };
                let ManagedViewer::Ready { lease, handle, .. } = viewer else {
                    return Ok(Some(Value::Null));
                };
                let Some(origin) = owner
                    .host
                    .state(session_id)
                    .and_then(|state| owner.host.ready_origin(session_id, state.generation))
                else {
                    return Ok(Some(Value::Null));
                };
                if !lease.is_open() {
                    return Ok(Some(Value::Null));
                }
                (origin, *handle, lease.metrics())
            };

            let change = match request {
                ManagedPageRequest::Navigate(target) => {
                    let url = managed_target(target, &origin)?;
                    ManagedPageChange::Navigate(url)
                }
                ManagedPageRequest::History(direction) => ManagedPageChange::History {
                    direction,
                    origin: origin.url().origin(),
                    cancel: cancel.clone(),
                },
                ManagedPageRequest::Reload => ManagedPageChange::Reload,
            };
            let _publication = tokio::select! {
                biased;
                () = cancel.wait_cancelled() => return Ok(Some(Value::Null)),
                guard = browser.publication.lock() => guard,
            };
            if !origin.is_current() {
                return Ok(Some(Value::Null));
            }
            let result = tokio::select! {
                biased;
                () = cancel.wait_cancelled() => return Ok(Some(Value::Null)),
                result = browser.change(change) => result,
            };
            let events = if matches!(&result, Ok(Some(_))) {
                browser.browser_events().await
            } else {
                None
            };
            let mut owner = owner.lock().await;
            let Some(meta) = owner.meta.get_mut(session_id) else {
                return Ok(Some(Value::Null));
            };
            let Some(ManagedViewer::Ready {
                lease,
                handle: current,
                metrics,
                ..
            }) = &mut meta.managed_viewer
            else {
                return Ok(Some(Value::Null));
            };
            if *current != handle
                || !lease.is_open()
                || !origin.is_current()
                || cancel.is_cancelled()
            {
                return Ok(Some(Value::Null));
            }
            let Some(page) = result.map_err(|_| PreviewFailure::Failed)? else {
                return Err(PreviewFailure::Failed);
            };
            if !url::Url::parse(&page.url).is_ok_and(|url| url.origin() == origin.url().origin()) {
                return Err(PreviewFailure::Failed);
            }
            let sampled_at = now_iso();
            meta.updated_at = sampled_at.clone();
            *metrics = Some(SampledPage { page, sampled_at });
            let mut session = owner.session_json(session_id, None);
            if let Some(events) = events {
                session["browserEvents"] = Value::Array(events);
            }
            self.broadcast(owner_id, session_id, session.clone());
            Ok(Some(session))
        }

        pub(crate) async fn shutdown(&self) {
            self.closed.cancel();
            let _closed = self.browser_admission.write().await;
            let owners: Vec<_> = self.owners.lock().await.values().cloned().collect();
            for owner in owners {
                let mut owner = owner.lock().await;
                owner.standalone.clear();
                if self.managed.is_none() {
                    continue;
                }
                let sessions: Vec<_> = owner.meta.keys().cloned().collect();
                for session_id in sessions {
                    owner.unregister_port(&session_id);
                    if let Some(lease) = owner.remove_viewer(&session_id)
                        && let Err(error) = lease.stop().await
                    {
                        eprintln!("Managed preview browser cleanup failed: {error:?}");
                    }
                    if let Err(error) = owner.host.stop(&session_id).await {
                        eprintln!("Managed preview origin cleanup failed: {error}");
                    }
                }
            }
            if let Some(config) = &self.managed {
                if let Some((docker, _)) = &config.docker {
                    docker.drain().await;
                }
                #[cfg(target_os = "linux")]
                if let Some(native) = &config.native {
                    native.supervisor.drain().await;
                }
            }
        }

        async fn apply_browser_navigation(
            &self,
            owner_id: &str,
            session_id: &str,
            mut record: BrowserSessionRecord,
            update: BrowserUpdate<'_>,
        ) -> Result<Value, PreviewFailure> {
            let owner_handle = self.owner(owner_id).await?;
            let mut guard = owner_handle.lock().await;
            let previous_intervention = {
                let mut map = self.browsers.lock().unwrap_or_else(|e| e.into_inner());
                let current = map.get(session_id);
                // A fetched page belongs to the revision that requested it.
                let superseded = match &update {
                    BrowserUpdate::Reopen {
                        superseded, cancel, ..
                    } => {
                        superseded.is_cancelled()
                            || cancel.is_cancelled()
                            || self.closed.is_cancelled()
                    }
                    BrowserUpdate::Revision(revision) => current.is_none_or(|browser| {
                        browser.browser_id != record.browser_id || browser.revision != *revision
                    }),
                };
                if current.is_some_and(|browser| browser.owner_id != owner_id) || superseded {
                    return Ok(Value::Null);
                }
                guard.sync_session(session_id);
                if let BrowserUpdate::Reopen {
                    lease,
                    requested_url,
                    ..
                } = update
                {
                    // Another Reopen may have completed while this request fetched the page.
                    let session = guard.session_json(session_id, current);
                    if session["status"] == "ready" {
                        return Ok(session);
                    }
                    if let Some(browser) = current {
                        record.revision = browser.revision + 1;
                        record.created_at.clone_from(&browser.created_at);
                    }
                    if let Some(lease) = lease {
                        let binding = Arc::new(
                            lease
                                .bind(&record, requested_url, &self.live_view_ports)
                                .ok_or(PreviewFailure::Failed)?,
                        );
                        if binding.viewer.is_none() {
                            return Err(PreviewFailure::Failed);
                        }
                        record.backend = Some(Arc::downgrade(&binding));
                        guard.standalone.insert(session_id.to_owned(), binding);
                    } else {
                        guard.standalone.remove(session_id);
                    }
                } else if let Some(browser) = current {
                    // A page fetch can outlive a control change. Keep the current grant boundary.
                    record.control_revision = browser.control_revision;
                    record.shared_with_agent = browser.shared_with_agent;
                }
                map.insert(session_id.to_owned(), record.clone())
                    .and_then(|browser| browser.intervention)
            };
            let session_json = guard.session_json(session_id, Some(&record));
            self.broadcast(owner_id, session_id, session_json.clone());
            self.broadcast_browser_session(owner_id, session_id, record.browser_json());
            if let Some(intervention) = record.intervention {
                self.broadcast_browser_intervention(owner_id, session_id, intervention);
            } else if let Some(mut prev) = previous_intervention {
                prev["status"] = json!("resolved");
                prev["resolvedAt"] = json!(now_iso());
                self.broadcast_browser_intervention(owner_id, session_id, prev);
            }
            Ok(session_json)
        }

        async fn handle(
            self: Arc<Self>,
            call: PreviewCall,
            cancel: ProcessCancellation,
        ) -> Result<PreviewReply, PreviewFailure> {
            match call.operation {
                PreviewOperation::Session => {
                    let owner_handle = self.owners.lock().await.get(&call.owner_id).cloned();
                    let Some(owner_handle) = owner_handle else {
                        return Ok(PreviewReply::Value(Value::Null));
                    };
                    let mut guard = owner_handle.lock().await;
                    let _ = guard.host.complete_start(&call.session_id).await;
                    guard.sync_session(&call.session_id);
                    drop(guard);
                    Ok(PreviewReply::Value(
                        self.session_with_events(
                            &owner_handle,
                            &call.session_id,
                            Some(&call.owner_id),
                        )
                        .await,
                    ))
                }
                PreviewOperation::ToolSession => Ok(self
                    .tool_capture(&call.owner_id, &call.session_id, None)
                    .await),
                PreviewOperation::ToolInspect { screenshot } => Ok(self
                    .tool_capture(&call.owner_id, &call.session_id, Some(screenshot))
                    .await),
                PreviewOperation::Logs { since_id } => {
                    let owner_handle = self.owner(&call.owner_id).await?;
                    let mut guard = owner_handle.lock().await;
                    let _ = guard.host.complete_start(&call.session_id).await;
                    guard.sync_session(&call.session_id);
                    Ok(PreviewReply::Value(
                        guard.logs_json(&call.session_id, since_id),
                    ))
                }
                PreviewOperation::Start {
                    project_root,
                    target,
                    command,
                    port,
                    framework_hint,
                } => {
                    let port = match port {
                        None => None,
                        Some(p)
                            if p.is_finite()
                                && (1.0..=65535.0).contains(&p)
                                && p.fract() == 0.0 =>
                        {
                            Some(p as u16)
                        }
                        Some(_) => return Err(PreviewFailure::InvalidDestination),
                    };
                    self.start_with_params(
                        call.owner_id,
                        call.session_id,
                        StartParams {
                            project_root,
                            target,
                            command,
                            port,
                            framework_hint,
                            shared_with_agent: false,
                        },
                        StartKind::Explicit,
                        cancel,
                    )
                    .await
                }
                PreviewOperation::Restart => {
                    self.restart(call.owner_id, call.session_id, cancel).await
                }
                PreviewOperation::Share { shared_with_agent } => {
                    let owner_handle = self.owner(&call.owner_id).await?;
                    let mut guard = owner_handle.lock().await;
                    let updated_at = now_iso();
                    let mut changed =
                        guard.update_sharing(&call.session_id, shared_with_agent, &updated_at);
                    let browser = {
                        let mut browsers = self.browsers.lock().unwrap_or_else(|e| e.into_inner());
                        let browser = browsers
                            .get_mut(&call.session_id)
                            .filter(|browser| browser.owner_id == call.owner_id);
                        browser.map(|browser| {
                            if browser.shared_with_agent != shared_with_agent {
                                browser.shared_with_agent = shared_with_agent;
                                browser.control_revision += 1;
                                browser.updated_at = updated_at;
                                changed = true;
                            }
                            browser.clone()
                        })
                    };
                    // Publish immediately under the owner lock. Waiting on the
                    // browser worker here can deadlock the action being revoked.
                    let mut session = guard.session_json(&call.session_id, browser.as_ref());
                    // The cached list predates this share request. Recheck the
                    // owner's privacy setting without waiting on the browser.
                    if session["status"] == "ready"
                        && self.capture_allowed(&call.owner_id, &call.session_id).await
                        && let Some(state) = guard.host.state(&call.session_id)
                        && guard
                            .host
                            .ready_origin(&call.session_id, state.generation)
                            .is_some_and(|origin| origin.is_current())
                        && let Some(ManagedViewer::Ready { lease, .. }) = guard
                            .meta
                            .get(&call.session_id)
                            .and_then(|meta| meta.managed_viewer.as_ref())
                        && lease.is_open()
                        && guard
                            .meta
                            .get(&call.session_id)
                            .is_some_and(|meta| meta.last_start.is_some())
                    {
                        session["browserEvents"] = Value::Array(lease.metrics().last_events());
                    }
                    if changed {
                        self.broadcast(&call.owner_id, &call.session_id, session.clone());
                    }
                    Ok(PreviewReply::Value(session))
                }
                PreviewOperation::Reopen { url, project_path } => {
                    if !url.split_once("://").is_some_and(|(scheme, _)| {
                        scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")
                    }) {
                        return Err(PreviewFailure::InvalidDestination);
                    }
                    let validated = validate_browser_url(&url)
                        .map_err(|_| PreviewFailure::InvalidDestination)?;
                    let owner_handle = self.owner(&call.owner_id).await?;
                    let superseded = {
                        let mut guard = owner_handle.lock().await;
                        guard.sync_session(&call.session_id);
                        let browser = self.get_browser(&call.owner_id, &call.session_id);
                        let session = guard.session_json(&call.session_id, browser.as_ref());
                        if session["status"] == "ready" {
                            return Ok(PreviewReply::Value(session));
                        }
                        guard.begin_reopen(&call.session_id)
                    };
                    let browser_id = format!("browser-{}", uuid::Uuid::new_v4());
                    let (snap, lease, configured_debugger) = tokio::select! {
                        biased;
                        _ = self.closed.wait_cancelled() => return Ok(PreviewReply::Value(Value::Null)),
                        _ = superseded.wait_cancelled() => return Ok(PreviewReply::Value(Value::Null)),
                        _ = cancel.wait_cancelled() => return Ok(PreviewReply::Value(Value::Null)),
                        result = async {
                            if let Some(launch) = &self.standalone_source {
                                let (lease, mut page) = launch(StandaloneBrowserRequest {
                                    owner: call.owner_id.clone(), session: call.session_id.clone(),
                                    browser_id: browser_id.clone(), url: validated.clone(),
                                }).await?;
                                page.url = confirmed_document_url(&validated, &page.url)?;
                                Ok::<_, PreviewFailure>((page, Some(lease), None))
                            } else {
                                let page = fetch_page(&validated).await.map_err(|_| PreviewFailure::Failed)?;
                                Ok((page, None, resolve_configured_cdp().await))
                            }
                        } => result?,
                    };
                    let now = now_iso();
                    let intervention = snap.intervention_reason.map(|reason| {
                        json!({
                            "id": format!("intervention-{}", uuid::Uuid::new_v4()),
                            "sessionId": call.session_id,
                            "browserId": browser_id,
                            "reason": reason,
                            "url": snap.url,
                            "status": "waiting",
                            "createdAt": now,
                        })
                    });
                    let record = BrowserSessionRecord {
                        owner_id: call.owner_id.clone(),
                        session_id: call.session_id.clone(),
                        project_root: project_path,
                        browser_id,
                        revision: 1,
                        control_revision: 0,
                        shared_with_agent: false,
                        history: vec![snap.url],
                        history_index: 0,
                        title: snap.title,
                        text: snap.text,
                        elements: snap.elements,
                        status_code: snap.status_code,
                        backend: None,
                        configured_debugger,
                        intervention,
                        created_at: now.clone(),
                        updated_at: now,
                    };
                    let session = self
                        .apply_browser_navigation(
                            &call.owner_id,
                            &call.session_id,
                            record,
                            BrowserUpdate::Reopen {
                                superseded: &superseded,
                                cancel: &cancel,
                                requested_url: &validated,
                                lease: lease.map(Box::new),
                            },
                        )
                        .await?;
                    Ok(PreviewReply::Value(session))
                }
                PreviewOperation::Navigate { url } => {
                    if let Some(session) = self
                        .change_managed_page(
                            &call.owner_id,
                            &call.session_id,
                            ManagedPageRequest::Navigate(&url),
                            &cancel,
                        )
                        .await?
                    {
                        return Ok(PreviewReply::Value(session));
                    }
                    let Some(mut record) =
                        self.browser_for_snapshot_navigation(&call.owner_id, &call.session_id)?
                    else {
                        return Ok(PreviewReply::Value(Value::Null));
                    };
                    let validated =
                        validate_browser_url(&url).map_err(PreviewFailure::NavigateMessage)?;
                    let snap = fetch_page(&validated)
                        .await
                        .map_err(PreviewFailure::NavigateMessage)?;
                    let expected_revision = record.revision;
                    record.history.truncate(record.history_index + 1);
                    record.history.push(validated.clone());
                    record.history_index = record.history.len() - 1;
                    record.revision += 1;
                    record.title = snap.title;
                    record.text = snap.text;
                    record.elements = snap.elements;
                    record.status_code = snap.status_code;
                    let now = now_iso();
                    record.updated_at = now.clone();
                    record.intervention = snap.intervention_reason.map(|reason| {
                        json!({
                            "id": format!("intervention-{}", uuid::Uuid::new_v4()),
                            "sessionId": call.session_id,
                            "browserId": record.browser_id,
                            "reason": reason,
                            "url": validated,
                            "status": "waiting",
                            "createdAt": now,
                        })
                    });
                    let session = self
                        .apply_browser_navigation(
                            &call.owner_id,
                            &call.session_id,
                            record,
                            BrowserUpdate::Revision(expected_revision),
                        )
                        .await?;
                    Ok(PreviewReply::Value(session))
                }
                PreviewOperation::History { direction } => {
                    if let Some(session) = self
                        .change_managed_page(
                            &call.owner_id,
                            &call.session_id,
                            ManagedPageRequest::History(direction),
                            &cancel,
                        )
                        .await?
                    {
                        return Ok(PreviewReply::Value(session));
                    }
                    let Some(mut record) =
                        self.browser_for_snapshot_navigation(&call.owner_id, &call.session_id)?
                    else {
                        return Ok(PreviewReply::Value(Value::Null));
                    };
                    let next_index = match direction {
                        HistoryDirection::Back => {
                            if record.history_index == 0 {
                                return Err(PreviewFailure::HistoryMessage(
                                    "No previous page in browser history.".into(),
                                ));
                            }
                            record.history_index - 1
                        }
                        HistoryDirection::Forward => {
                            if record.history_index + 1 >= record.history.len() {
                                return Err(PreviewFailure::HistoryMessage(
                                    "No next page in browser history.".into(),
                                ));
                            }
                            record.history_index + 1
                        }
                    };
                    let target_url = record.history[next_index].clone();
                    // Re-validate before the server-side re-fetch: history
                    // entries were validated when pushed, but a record
                    // restored from persisted state must not be able to
                    // smuggle a blocked literal past the SSRF guard.
                    let target_url = validate_browser_url(&target_url)
                        .map_err(PreviewFailure::HistoryMessage)?;
                    let snap = fetch_page(&target_url)
                        .await
                        .map_err(PreviewFailure::HistoryMessage)?;
                    let expected_revision = record.revision;
                    record.history_index = next_index;
                    record.revision += 1;
                    record.title = snap.title;
                    record.text = snap.text;
                    record.elements = snap.elements;
                    record.status_code = snap.status_code;
                    let now = now_iso();
                    record.updated_at = now.clone();
                    record.intervention = snap.intervention_reason.map(|reason| {
                        json!({
                            "id": format!("intervention-{}", uuid::Uuid::new_v4()),
                            "sessionId": call.session_id,
                            "browserId": record.browser_id,
                            "reason": reason,
                            "url": target_url,
                            "status": "waiting",
                            "createdAt": now,
                        })
                    });
                    let session = self
                        .apply_browser_navigation(
                            &call.owner_id,
                            &call.session_id,
                            record,
                            BrowserUpdate::Revision(expected_revision),
                        )
                        .await?;
                    Ok(PreviewReply::Value(session))
                }
                PreviewOperation::Reload => {
                    if let Some(session) = self
                        .change_managed_page(
                            &call.owner_id,
                            &call.session_id,
                            ManagedPageRequest::Reload,
                            &cancel,
                        )
                        .await?
                    {
                        return Ok(PreviewReply::Value(session));
                    }
                    let Some(mut record) =
                        self.browser_for_snapshot_navigation(&call.owner_id, &call.session_id)?
                    else {
                        return Ok(PreviewReply::Value(Value::Null));
                    };
                    let target_url = record.current_url().to_owned();
                    // Same re-validation as the history path (see above).
                    let target_url =
                        validate_browser_url(&target_url).map_err(PreviewFailure::ReloadMessage)?;
                    let snap = fetch_page(&target_url)
                        .await
                        .map_err(PreviewFailure::ReloadMessage)?;
                    let expected_revision = record.revision;
                    record.revision += 1;
                    record.title = snap.title;
                    record.text = snap.text;
                    record.elements = snap.elements;
                    record.status_code = snap.status_code;
                    let now = now_iso();
                    record.updated_at = now.clone();
                    record.intervention = snap.intervention_reason.map(|reason| {
                        json!({
                            "id": format!("intervention-{}", uuid::Uuid::new_v4()),
                            "sessionId": call.session_id,
                            "browserId": record.browser_id,
                            "reason": reason,
                            "url": target_url,
                            "status": "waiting",
                            "createdAt": now,
                        })
                    });
                    let session = self
                        .apply_browser_navigation(
                            &call.owner_id,
                            &call.session_id,
                            record,
                            BrowserUpdate::Revision(expected_revision),
                        )
                        .await?;
                    Ok(PreviewReply::Value(session))
                }
                PreviewOperation::Inspect { selector } => {
                    if !self.capture_allowed(&call.owner_id, &call.session_id).await {
                        return Ok(PreviewReply::Suppressed);
                    }
                    if let Some(inspection) = self
                        .inspect_managed_page(
                            &call.owner_id,
                            &call.session_id,
                            selector.clone(),
                            true,
                        )
                        .await
                    {
                        if !self.capture_allowed(&call.owner_id, &call.session_id).await {
                            return Ok(PreviewReply::Suppressed);
                        }
                        return Ok(PreviewReply::Value(inspection));
                    }
                    let Some(record) = self.get_browser(&call.owner_id, &call.session_id) else {
                        return Ok(PreviewReply::Value(Value::Null));
                    };
                    if record.backend_stopped() {
                        return Ok(PreviewReply::Value(Value::Null));
                    }
                    // A request owns only a channel sender. The owner can still
                    // drop the binding and stop the worker while we await the page.
                    let inspections = record
                        .binding()
                        .and_then(|binding| binding.inspections.clone());
                    if let Some(inspections) = inspections {
                        let selected = selector
                            .as_ref()
                            .filter(|value| {
                                !crate::text::js_trim(value).is_empty()
                                    && value.encode_utf16().count() <= 4096
                            })
                            .cloned();
                        let (reply, result) = tokio::sync::oneshot::channel();
                        let inspection = tokio::select! {
                            biased;
                            _ = cancel.wait_cancelled() => None,
                            _ = self.closed.wait_cancelled() => None,
                            inspection = async {
                                inspections.send(StandaloneInspection { selector: selected, reply }).await.ok()?;
                                result.await.ok().flatten()
                            } => inspection,
                        };
                        let Some(inspection) = inspection else {
                            return Ok(PreviewReply::Value(Value::Null));
                        };
                        let Some(owner) = self.owners.lock().await.get(&call.owner_id).cloned()
                        else {
                            return Ok(PreviewReply::Value(Value::Null));
                        };
                        let _owner = owner.lock().await;
                        if !self.capture_allowed(&call.owner_id, &call.session_id).await {
                            return Ok(PreviewReply::Suppressed);
                        }
                        let current = self.get_browser(&call.owner_id, &call.session_id);
                        if cancel.is_cancelled()
                            || self.closed.is_cancelled()
                            || !current.is_some_and(|current| {
                                current.browser_id == record.browser_id
                                    && current.revision == record.revision
                                    && current.control_revision == record.control_revision
                                    && current.binding().is_some()
                            })
                        {
                            return Ok(PreviewReply::Value(Value::Null));
                        }
                        let title = inspection["page"]["title"].clone();
                        let text: String = inspection["page"]["text"]
                            .as_str()
                            .unwrap_or_default()
                            .chars()
                            .take(4000)
                            .collect();
                        let elements: Vec<Value> = inspection["page"]["elements"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter(|item| item.is_object())
                            .take(64)
                            .cloned()
                            .collect();
                        let mut result = preview_inspection(
                            record.standalone_preview_json(),
                            Some(inspection),
                            None,
                        );
                        result["title"] = title;
                        result["statusCode"] = json!(record.status_code);
                        result["selector"] = json!(selector);
                        result["text"] = json!(text);
                        result["elements"] = json!(elements);
                        result["capturedAt"] = json!(now_iso());
                        return Ok(PreviewReply::Value(result));
                    }
                    let elements: Vec<Value> = match selector.as_deref() {
                        Some(sel) if !crate::text::js_trim(sel).is_empty() => record
                            .elements
                            .iter()
                            .filter(|el| snapshot_element_matches_selector(el, sel))
                            .cloned()
                            .collect(),
                        _ => record.elements.clone(),
                    };
                    let mut inspection =
                        preview_inspection(record.standalone_preview_json(), None, None);
                    // Preserve the parsed HTTP snapshot fields for existing clients.
                    inspection["title"] = json!(record.title);
                    inspection["statusCode"] = json!(record.status_code);
                    inspection["selector"] = json!(selector);
                    inspection["text"] = json!(record.text);
                    inspection["elements"] = json!(elements);
                    inspection["capturedAt"] = json!(now_iso());
                    Ok(PreviewReply::Value(inspection))
                }
                PreviewOperation::Screenshot => {
                    if !self.capture_allowed(&call.owner_id, &call.session_id).await {
                        return Ok(PreviewReply::Suppressed);
                    }
                    let screenshot = self
                        .managed_screenshot(&call.owner_id, &call.session_id)
                        .await;
                    if !self.capture_allowed(&call.owner_id, &call.session_id).await {
                        return Ok(PreviewReply::Suppressed);
                    }
                    Ok(PreviewReply::Value(json!(screenshot)))
                }
                PreviewOperation::Stop | PreviewOperation::ToolStop => {
                    let owner_handle = self.owner(&call.owner_id).await?;
                    let mut guard = owner_handle.lock().await;
                    if matches!(call.operation, PreviewOperation::ToolStop)
                        && guard
                            .meta
                            .get(&call.session_id)
                            .is_some_and(|meta| meta.last_start.is_none())
                        && (guard
                            .host
                            .state(&call.session_id)
                            .is_none_or(|state| !state.shared_with_agent)
                            || !self.capture_allowed(&call.owner_id, &call.session_id).await)
                    {
                        return Ok(PreviewReply::Suppressed);
                    }
                    let cancelled_reopen = guard.cancel_reopen(&call.session_id);
                    let cancelled_restart = guard.cancel_restart(&call.session_id);
                    let removed_browser = {
                        let mut map = self.browsers.lock().unwrap_or_else(|e| e.into_inner());
                        match map.get(&call.session_id) {
                            Some(rec) if rec.owner_id == call.owner_id => {
                                map.remove(&call.session_id)
                            }
                            _ => None,
                        }
                    };
                    if let Some(rec) = &removed_browser {
                        guard.standalone.remove(&call.session_id);
                        self.broadcast_browser_session(
                            &call.owner_id,
                            &call.session_id,
                            json!({
                                "id": rec.browser_id,
                                "sessionId": call.session_id,
                                "status": "stopped",
                                "updatedAt": now_iso(),
                            }),
                        );
                    }
                    let shared = guard
                        .host
                        .state(&call.session_id)
                        .map(|state| state.shared_with_agent);
                    let had_process = shared.is_some();
                    if !had_process {
                        if let Some(rec) = removed_browser {
                            self.broadcast(
                                &call.owner_id,
                                &call.session_id,
                                json!({
                                    "id": call.session_id,
                                    "sessionId": call.session_id,
                                    "projectRoot": rec.project_root,
                                    "mode": "local",
                                    "status": "stopped",
                                    "url": Value::Null,
                                    "browserId": Value::Null,
                                    "remoteBrowser": Value::Null,
                                    "updatedAt": now_iso(),
                                }),
                            );
                            return Ok(PreviewReply::Value(json!(true)));
                        }
                        return Ok(PreviewReply::Value(json!(
                            cancelled_reopen || cancelled_restart
                        )));
                    }
                    guard.unregister_port(&call.session_id);
                    let viewer = guard.remove_viewer(&call.session_id);
                    let stopped_origin = guard.host.stop(&call.session_id).await;
                    if let Some(lease) = viewer {
                        lease.stop().await.map_err(|_| PreviewFailure::Failed)?;
                    }
                    stopped_origin.map_err(|_| PreviewFailure::Failed)?;
                    let stopped = guard.meta.remove(&call.session_id).map(|meta| {
                        json!({
                            "id": call.session_id,
                            "sessionId": call.session_id,
                            "projectRoot": meta.project_root,
                            "mode": "local",
                            "status": "stopped",
                            "target": meta.target,
                            "command": meta.command,
                            "port": Value::Null,
                            "url": Value::Null,
                            "browserId": Value::Null,
                            "sharedWithAgent": shared,
                            "processId": Value::Null,
                            "containerId": Value::Null,
                            "logs": [],
                            "browserEvents": [],
                            "metrics": Value::Null,
                            "remoteBrowser": Value::Null,
                            "lastError": Value::Null,
                            "createdAt": meta.created_at,
                            "updatedAt": now_iso(),
                        })
                    });
                    if let Some(stopped) = stopped {
                        self.broadcast(&call.owner_id, &call.session_id, stopped);
                    }
                    Ok(PreviewReply::Value(json!(true)))
                }
            }
        }
    }

    pub fn preview_routes_with_host(
        auth: AuthState,
        consent: ConsentManager,
        preview_ports: PreviewPortRegistry,
        live_view_ports: PreviewPortRegistry,
        ws_hub: Arc<Mutex<Option<Arc<WsHub>>>>,
        managed: Option<ManagedPreviewConfig>,
    ) -> (PreviewRoutes, Arc<dyn DevToolsHost>, Arc<PreviewRuntime>) {
        // With a managed Docker config, standalone reopen launches the
        // isolated preview browser through the production producer. Without
        // one there is no launch authority to bind, so the mount keeps the
        // legacy snapshot-only path.
        let standalone_source = managed.as_ref().and_then(|config| {
            let (docker, launcher) = config.docker.as_ref()?;
            Some(standalone_producer(
                config.state_dir.clone(),
                launcher.clone(),
                docker.clone(),
                auth.clone(),
            ))
        });
        preview_routes_with_standalone_host(
            auth,
            consent,
            preview_ports,
            live_view_ports,
            ws_hub,
            managed,
            standalone_source,
        )
    }

    pub(crate) fn preview_routes_with_standalone_host(
        auth: AuthState,
        consent: ConsentManager,
        preview_ports: PreviewPortRegistry,
        live_view_ports: PreviewPortRegistry,
        ws_hub: Arc<Mutex<Option<Arc<WsHub>>>>,
        managed: Option<ManagedPreviewConfig>,
        standalone_source: Option<StandaloneBrowserSource>,
    ) -> (PreviewRoutes, Arc<dyn DevToolsHost>, Arc<PreviewRuntime>) {
        let filesystem = BlockingLane::new(NonZeroU16::new(4).expect("nonzero"));
        let scope = LocalPreviewScope::new(auth.clone(), filesystem);
        let authority = scope.launch_authority(consent);
        let runner = Arc::new(LocalPreviewRunner::new(
            ProcessPool::new(NonZeroU16::new(MAX_CONCURRENT_PROCESSES).expect("nonzero")),
            authority,
        ));
        let browsers = Arc::new(Mutex::new(HashMap::new()));
        let host: Arc<dyn DevToolsHost> = Arc::new(PreviewBrowserHost {
            browsers: browsers.clone(),
        });
        let runtime = Arc::new(PreviewRuntime {
            auth: auth.clone(),
            scope,
            runner,
            preview_ports,
            live_view_ports,
            ws_hub,
            owners: AsyncMutex::new(HashMap::new()),
            managed,
            closed: ProcessCancellation::default(),
            browser_admission: RwLock::new(()),
            standalone_source,
            browsers,
        });
        let route_runtime = runtime.clone();
        let port: PreviewPort = Arc::new(move |call, cancel| {
            let runtime = route_runtime.clone();
            Box::pin(async move { runtime.handle(call, cancel).await })
        });
        (PreviewRoutes::new(auth).with_port(port), host, runtime)
    }

    fn browser_event_cursor(events: &[Value]) -> Option<u64> {
        events.last()?["id"].as_u64()
    }

    fn now_iso() -> String {
        chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
    }

    #[cfg(test)]
    mod standalone_recovery_tests {
        use super::*;
        use crate::{
            security::http_auth::{AuthUser, sign_auth_token},
            services::users::UserService,
        };
        use axum::{
            Router,
            body::{Body, to_bytes},
            http::Request,
            routing::get,
        };
        use std::collections::VecDeque;
        use tokio::sync::oneshot;
        use tower::ServiceExt;

        async fn call(routes: &Router, token: &str, url: Option<&str>, expected: u16) -> Value {
            let req = match url {
                Some(url) => Request::post("/api/preview/reopen")
                    .header("authorization", format!("Bearer {token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"sessionId": "recovery", "url": url}).to_string(),
                    )),
                None => Request::get("/api/preview/session/recovery")
                    .header("authorization", format!("Bearer {token}"))
                    .body(Body::empty()),
            }
            .unwrap();
            let response = routes.clone().oneshot(req).await.unwrap();
            assert_eq!(response.status().as_u16(), expected);
            serde_json::from_slice(&to_bytes(response.into_body(), 65536).await.unwrap()).unwrap()
        }

        async fn check_page_controls(router: &Router, token: &str, url: &str, expected: u16) {
            for (action, body) in [
                ("navigate", json!({"sessionId":"recovery", "url":url})),
                ("reload", json!({"sessionId":"recovery"})),
                (
                    "history",
                    json!({"sessionId":"recovery", "direction":"back"}),
                ),
                (
                    "history",
                    json!({"sessionId":"recovery", "direction":"forward"}),
                ),
            ] {
                let request = Request::post(format!("/api/preview/{action}"))
                    .header("authorization", format!("Bearer {token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap();
                let response = router.clone().oneshot(request).await.unwrap();
                assert_eq!(response.status().as_u16(), expected, "{action}");
            }
        }

        #[test]
        fn loopback_cdp_endpoint_accepts_ipv6_loopback() {
            assert!(!is_loopback_cdp_endpoint("http://[::2]:9222"));
            assert!(!is_loopback_cdp_endpoint("http://[::ffff:127.0.0.1]:9222"));
            assert!(is_loopback_cdp_endpoint("http://[::1]:9222"));
            assert!(is_loopback_cdp_endpoint("http://127.0.0.1:9222"));
            assert!(is_loopback_cdp_endpoint("http://localhost:9222"));
            assert!(!is_loopback_cdp_endpoint("http://192.168.1.20:9222"));
            assert!(!is_loopback_cdp_endpoint(
                "http://host.docker.internal:9222"
            ));
            assert!(!is_loopback_cdp_endpoint("not-a-url"));
        }

        #[test]
        fn confirmed_page_stays_within_reopen_origin() {
            let from = "https://example.test/a";
            assert_eq!(
                confirmed_document_url(from, "https://example.test/b#c").unwrap(),
                "https://example.test/b#c"
            );
            for landed in [
                "https://other.test/",
                "http://example.test/",
                "https://example.test:444/",
                "https://user@example.test/b",
                "about:blank",
                "https://example.test/a\nb",
            ] {
                assert!(confirmed_document_url(from, landed).is_err());
            }
        }

        #[tokio::test]
        async fn standalone_reopen_preserves_stopped_instance_through_failed_retry() {
            let db = rusqlite::Connection::open_in_memory().unwrap();
            crate::db::migrate_database(&db).unwrap();
            let owner = UserService::new(&db)
                .create_user_with_hash("recovery-owner", "fixture")
                .unwrap();
            let other = UserService::new(&db)
                .create_user_with_hash("recovery-other", "fixture")
                .unwrap();
            db.execute("INSERT INTO sessions (id, user_id, created_at, last_active_at, status) VALUES ('recovery', ?1, 'now', 'now', 'active')", [&owner.id]).unwrap();
            let secret = "standalone-recovery-test-signing-secret";
            let token = |user: &crate::services::users::UserRecord| {
                sign_auth_token(
                    &AuthUser {
                        id: user.id.clone(),
                        username: user.username.clone(),
                    },
                    secret,
                )
                .unwrap()
            };
            let owner_token = token(&owner);
            let other_token = token(&other);
            let ctx = crate::security::consent_executor::ToolExecutionContext {
                user_id: owner.id.clone(),
                session_id: "recovery".into(),
                action_id: "first-open".into(),
                project_root: ".".into(),
                origin: crate::security::consent_executor::ExecutionOrigin::Agent,
                runtime_mode: crate::security::consent_executor::RuntimeMode::Guarded,
                cancellation: Default::default(),
                on_output: None,
                on_nested_event: None,
            };
            let auth = AuthState::new(db, secret.into()).unwrap();
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}/", listener.local_addr().unwrap());
            let requests = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let hits = requests.clone();
            let page = tokio::spawn(async move {
                axum::serve(
                    listener,
                    Router::new().fallback(get(move || {
                        hits.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        async { "independent HTTP response" }
                    })),
                )
                .await
                .unwrap();
            });

            let (first_backend, first_lifetime) = watch::channel(());
            let (_replacement_backend, replacement_lifetime) = watch::channel(());
            let (first_stop, mut first_stopped) = oneshot::channel();
            let (replacement_stop, mut replacement_stopped) = oneshot::channel();
            use crate::security::sandbox_manager::IsolatedPreviewBrowser;
            let first_viewer = IsolatedPreviewBrowser::for_viewer_test().await;
            let replacement_viewer = IsolatedPreviewBrowser::for_viewer_test().await;
            let (_missing_backend, missing_lifetime) = watch::channel(());
            let (missing_stop, mut missing_stopped) = oneshot::channel();
            let launches = Mutex::new(VecDeque::from([
                Some((first_lifetime, first_stop, Some(first_viewer.rfb_access()))),
                None,
                Some((missing_lifetime, missing_stop, None)),
                Some((
                    replacement_lifetime,
                    replacement_stop,
                    Some(replacement_viewer.rfb_access()),
                )),
            ]));
            let (entered, entered_rx) = oneshot::channel();
            let (release, release_rx) = oneshot::channel();
            let first_launch_gate = Mutex::new(Some((entered, release_rx)));
            let expected_url = url.clone();
            let expected_owner = owner.id.clone();
            let launch: StandaloneBrowserSource = Arc::new(move |request| {
                assert_eq!(request.owner, expected_owner);
                assert_eq!(request.session, "recovery");
                assert_eq!(request.url, expected_url);
                let next = launches
                    .lock()
                    .unwrap()
                    .pop_front()
                    .expect("unexpected extra launch");
                let gate = first_launch_gate.lock().unwrap().take();
                Box::pin(async move {
                    if let Some((entered, release)) = gate {
                        entered.send(()).unwrap();
                        release.await.unwrap();
                    }
                    let (lifetime, stop, viewer) = next.ok_or(PreviewFailure::Failed)?;
                    let page = PageSnapshot {
                        url: format!("{}landed?q=1#ready", request.url),
                        title: "Landed document".to_owned(),
                        text: "Rendered content".to_owned(),
                        status_code: 200,
                        elements: Vec::new(),
                        intervention_reason: None,
                    };
                    Ok((
                        StandaloneBrowserLease {
                            request,
                            viewer,
                            lifetime,
                            stop,
                            inspections: None,
                        },
                        page,
                    ))
                })
            });
            let (routes, _, runtime) = preview_routes_with_standalone_host(
                auth.clone(),
                ConsentManager::default(),
                Default::default(),
                Default::default(),
                Arc::new(Mutex::new(None)),
                None,
                Some(launch),
            );
            let router = routes.clone().router();
            let replay = || routes.owned_session_snapshot(owner.id.clone(), "recovery".into());
            call(&router, &other_token, Some(&url), 404).await;
            let tools = crate::runtime::browser_tools::BrowserTools::new(
                crate::services::browser_profiles::BrowserProfiles::new(std::path::Path::new(".")),
                auth.worker(),
            );
            tools.attach(&runtime, Default::default());
            let open = || tools.execute("browser.open", json!({}), &ctx);
            let denied = |result: Value| {
                assert_eq!(result["ok"], false);
                assert!(!result.to_string().contains(&url));
            };
            let first = tokio::time::timeout(std::time::Duration::from_secs(5), async {
                let request = call(&router, &owner_token, Some(&url), 200);
                tokio::pin!(request);
                tokio::select! {
                    result = &mut request => panic!("reopen returned before launcher was released: {result}"),
                    entered = entered_rx => entered.unwrap(),
                }
                let agent = open();
                tokio::pin!(agent);
                // A tool may decline immediately or wait for the owner to finish opening.
                let early = futures_util::poll!(&mut agent);
                release.send(()).unwrap();
                let first = request.await;
                denied(match early {
                    std::task::Poll::Ready(result) => result,
                    std::task::Poll::Pending => agent.await,
                });
                first
            }).await.expect("private reopen and overlapping chat open must settle");
            denied(open().await);
            let id = first["session"]["browserId"].as_str().unwrap();
            assert_eq!(first["session"]["status"], "ready");
            let browser = runtime.get_browser(&owner.id, "recovery").unwrap();
            let landed = format!("{url}landed?q=1#ready");
            assert_eq!(browser.browser_json()["url"], landed);
            assert_eq!(browser.browser_json()["title"], "Landed document");
            assert_eq!(browser.text, "Rendered content");
            assert_ne!(first["session"]["url"], landed);
            assert_eq!(
                call(&router, &owner_token, Some(&url), 200).await["session"]["browserId"],
                id
            );
            assert_eq!(replay().await.as_ref(), Some(&first["session"]));
            let next_url = format!("{url}next");
            check_page_controls(&router, &other_token, &next_url, 404).await;
            check_page_controls(&router, &owner_token, &next_url, 503).await;
            let after_controls = runtime.get_browser(&owner.id, "recovery").unwrap();
            assert_eq!(after_controls.browser_json(), browser.browser_json());
            assert_eq!(requests.load(std::sync::atomic::Ordering::SeqCst), 0);
            first_viewer.stop().await.unwrap();
            check_page_controls(&router, &owner_token, &next_url, 404).await;
            let stopped = call(&router, &owner_token, None, 200).await;
            assert_eq!(stopped["session"]["browserId"], id);
            assert_eq!(stopped["session"]["status"], "stopped");
            assert!(stopped["session"]["url"].is_null());
            assert_eq!(replay().await.as_ref(), Some(&stopped["session"]));
            denied(open().await);
            let failure = call(&router, &owner_token, Some(&url), 400).await;
            assert_eq!(failure["error"], "Could not reopen the browser.");
            let after_failure = call(&router, &owner_token, None, 200).await;
            assert_eq!(after_failure["session"]["browserId"], id);
            assert_eq!(after_failure["session"]["status"], "stopped");
            let missing = call(&router, &owner_token, Some(&url), 400).await;
            assert_eq!(missing["error"], failure["error"]);
            assert_eq!(
                missing_stopped.try_recv(),
                Err(oneshot::error::TryRecvError::Closed)
            );
            assert_eq!(replay().await.as_ref(), Some(&stopped["session"]));
            drop(first_backend);
            let replacement = call(&router, &owner_token, Some(&url), 200).await;
            let replacement_id = replacement["session"]["browserId"].as_str().unwrap();
            assert_ne!(replacement_id, id);
            assert_eq!(replacement["session"]["status"], "ready");
            for session in [&first["session"], &replacement["session"]] {
                let remote = &session["remoteBrowser"];
                assert!(remote["novncPort"].as_u64().unwrap() > u64::from(u16::MAX));
                assert_eq!(session["url"], remote["novncUrl"]);
            }
            assert_ne!(first["session"]["url"], replacement["session"]["url"]);
            assert_eq!(replay().await.as_ref(), Some(&replacement["session"]));
            assert_ne!(
                first_stopped.try_recv(),
                Err(oneshot::error::TryRecvError::Empty)
            );
            assert_eq!(
                replacement_stopped.try_recv(),
                Err(oneshot::error::TryRecvError::Empty)
            );
            assert!(
                routes
                    .owned_session_snapshot(other.id.clone(), "recovery".into())
                    .await
                    .is_none()
            );
            let handle = runtime.owner(&owner.id).await.unwrap();
            let guard = handle.lock().await;
            let operation = |operation| {
                runtime.clone().handle(
                    PreviewCall {
                        owner_id: owner.id.clone(),
                        session_id: "recovery".into(),
                        operation,
                    },
                    ProcessCancellation::default(),
                )
            };
            let read = operation(PreviewOperation::Session);
            let stop = operation(PreviewOperation::Stop);
            tokio::pin!(read, stop);
            // Queue the stop between initial session synchronization and event sampling.
            assert!(futures_util::poll!(&mut read).is_pending());
            assert!(futures_util::poll!(&mut stop).is_pending());
            drop(guard);
            let (stopped, snapshot) = tokio::join!(biased; stop, read);
            assert!(matches!(stopped.unwrap(), PreviewReply::Value(value) if value == true));
            assert!(matches!(snapshot.unwrap(), PreviewReply::Value(value) if value.is_null()));
            assert!(replay().await.is_none());
            runtime.shutdown().await;
            assert_ne!(
                replacement_stopped.try_recv(),
                Err(oneshot::error::TryRecvError::Empty)
            );
            replacement_viewer.stop().await.unwrap();
            assert_eq!(requests.load(std::sync::atomic::Ordering::SeqCst), 0);
            page.abort();
            auth.shutdown().await.unwrap();
        }
    }

    fn status_str(status: PreviewStatus) -> &'static str {
        match status {
            PreviewStatus::Starting => "starting",
            PreviewStatus::Ready => "ready",
            PreviewStatus::Stopping | PreviewStatus::Stopped => "stopped",
            PreviewStatus::Error => "error",
        }
    }

    fn stream_str(stream: PreviewLogStream) -> &'static str {
        match stream {
            PreviewLogStream::Stdout => "stdout",
            PreviewLogStream::Stderr => "stderr",
            PreviewLogStream::System => "system",
        }
    }

    fn snapshot_element_matches_selector(element: &Value, selector: &str) -> bool {
        // Unicode lowercase like TS target matching (`toLowerCase`), not
        // ASCII-only: a `#CAFÉ` selector must find the `café-menu` id.
        let needle = crate::text::js_trim(selector)
            .trim_start_matches('#')
            .to_lowercase();
        element["tag"]
            .as_str()
            .is_some_and(|tag| tag.eq_ignore_ascii_case(&needle))
            || element["id"]
                .as_str()
                .is_some_and(|id| id.to_lowercase().contains(&needle))
            || element["text"]
                .as_str()
                .is_some_and(|text| text.to_lowercase().contains(&needle))
    }

    #[test]
    fn snapshot_selector_match_lowercases_unicode() {
        let element = json!({"tag": "div", "id": "café-menu", "text": "Σύνοψη"});
        assert!(snapshot_element_matches_selector(&element, "#CAFÉ"));
        assert!(snapshot_element_matches_selector(&element, "σύνοψη"));
        assert!(snapshot_element_matches_selector(&element, "DIV"));
        assert!(!snapshot_element_matches_selector(&element, "missing"));
    }

    fn preview_inspection(
        mut session: Value,
        inspection: Option<Value>,
        screenshot: Option<String>,
    ) -> Value {
        let mut inspection = inspection.unwrap_or(Value::Null);
        let page = inspection["page"].take();
        let snapshot = page.is_object().then(|| format_inspection_snapshot(&page));
        json!({
            "status": session["status"].take(),
            "url": session["url"].take(),
            "browserEvents": session["browserEvents"].take(),
            "metrics": session["metrics"].take(),
            "logs": session["logs"].take(),
            "screenshot": screenshot,
            "page": page,
            "snapshot": snapshot,
            "target": inspection["target"].take(),
        })
    }

    fn format_inspection_snapshot(page: &Value) -> String {
        // TS `formatInspectionSnapshot` (preview.ts:778) truthiness-checks
        // title/active/dialog fields without trimming them; only the
        // body text is trimmed. Whitespace-only fields therefore survive
        // verbatim instead of collapsing to the fallbacks.
        fn field(value: &Value) -> Option<&str> {
            value.as_str().filter(|value| !value.is_empty())
        }
        fn nullish_str(value: &Value) -> Option<&str> {
            if value.is_null() {
                None
            } else {
                value.as_str()
            }
        }
        let active = &page["activeElement"];
        let active = if !matches!(active, Value::Null | Value::Bool(false)) {
            [
                Some(
                    nullish_str(&active["role"])
                        .or_else(|| nullish_str(&active["tagName"]))
                        .unwrap_or("element"),
                ),
                field(&active["name"]),
                field(&active["selector"]),
            ]
            .into_iter()
            .flatten()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" - ")
        } else {
            "(none)".into()
        };
        let dialogs = page["dialogs"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|dialog| {
                ["title", "name", "selector", "role"]
                    .into_iter()
                    .find_map(|key| field(&dialog[key]))
                    .unwrap_or("dialog")
            })
            .collect::<Vec<_>>();
        let dialogs = if dialogs.is_empty() {
            "(none)".into()
        } else {
            dialogs.join(", ")
        };
        // TS template interpolation: missing url renders "undefined",
        // explicit null renders "null".
        let url = match page.get("url") {
            None => "undefined".to_string(),
            Some(Value::String(text)) => text.clone(),
            Some(value) => crate::services::calendar::js_text(value),
        };
        let text = page["text"]
            .as_str()
            .map(crate::text::js_trim)
            .filter(|value| !value.is_empty());
        crate::text::js_trim(&format!(
            "URL: {url}\nTitle: {}\nActive element: {active}\nDialogs: {dialogs}\n\nText:\n{}",
            field(&page["title"]).unwrap_or("(untitled)"),
            text.unwrap_or("(no textual content)")
        ))
        .to_string()
    }

    #[cfg(test)]
    #[test]
    fn format_inspection_snapshot_matches_ts_truthiness_semantics() {
        // Whitespace-only title survives (TS `||` keeps it); active
        // element parts are not trimmed; empty role falls through the
        // `filter(Boolean)` without substituting tagName (?? semantics).
        let page = json!({
            "url": "https://example.test/",
            "title": "  ",
            "activeElement": {"role": "", "tagName": "button", "name": " Save ", "selector": "#save"},
            "dialogs": [{"title": "", "name": "  ", "role": "dialog"}],
            "text": "  hello world  "
        });
        assert_eq!(
            format_inspection_snapshot(&page),
            "URL: https://example.test/\nTitle:   \nActive element:  Save  - #save\nDialogs:   \n\nText:\nhello world"
        );
        // Missing url interpolates as "undefined"; missing fields fall back.
        assert_eq!(
            format_inspection_snapshot(&json!({"text": "x"})),
            "URL: undefined\nTitle: (untitled)\nActive element: (none)\nDialogs: (none)\n\nText:\nx"
        );
    }

    fn serialize_session(state: &OwnedPreview, meta: Option<&SessionMeta>) -> Value {
        let now = now_iso();
        let logs: Vec<Value> = state
            .logs
            .since(0)
            .into_iter()
            .map(|entry| {
                json!({
                    "id": entry.id,
                    "stream": stream_str(entry.stream),
                    "text": entry.text,
                    "timestamp": entry.timestamp,
                })
            })
            .collect();
        json!({
            "id": state.session_id,
            "sessionId": state.session_id,
            "projectRoot": meta.map(|m| m.project_root.as_str()),
            "mode": "local",
            "status": status_str(state.status),
            "target": meta.and_then(|m| m.target.as_deref()),
            "command": meta.and_then(|m| m.command.as_deref()),
            "port": meta.and_then(|m| m.port),
            "url": meta.and_then(|m| m.url.as_deref()),
            "browserId": Value::Null,
            "sharedWithAgent": state.shared_with_agent,
            "processId": Value::Null,
            "containerId": Value::Null,
            "logs": logs,
            "browserEvents": [],
            "metrics": Value::Null,
            "remoteBrowser": Value::Null,
            "lastError": state.last_error,
            "createdAt": meta.map(|m| m.created_at.as_str()).unwrap_or(&now),
            "updatedAt": meta.map(|m| m.updated_at.as_str()).unwrap_or(&now),
        })
    }
}
