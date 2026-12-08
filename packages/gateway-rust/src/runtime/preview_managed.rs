//! Own the isolated browser and the relay for a single admitted local origin.
use super::{
    preview_authority::LocalPreviewSessionAuthority, preview_docker::LocalPreviewDockerHost,
    preview_origin_relay::PreviewOriginRelay,
};
use crate::{
    db::worker::DatabaseWorker,
    routes::preview_proxy::{ManagedLiveViewRegistration, PreviewPortRegistry},
    security::sandbox_manager::{
        PreviewBrowserAuthority, PreviewBrowserLauncher, PreviewDockerHost, PreviewRfbAccess,
    },
    services::preview_host::ReadyPreviewOrigin,
    tools::core_io::HostError,
};
use futures_util::future::BoxFuture;
use std::{path::Path, sync::Arc};
use tokio::sync::oneshot;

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

pub struct ManagedPreviewLease {
    owner: String,
    registration: Option<ManagedLiveViewRegistration>,
    rfb_access: PreviewRfbAccess,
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
        let browser = launcher
            .start_isolated(authority.clone(), relay.socket_path(), url)
            .await?;
        let rfb_access = browser.rfb_access();
        let (close, closed) = oneshot::channel();
        let (finished, supervisor) = oneshot::channel();
        docker.supervise_preview(Box::pin(async move {
            tokio::select! {
                () = relay.closed() => {},
                _ = closed => relay.stop().await,
            }
            match finished.send(browser.stop().await) {
                Ok(()) => Ok(()),
                Err(result) => result,
            }
        }));
        Ok(Self {
            owner,
            registration: None,
            rfb_access,
            close,
            supervisor,
        })
    }

    pub fn rfb_access(&self) -> PreviewRfbAccess {
        self.rfb_access.clone()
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
