//! Bridge bounded local project watches to authenticated session subscribers.
use crate::{
    services::{
        project_search::{Cancellation, ProjectRoot},
        project_watcher::{ProjectWatcherOptions, WatcherSupervisor},
    },
    surfaces::{
        filesystem::FileSystemSurface,
        registry::{SurfaceRef, SurfaceRegistry, SurfaceSnapshot, SurfaceState},
    },
    ws::WsHub,
};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Weak, mpsc::TryRecvError},
    time::Duration,
};
use tokio::{runtime::Handle, sync::Semaphore};

const MAX_WATCHES: usize = 32;

pub(super) struct ProjectWatches {
    admission: Arc<Semaphore>,
    supervisor: WatcherSupervisor,
    generated_root: Option<PathBuf>,
    runtime: Handle,
}

impl ProjectWatches {
    pub(super) fn new(runtime: Handle, generated_root: Option<PathBuf>) -> Self {
        Self {
            admission: Arc::new(Semaphore::new(MAX_WATCHES)),
            supervisor: WatcherSupervisor::new(MAX_WATCHES).expect("valid watcher capacity"),
            generated_root,
            runtime,
        }
    }

    pub(super) fn start(
        &self,
        registry: &SurfaceRegistry,
        hub: Weak<WsHub>,
        surface: &SurfaceRef,
        snapshot: &SurfaceSnapshot,
        owner: &str,
    ) {
        if snapshot.kind != "filesystem" || snapshot.session_id.is_empty() {
            return;
        }
        let Some(root) = snapshot
            .metadata
            .get("projectRoot")
            .and_then(|root| root.as_str())
        else {
            return;
        };
        let root = PathBuf::from(root);
        let options = ProjectWatcherOptions {
            allow_generated_root: self
                .generated_root
                .as_ref()
                .is_some_and(|base| root.starts_with(base)),
            ..Default::default()
        };
        let Ok(permit) = self.admission.clone().try_acquire_owned() else {
            return;
        };
        let supervisor = self.supervisor.clone();
        let registry = registry.clone();
        let surface = Arc::downgrade(surface);
        let owner = owner.to_owned();
        let session = snapshot.session_id.clone();
        let surface_id = snapshot.id.clone();
        self.runtime.spawn_blocking(move || {
            let _permit = permit;
            let current = move || {
                let expected = surface.upgrade()?;
                let (registered, actual_owner) = registry.surface_with_owner(&surface_id)?;
                (Arc::ptr_eq(&expected, &registered)
                    && actual_owner.as_deref() == Some(owner.as_str())
                    && registered.state() == SurfaceState::Running)
                    .then_some(registered)
            };
            let current = Arc::new(current);
            let allowed = {
                let current = current.clone();
                move |path: &Path| {
                    current().is_some_and(|surface| {
                        (surface.as_ref() as &dyn std::any::Any)
                            .downcast_ref::<FileSystemSurface>()
                            .is_some_and(|fs| {
                                path.to_str().is_some_and(|path| fs.is_path_allowed(path))
                            })
                    })
                }
            };
            if !allowed(&root) || hub.strong_count() == 0 {
                return;
            }
            let Ok(root) = ProjectRoot::open(&root) else {
                return;
            };
            let root = root.with_access(Arc::new(allowed));
            let Ok(Some(watcher)) = supervisor.watch(root, options, Cancellation::default()) else {
                return;
            };
            while let Some(hub) = hub.upgrade() {
                let Some(surface) = current() else {
                    break;
                };
                match watcher.try_recv() {
                    Ok(batch) if !batch.changes.is_empty() || batch.rescan_required => {
                        hub.broadcast_to_session(
                            &session,
                            "fs.changes",
                            serde_json::json!({
                                "surfaceId": surface.id(),
                                "changes": batch.changes,
                            }),
                        );
                    }
                    Err(TryRecvError::Disconnected) => break,
                    _ => {
                        drop(hub);
                        std::thread::sleep(Duration::from_millis(50));
                    }
                }
            }
        });
    }
}
