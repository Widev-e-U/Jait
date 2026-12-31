//! Own an isolated browser and its project or public relay for one authorized origin.
use super::{
    preview_authority::LocalPreviewSessionAuthority, preview_mount::ManagedPreviewConfig,
    preview_origin_relay::PreviewOriginRelay,
};
use crate::{
    db::worker::DatabaseWorker,
    execution::process_runner::ProcessCancellation,
    routes::{
        preview::HistoryDirection,
        preview_proxy::{ManagedLiveViewRegistration, PreviewPortRegistry},
    },
    security::sandbox_manager::{
        PreviewBrowserAuthority, PreviewDockerHost, PreviewInteraction, PreviewNetworkGrant,
        PreviewPageMetrics, PreviewRfbAccess,
    },
    services::preview_host::ReadyPreviewOrigin,
    tools::core_io::HostError,
};
use futures_util::future::BoxFuture;
use std::{sync::Arc, time::Duration};
use tokio::sync::{Mutex, mpsc, oneshot};
use url::Url;

type Result<T> = std::result::Result<T, HostError>;

type NetworkGrant = Arc<std::sync::Mutex<Option<Arc<PreviewNetworkGrant>>>>;

struct OriginAuthority {
    network_grant: NetworkGrant,
    origin: ReadyPreviewOrigin,
    session: LocalPreviewSessionAuthority,
}

impl PreviewBrowserAuthority for OriginAuthority {
    fn authorize_start(&self) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move {
            require_current(&self.origin)?;
            if self.origin.peer().is_none() {
                // A public browser must also lose network access when the
                // owner makes the session secret, even between interactions.
                return self.authorize_capture().await;
            }
            self.session.authorize_start().await?;
            require_current(&self.origin)
        })
    }

    fn network_grant(&self) -> Option<Arc<PreviewNetworkGrant>> {
        self.network_grant.lock().ok()?.clone()
    }

    fn authorize_capture(&self) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move {
            require_current(&self.origin)?;
            if !self.session.capture_allowed().await {
                return Err(HostError::Error("Preview capture is unavailable".into()));
            }
            require_current(&self.origin)
        })
    }
}

fn require_current(origin: &ReadyPreviewOrigin) -> Result<()> {
    origin
        .is_current()
        .then_some(())
        .ok_or_else(|| HostError::Error("Preview origin is no longer authorized".into()))
}

type MetricsReply = oneshot::Sender<Result<Option<PreviewPageMetrics>>>;

enum BrowserRequest {
    Focus(oneshot::Sender<bool>),
    Metrics(MetricsReply),
    Events(oneshot::Sender<Vec<serde_json::Value>>),
    Network(
        PreviewInteraction,
        oneshot::Sender<Option<serde_json::Value>>,
    ),
    Change(ManagedPageChange, MetricsReply),
    Inspect(
        Option<String>,
        Option<PreviewInteraction>,
        oneshot::Sender<Option<serde_json::Value>>,
    ),
    Screenshot(bool, oneshot::Sender<Option<String>>),
}

pub(super) enum ManagedPageChange {
    Navigate(Url),
    NavigateShared {
        url: Url,
        revoked: ProcessCancellation,
        cancel: ProcessCancellation,
    },
    History {
        direction: HistoryDirection,
        origin: url::Origin,
        cancel: ProcessCancellation,
    },
    Reload,
}

#[derive(Clone)]
pub(super) struct ManagedPreviewMetrics {
    network_grant: NetworkGrant,
    requests: mpsc::Sender<BrowserRequest>,
    // The last bounded event list belongs to this lease only. Revoking
    // sharing must not queue an event read behind a blocked page capture.
    events: Arc<std::sync::Mutex<Vec<serde_json::Value>>>,
    // Keep requests ordered through publication of their results.
    pub publication: Arc<Mutex<()>>,
}

impl ManagedPreviewMetrics {
    pub(super) fn set_network_grant(&self, grant: Option<ProcessCancellation>) {
        if let Ok(mut current) = self.network_grant.lock() {
            *current = grant.map(|revoked| {
                Arc::new(PreviewNetworkGrant {
                    started_at: std::time::SystemTime::now(),
                    revoked,
                })
            });
        }
    }

    pub(super) async fn network(&self, request: PreviewInteraction) -> Option<serde_json::Value> {
        let (reply, result) = oneshot::channel();
        self.requests
            .send(BrowserRequest::Network(request, reply))
            .await
            .ok()?;
        result.await.ok()?
    }

    pub async fn read(&self) -> Option<PreviewPageMetrics> {
        let (reply, result) = oneshot::channel();
        self.requests
            .try_send(BrowserRequest::Metrics(reply))
            .ok()?;
        tokio::time::timeout(Duration::from_millis(2_500), result)
            .await
            .ok()?
            .ok()?
            .ok()?
    }

    pub fn last_events(&self) -> Vec<serde_json::Value> {
        self.events
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub async fn browser_events(&self) -> Option<Vec<serde_json::Value>> {
        let (reply, result) = oneshot::channel();
        let request = async {
            self.requests
                .send(BrowserRequest::Events(reply))
                .await
                .ok()?;
            result.await.ok()
        };
        let events = tokio::time::timeout(Duration::from_millis(2_500), request)
            .await
            .ok()??;
        self.events
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone_from(&events);
        Some(events)
    }

    pub async fn inspect(
        &self,
        selector: Option<String>,
        interaction: Option<PreviewInteraction>,
    ) -> Option<serde_json::Value> {
        let (reply, result) = oneshot::channel();
        self.requests
            .send(BrowserRequest::Inspect(selector, interaction, reply))
            .await
            .ok()?;
        result.await.ok()?
    }

    pub async fn screenshot(&self) -> Option<String> {
        self.screenshot_request(false).await
    }

    pub async fn screenshot_full_page(&self) -> Option<String> {
        self.screenshot_request(true).await
    }

    async fn screenshot_request(&self, full_page: bool) -> Option<String> {
        let (reply, result) = oneshot::channel();
        self.requests
            .send(BrowserRequest::Screenshot(full_page, reply))
            .await
            .ok()?;
        result.await.ok()?
    }

    pub async fn change(&self, change: ManagedPageChange) -> Result<Option<PreviewPageMetrics>> {
        let closed = || HostError::Error("Preview browser lease has closed".into());
        let (reply, result) = oneshot::channel();
        self.requests
            .send(BrowserRequest::Change(change, reply))
            .await
            .map_err(|_| closed())?;
        result.await.map_err(|_| closed())?
    }
}

pub struct ManagedPreviewLease {
    owner: String,
    registration: Option<ManagedLiveViewRegistration>,
    rfb_access: PreviewRfbAccess,
    metrics: ManagedPreviewMetrics,
    initial_page: Option<PreviewPageMetrics>,
    close: oneshot::Sender<()>,
    supervisor: oneshot::Receiver<Result<()>>,
}

impl ManagedPreviewLease {
    pub(super) async fn start(
        config: &ManagedPreviewConfig,
        database: DatabaseWorker,
        origin: ReadyPreviewOrigin,
        public_grant: Option<ProcessCancellation>,
    ) -> Result<Self> {
        let owner = origin.owner().to_owned();
        let network_grant = NetworkGrant::new(std::sync::Mutex::new(public_grant.map(|revoked| {
            Arc::new(PreviewNetworkGrant {
                started_at: std::time::SystemTime::now(),
                revoked,
            })
        })));
        let authority = Arc::new(OriginAuthority {
            network_grant: network_grant.clone(),
            session: LocalPreviewSessionAuthority::new(
                database,
                owner.clone(),
                origin.session_id().to_owned(),
            ),
            origin,
        });
        let url = authority.origin.url();
        let relay_error = |error| HostError::Error(format!("Browser relay startup: {error}"));
        let peer = authority.origin.peer();
        let mut relay = match peer {
            Some(peer) => {
                PreviewOriginRelay::start(
                    &config.state_dir,
                    url,
                    peer.port(),
                    peer,
                    authority.clone(),
                )
                .await
            }
            None => PreviewOriginRelay::start_public(&config.state_dir, authority.clone()).await,
        }
        .map_err(relay_error)?;

        #[cfg(target_os = "linux")]
        let native = config.native.as_ref().filter(|_| peer.is_none());
        let unavailable = || HostError::Error("Managed preview launcher is unavailable".into());
        let docker = config.docker.as_ref();

        #[cfg(target_os = "linux")]
        let bundled = match native {
            Some(native) => Some(
                native
                    .start(authority.clone(), relay.socket_path(), url)
                    .await?,
            ),
            None => None,
        };
        #[cfg(not(target_os = "linux"))]
        let bundled = None;
        let mut browser = match (bundled, peer) {
            (Some(browser), _) => browser,
            (None, Some(_)) => {
                docker
                    .ok_or_else(unavailable)?
                    .1
                    .start_isolated(authority.clone(), relay.socket_path(), url)
                    .await?
            }
            (None, None) => {
                docker
                    .ok_or_else(unavailable)?
                    .1
                    .start_public(authority.clone(), relay.socket_path(), url)
                    .await?
            }
        };
        let (focus, mut focus_requests) = mpsc::channel(1);
        let rfb_access = browser.rfb_access().with_focus(focus);
        let initial_page = browser.take_initial_page();
        let (close, closed) = oneshot::channel();
        let (finished, supervisor) = oneshot::channel();
        let (metrics, mut requests) = mpsc::channel::<BrowserRequest>(1);
        let worker = Box::pin(async move {
            let serve_requests = async {
                loop {
                    let request = tokio::select! {
                        biased;
                        request = requests.recv() => request,
                        Some(reply) = focus_requests.recv() => Some(BrowserRequest::Focus(reply)),
                        event = browser.receive_idle_event() => {
                            if event.is_err() {
                                break;
                            }
                            continue;
                        }
                    };
                    let Some(request) = request else { break };
                    // Finish any exchange already written to the pipe before
                    // processing the next request, even if the caller leaves.
                    match request {
                        BrowserRequest::Events(reply) if !reply.is_closed() => {
                            let _ = reply.send(browser.browser_events().await);
                        }
                        BrowserRequest::Network(request, reply) if !reply.is_closed() => {
                            let log = if !request.cancelled()
                                && authority.authorize_capture().await.is_ok()
                                && !reply.is_closed()
                            {
                                browser
                                    .network(&authority.origin.url().origin(), &request)
                                    .await
                                    .ok()
                                    .flatten()
                            } else {
                                None
                            };
                            let _ = reply.send(log);
                        }
                        BrowserRequest::Focus(reply) if !reply.is_closed() => {
                            let editing = browser
                                .editable_focus(&authority.origin.url().origin())
                                .await
                                .unwrap_or(false);
                            let _ = reply.send(editing);
                        }
                        BrowserRequest::Metrics(reply) if !reply.is_closed() => {
                            let _ = reply.send(browser.page_metrics().await);
                        }
                        BrowserRequest::Inspect(selector, interaction, reply)
                            if !reply.is_closed() =>
                        {
                            let result = if authority.authorize_capture().await.is_ok()
                                && !reply.is_closed()
                                && !interaction
                                    .as_ref()
                                    .is_some_and(PreviewInteraction::cancelled)
                            {
                                browser
                                    .inspect(
                                        &authority.origin.url().origin(),
                                        selector.as_deref(),
                                        interaction.as_ref(),
                                    )
                                    .await
                                    .ok()
                                    .flatten()
                            } else {
                                None
                            };
                            let _ = reply.send(result);
                        }
                        BrowserRequest::Screenshot(full_page, reply) if !reply.is_closed() => {
                            let mut result = None;
                            if authority.origin.is_current()
                                && authority.session.capture_allowed().await
                                && !reply.is_closed()
                            {
                                let shot_origin = authority.origin.url().origin();
                                let shot = if full_page {
                                    browser.screenshot_full_page(&shot_origin).await
                                } else {
                                    browser.screenshot(&shot_origin).await
                                };
                                result = shot.ok().flatten();
                                if !authority.session.capture_allowed().await
                                    || !authority.origin.is_current()
                                {
                                    result = None;
                                }
                            }
                            let _ = reply.send(result);
                        }
                        BrowserRequest::Change(change, reply) if !reply.is_closed() => {
                            let result = match change {
                                ManagedPageChange::Navigate(url) => {
                                    browser.navigate_page(&url).await
                                }
                                ManagedPageChange::NavigateShared {
                                    url,
                                    revoked,
                                    cancel,
                                } => {
                                    if url.origin() != authority.origin.url().origin()
                                        || revoked.is_cancelled()
                                        || cancel.is_cancelled()
                                    {
                                        Ok(None)
                                    } else {
                                        browser.navigate_shared(&url, &revoked, &cancel).await
                                    }
                                }
                                ManagedPageChange::History {
                                    direction,
                                    origin,
                                    cancel,
                                } => browser.history(direction, &origin, &cancel).await,
                                ManagedPageChange::Reload => browser.reload().await,
                            };
                            let _ = reply.send(result);
                        }
                        _ => {}
                    }
                }
            };
            tokio::select! {
                biased;
                () = relay.closed() => {},
                _ = closed => relay.stop().await,
                () = serve_requests => relay.stop().await,
            }
            drop(requests);
            match finished.send(browser.stop().await) {
                Ok(()) => Ok(()),
                Err(result) => result,
            }
        });
        #[cfg(target_os = "linux")]
        if let Some(native) = native {
            native.supervisor.spawn(worker);
        } else {
            docker.ok_or_else(unavailable)?.0.supervise_preview(worker);
        }
        #[cfg(not(target_os = "linux"))]
        docker.ok_or_else(unavailable)?.0.supervise_preview(worker);
        Ok(Self {
            owner,
            registration: None,
            rfb_access,
            metrics: ManagedPreviewMetrics {
                network_grant,
                requests: metrics,
                events: Arc::default(),
                publication: Arc::new(Mutex::new(())),
            },
            initial_page,
            close,
            supervisor,
        })
    }

    pub fn rfb_access(&self) -> PreviewRfbAccess {
        self.rfb_access.clone()
    }

    pub(super) fn take_initial_page(&mut self) -> Option<PreviewPageMetrics> {
        self.initial_page.take()
    }

    pub(super) fn metrics(&self) -> ManagedPreviewMetrics {
        self.metrics.clone()
    }

    /// The client uses this decimal handle only in the gateway's live-view path.
    pub fn register_live_view(&mut self, live_ports: &PreviewPortRegistry) -> u64 {
        self.registration
            .get_or_insert_with(|| {
                live_ports.register_managed(self.owner.clone(), self.rfb_access.clone())
            })
            .handle
    }

    pub fn is_open(&self) -> bool {
        self.rfb_access.is_open()
    }

    pub async fn stop(self) -> Result<()> {
        drop(self.registration);
        let _ = self.close.send(());
        self.supervisor.await.map_err(|_| {
            HostError::Error("Preview lease supervisor stopped during cleanup".into())
        })?
    }
}
