//! Own the isolated browser and the relay for a single admitted local origin.
use super::{
    preview_authority::LocalPreviewSessionAuthority, preview_docker::LocalPreviewDockerHost,
    preview_origin_relay::PreviewOriginRelay,
};
use crate::{
    db::worker::DatabaseWorker,
    routes::preview_proxy::{ManagedLiveViewRegistration, PreviewPortRegistry},
    security::sandbox_manager::{
        PreviewBrowserAuthority, PreviewBrowserLauncher, PreviewDockerHost, PreviewPageMetrics,
        PreviewRfbAccess,
    },
    services::preview_host::ReadyPreviewOrigin,
    tools::core_io::HostError,
};
use futures_util::future::BoxFuture;
use std::{path::Path, sync::Arc, time::Duration};
use tokio::sync::{mpsc, oneshot};

type Result<T> = std::result::Result<T, HostError>;

struct OriginAuthority {
    origin: ReadyPreviewOrigin,
    session: LocalPreviewSessionAuthority,
}

impl PreviewBrowserAuthority for OriginAuthority {
    fn authorize_start(&self) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move {
            require_current(&self.origin)?;
            self.session.authorize_start().await?;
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

#[derive(Clone)]
pub(super) struct ManagedPreviewMetrics(mpsc::Sender<MetricsReply>);

impl ManagedPreviewMetrics {
    pub async fn read(&self) -> Option<PreviewPageMetrics> {
        let (reply, result) = oneshot::channel();
        self.0.try_send(reply).ok()?;
        tokio::time::timeout(Duration::from_millis(2_500), result)
            .await
            .ok()?
            .ok()?
            .ok()?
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
    pub async fn start(
        state_dir: &Path,
        launcher: &PreviewBrowserLauncher,
        docker: &LocalPreviewDockerHost,
        database: DatabaseWorker,
        origin: ReadyPreviewOrigin,
    ) -> Result<Self> {
        let owner = origin.owner().to_owned();
        let authority = Arc::new(OriginAuthority {
            session: LocalPreviewSessionAuthority::new(
                database,
                owner.clone(),
                origin.session_id().to_owned(),
            ),
            origin,
        });
        let url = authority.origin.url();
        let peer = authority.origin.peer();
        let mut relay =
            PreviewOriginRelay::start(state_dir, url, peer.port(), peer, authority.clone())
                .await
                .map_err(|error| HostError::Error(format!("Preview relay startup: {error}")))?;
        let mut browser = launcher
            .start_isolated(authority.clone(), relay.socket_path(), url)
            .await?;
        let rfb_access = browser.rfb_access();
        let initial_page = browser.take_initial_page();
        let (close, closed) = oneshot::channel();
        let (finished, supervisor) = oneshot::channel();
        let (metrics, mut requests) = mpsc::channel::<MetricsReply>(1);
        docker.supervise_preview(Box::pin(async move {
            let serve_metrics = async {
                while let Some(mut reply) = requests.recv().await {
                    tokio::select! {
                        biased;
                        () = reply.closed() => {},
                        result = browser.page_metrics() => { let _ = reply.send(result); }
                    }
                }
            };
            tokio::select! {
                biased;
                () = relay.closed() => {},
                _ = closed => relay.stop().await,
                () = serve_metrics => relay.stop().await,
            }
            drop(requests);
            match finished.send(browser.stop().await) {
                Ok(()) => Ok(()),
                Err(result) => result,
            }
        }));
        Ok(Self {
            owner,
            registration: None,
            rfb_access,
            metrics: ManagedPreviewMetrics(metrics),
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
