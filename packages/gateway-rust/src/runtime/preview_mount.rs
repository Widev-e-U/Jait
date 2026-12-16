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
            preview_proxy::PreviewPortRegistry,
        },
        security::{
            consent_manager::ConsentManager,
            sandbox_manager::{
                PreviewBrowserLauncher, PreviewInteraction, PreviewPageMetrics, PreviewRfbAccess,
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
        last_start: StartParams,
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
        if url.origin() != origin.url().origin() {
            return Err(PreviewFailure::NavigateMessage(
                "This preview only supports its approved local origin.".into(),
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
        cdp_endpoint: Option<String>,
        cdp_target_id: Option<String>,
        live_view_port: Option<u16>,
        intervention: Option<Value>,
        created_at: String,
        updated_at: String,
    }

    impl BrowserSessionRecord {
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
            let remote = self.live_view_port.map(|port| {
                json!({
                    "novncPort": port,
                    "liveViewUrl": format!("/api/live-view/{port}/websockify"),
                    "focusUrl": format!("/api/live-view/{port}/focus"),
                })
            });
            json!({
                "id": self.browser_id,
                "sessionId": self.session_id,
                "url": self.current_url(),
                "title": self.title,
                "status": "ready",
                "statusCode": self.status_code,
                "revision": self.revision_str(),
                "canGoBack": self.history_index > 0,
                "canGoForward": self.history_index + 1 < self.history.len(),
                "devtoolsAvailable": self.cdp_endpoint.is_some() && self.cdp_target_id.is_some(),
                "remoteBrowser": remote,
                "updatedAt": self.updated_at,
            })
        }

        fn standalone_preview_json(&self) -> Value {
            let remote = self.live_view_port.map(|port| {
                json!({
                    "novncPort": port,
                    "liveViewUrl": format!("/api/live-view/{port}/websockify"),
                    "focusUrl": format!("/api/live-view/{port}/focus"),
                })
            });
            json!({
                "id": self.session_id,
                "sessionId": self.session_id,
                "projectRoot": self.project_root,
                "mode": "local",
                "status": "ready",
                "target": Value::Null,
                "command": Value::Null,
                "port": Value::Null,
                "url": self.current_url(),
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
            Some(DevToolsConnection {
                browser_id: record.browser_id.clone(),
                revision: record.devtools_revision(),
                target_id: record.cdp_target_id.clone()?,
                endpoint: record.cdp_endpoint.clone()?,
            })
        }

        fn is_active(&self, query: &DevToolsActiveQuery<'_>) -> bool {
            let guard = self.browsers.lock().unwrap_or_else(|e| e.into_inner());
            guard.get(query.session_id).is_some_and(|record| {
                !record.shared_with_agent
                    && record.browser_id == query.browser_id
                    && record.devtools_revision() == query.revision
            })
        }
    }

    enum BrowserUpdate<'a> {
        Reopen(&'a ProcessCancellation),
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
                meta.control_revision = meta.control_revision.wrapping_add(1);
                if changed {
                    meta.sharing_revoked.cancel();
                    meta.sharing_revoked = ProcessCancellation::default();
                    if let Some(ManagedViewer::Ready { lease, .. }) = meta.managed_viewer.as_ref() {
                        lease
                            .metrics()
                            .set_network_grant(shared.then(|| meta.sharing_revoked.clone()));
                    }
                    meta.last_start.shared_with_agent = shared;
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
                        let url =
                            format!("/noVNC/vnc_lite.html?path=api/live-view/{handle}/websockify");
                        value["url"] = json!(url);
                        value["remoteBrowser"] = json!({
                            "containerName": "live-view",
                            "novncUrl": url,
                            "novncPort": handle,
                            "vncPort": Value::Null,
                            "startedAt": started_at,
                        });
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
                if let Some(port) = browser.live_view_port {
                    value["remoteBrowser"] = json!({
                        "novncPort": port,
                        "liveViewUrl": format!("/api/live-view/{port}/websockify"),
                        "focusUrl": format!("/api/live-view/{port}/focus"),
                    });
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
        state_dir: PathBuf,
        docker: Arc<LocalPreviewDockerHost>,
        launcher: PreviewBrowserLauncher,
    }

    impl ManagedPreviewConfig {
        pub(crate) fn profile_launcher(
            &self,
        ) -> Arc<dyn crate::routes::browser_profiles::ProfileBrowserLauncher> {
            Arc::new(super::super::preview_docker::DockerProfileLauncher::new(
                self.docker.clone(),
                self.launcher.clone(),
                std::env::var("JAIT_MAX_BROWSER_SANDBOXES").ok().as_deref(),
            ))
        }

        pub(crate) fn new(
            state_dir: &Path,
            executable: &Path,
            socket: &Path,
        ) -> Result<Self, crate::tools::core_io::HostError> {
            let docker = Arc::new(LocalPreviewDockerHost::new(executable, state_dir, socket)?);
            let launcher = PreviewBrowserLauncher::new(docker.clone(), socket)?;
            Ok(Self {
                state_dir: state_dir.to_path_buf(),
                docker,
                launcher,
            })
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

    impl Drop for PreviewRuntime {
        fn drop(&mut self) {
            if let Ok(mut guard) = self.browsers.lock() {
                for (_, rec) in guard.drain() {
                    if let Some(port) = rec.live_view_port {
                        self.live_view_ports.unregister(&rec.owner_id, port);
                    }
                }
            }
        }
    }

    struct PageSnapshot {
        status_code: u16,
        title: String,
        text: String,
        elements: Vec<Value>,
        intervention_reason: Option<String>,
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
        let trimmed = raw.trim();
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
                IpAddr::V6(v6) => v6.is_unspecified(),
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
        let html = String::from_utf8_lossy(&bytes).into_owned();
        let title_re = Regex::new(r"(?is)<title[^>]*>(.*?)</title>").expect("title regex");
        let title = title_re
            .captures(&html)
            .and_then(|c| c.get(1))
            .map(|m| m.as_str().split_whitespace().collect::<Vec<_>>().join(" "))
            .unwrap_or_default();
        let tag_re = Regex::new(r"(?is)<[^>]+>").expect("tag regex");
        let text = tag_re
            .replace_all(&html, " ")
            .split_whitespace()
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
        let mut has_password_input = false;
        for cap in elem_re.captures_iter(&html).take(64) {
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
                        .split_whitespace()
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
            if tag == "input" && input_type.as_deref() == Some("password") {
                has_password_input = true;
            }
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
        } else if has_password_input || html.contains("data-jait-intervention") {
            Some("user_handoff_required".to_owned())
        } else {
            None
        };
        Ok(PageSnapshot {
            status_code,
            title,
            text,
            elements,
            intervention_reason,
        })
    }

    async fn resolve_configured_cdp() -> Option<(String, String)> {
        let raw = std::env::var("JAIT_BROWSER_CDP_URL").ok()?;
        let endpoint = raw.trim().trim_end_matches('/').to_owned();
        if !valid_endpoint(&endpoint) {
            return None;
        }
        let parsed = reqwest::Url::parse(&endpoint).ok()?;
        if !matches!(parsed.host_str(), Some("127.0.0.1" | "localhost" | "[::1]")) {
            return None;
        }
        if let Ok(explicit) = std::env::var("JAIT_BROWSER_CDP_TARGET_ID") {
            let trimmed = explicit.trim();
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

    fn configured_live_view_port() -> Option<u16> {
        std::env::var("JAIT_LIVE_VIEW_PORT")
            .ok()
            .and_then(|v| v.trim().parse::<u16>().ok())
            .filter(|&port| port >= 1)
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
                        .map(|meta| meta.last_start.clone())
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
                        last_start: params,
                        sharing_revoked: ProcessCancellation::default(),
                        control_revision: 0,
                        managed_viewer: self
                            .managed
                            .as_ref()
                            .map(|_| ManagedViewer::Starting(ProcessCancellation::default())),
                    },
                );
                let browser = self.get_browser(&owner_id, &session_id);
                let starting = guard.session_json(&session_id, browser.as_ref());
                self.broadcast(&owner_id, &session_id, starting);
                generation
            };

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
                                drop(guard);
                                let _admitted = runtime.browser_admission.read().await;
                                let launch = runtime
                                    .start_viewer(config, origin, &cancel, &replaced)
                                    .await;
                                if let Some(lease) = &launch {
                                    initial_events = lease.metrics().browser_events().await;
                                }
                                guard = owner_handle.lock().await;
                                if !guard
                                    .host
                                    .state(&session_id)
                                    .is_some_and(|state| state.generation == generation)
                                    || replaced.is_cancelled()
                                    || runtime.closed.is_cancelled()
                                {
                                    return Err(PreviewFailure::Failed);
                                }
                                if cancel.is_cancelled() {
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
        ) -> Option<ManagedPreviewLease> {
            let origin = origin?;
            tokio::select! {
                biased;
                () = self.closed.wait_cancelled() => None,
                () = caller.wait_cancelled() => None,
                () = replaced.wait_cancelled() => None,
                result = ManagedPreviewLease::start(
                    &config.state_dir, &config.launcher, &config.docker, self.auth.worker(), origin,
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
            browser: Option<&BrowserSessionRecord>,
        ) -> Value {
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
                return guard.session_json(session_id, browser);
            };
            drop(guard);
            let events = sampler.browser_events().await;
            let guard = owner.lock().await;
            let mut session = guard.session_json(session_id, browser);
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
                if let PageAction::Screenshot(ctx) | PageAction::RecordFrame(ctx, _) = action {
                    break Sample::Screenshot(
                        PendingScreenshot::capture(&self.scope, &browser, input, ctx).await?,
                    );
                }
                let interaction = match action {
                    PageAction::Click(operation, cancel, original) => {
                        if original.is_cancelled() {
                            return None;
                        }
                        Some(PreviewInteraction {
                            operation: operation.clone(),
                            revoked: original.clone(),
                            cancel: cancel.clone(),
                        })
                    }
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
                    if let PageAction::RecordFrame(_, target) = action {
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
            let max = input["maxElements"].as_u64().unwrap_or(10) as usize;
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
            let data = browser.screenshot().await?;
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
            let selector = selector.filter(|value| !value.is_empty() && value.len() <= 4096);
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
            let Some(config) = &self.managed else { return };
            self.closed.cancel();
            let _closed = self.browser_admission.write().await;
            let owners: Vec<_> = self.owners.lock().await.values().cloned().collect();
            for owner in owners {
                let mut owner = owner.lock().await;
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
            config.docker.drain().await;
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
                let superseded = match update {
                    BrowserUpdate::Reopen(signal) => {
                        signal.is_cancelled() || self.closed.is_cancelled()
                    }
                    BrowserUpdate::Revision(revision) => current.is_none_or(|browser| {
                        browser.browser_id != record.browser_id || browser.revision != revision
                    }),
                };
                if current.is_some_and(|browser| browser.owner_id != owner_id) || superseded {
                    return Ok(Value::Null);
                }
                guard.sync_session(session_id);
                if matches!(update, BrowserUpdate::Reopen(_)) {
                    // Another Reopen may have completed while this request fetched the page.
                    let session = guard.session_json(session_id, current);
                    if session["status"] == "ready" {
                        return Ok(session);
                    }
                    if let Some(browser) = current {
                        record.revision = browser.revision + 1;
                        record.created_at.clone_from(&browser.created_at);
                        if let Some(old_port) = browser.live_view_port
                            && Some(old_port) != record.live_view_port
                        {
                            self.live_view_ports.unregister(owner_id, old_port);
                        }
                    }
                    if let Some(port) = record.live_view_port {
                        self.live_view_ports.register(owner_id, port);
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
                    let browser = self.get_browser(&call.owner_id, &call.session_id);
                    drop(guard);
                    Ok(PreviewReply::Value(
                        self.session_with_events(&owner_handle, &call.session_id, browser.as_ref())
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
                    // Chromium worker here can deadlock the action being revoked.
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
                    let (snap, cdp) = tokio::select! {
                        biased;
                        _ = self.closed.wait_cancelled() => return Ok(PreviewReply::Value(Value::Null)),
                        _ = superseded.wait_cancelled() => return Ok(PreviewReply::Value(Value::Null)),
                        _ = cancel.wait_cancelled() => return Ok(PreviewReply::Value(Value::Null)),
                        result = async {
                            let snap = fetch_page(&validated).await.map_err(|_| PreviewFailure::Failed)?;
                            Ok::<_, PreviewFailure>((snap, resolve_configured_cdp().await))
                        } => result?,
                    };
                    let now = now_iso();
                    let browser_id = format!("browser-{}", uuid::Uuid::new_v4());
                    let intervention = snap.intervention_reason.map(|reason| {
                        json!({
                            "id": format!("intervention-{}", uuid::Uuid::new_v4()),
                            "sessionId": call.session_id,
                            "browserId": browser_id,
                            "reason": reason,
                            "url": validated,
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
                        history: vec![validated],
                        history_index: 0,
                        title: snap.title,
                        text: snap.text,
                        elements: snap.elements,
                        status_code: snap.status_code,
                        cdp_endpoint: cdp.as_ref().map(|(e, _)| e.clone()),
                        cdp_target_id: cdp.as_ref().map(|(_, t)| t.clone()),
                        live_view_port: configured_live_view_port(),
                        intervention,
                        created_at: now.clone(),
                        updated_at: now,
                    };
                    let session = self
                        .apply_browser_navigation(
                            &call.owner_id,
                            &call.session_id,
                            record,
                            BrowserUpdate::Reopen(&superseded),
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
                    let Some(mut record) = self.get_browser(&call.owner_id, &call.session_id)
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
                    let Some(mut record) = self.get_browser(&call.owner_id, &call.session_id)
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
                    let Some(mut record) = self.get_browser(&call.owner_id, &call.session_id)
                    else {
                        return Ok(PreviewReply::Value(Value::Null));
                    };
                    let target_url = record.current_url().to_owned();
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
                    let elements: Vec<Value> = match selector.as_deref() {
                        Some(sel) if !sel.trim().is_empty() => {
                            let needle = sel.trim().trim_start_matches('#').to_ascii_lowercase();
                            record
                                .elements
                                .iter()
                                .filter(|el| {
                                    el["tag"]
                                        .as_str()
                                        .is_some_and(|t| t.eq_ignore_ascii_case(&needle))
                                        || el["id"].as_str().is_some_and(|id| {
                                            id.to_ascii_lowercase().contains(&needle)
                                        })
                                        || el["text"].as_str().is_some_and(|t| {
                                            t.to_ascii_lowercase().contains(&needle)
                                        })
                                })
                                .cloned()
                                .collect()
                        }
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
                PreviewOperation::Stop => {
                    let owner_handle = self.owner(&call.owner_id).await?;
                    let mut guard = owner_handle.lock().await;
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
                        if let Some(port) = rec.live_view_port {
                            self.live_view_ports.unregister(&call.owner_id, port);
                        }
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
                    let had_process = guard.host.state(&call.session_id).is_some();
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
                            "sharedWithAgent": meta.last_start.shared_with_agent,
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
        fn text(value: &Value) -> Option<&str> {
            value
                .as_str()
                .map(str::trim)
                .filter(|value| !value.is_empty())
        }
        let active = &page["activeElement"];
        let active = if active.is_object() {
            [
                text(&active["role"])
                    .or_else(|| text(&active["tagName"]))
                    .or(Some("element")),
                text(&active["name"]),
                text(&active["selector"]),
            ]
            .into_iter()
            .flatten()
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
                    .find_map(|key| text(&dialog[key]))
                    .unwrap_or("dialog")
            })
            .collect::<Vec<_>>();
        let dialogs = if dialogs.is_empty() {
            "(none)".into()
        } else {
            dialogs.join(", ")
        };
        format!(
            "URL: {}\nTitle: {}\nActive element: {active}\nDialogs: {dialogs}\n\nText:\n{}",
            page["url"].as_str().unwrap_or_default(),
            text(&page["title"]).unwrap_or("(untitled)"),
            text(&page["text"]).unwrap_or("(no textual content)")
        )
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
