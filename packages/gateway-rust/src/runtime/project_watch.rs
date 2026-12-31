//! Bridge bounded local project watches to authenticated session subscribers.
use crate::{
    security::path_guard::PathGuard,
    services::{
        project_search::{Cancellation, Error, ProjectRoot},
        project_watcher::{ProjectWatcherOptions, WatchBatch, WatcherSupervisor},
    },
    surfaces::{
        filesystem::FileSystemSurface,
        registry::{Surface, SurfaceRef, SurfaceRegistry, SurfaceSnapshot, WeakSurfaceRegistry},
    },
    ws::WsHub,
};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, Weak, mpsc::TryRecvError},
    time::{Duration, Instant},
};
use tokio::{
    runtime::Handle,
    sync::{OwnedSemaphorePermit, Semaphore},
};

const MAX_WATCHES: usize = 32;

struct Subscription {
    registry: WeakSurfaceRegistry,
    surface: Weak<dyn Surface>,
    surface_id: String,
    session: String,
    guard: Arc<PathGuard>,
    expires: Instant,
    _permit: OwnedSemaphorePermit,
}

fn guard_for(surface: &SurfaceRef, session: &str) -> Option<Arc<PathGuard>> {
    (surface.as_ref() as &dyn std::any::Any)
        .downcast_ref::<FileSystemSurface>()?
        .watch_guard(session)
}

impl Subscription {
    fn current(&self, owner: &str) -> bool {
        if Instant::now() >= self.expires {
            return false;
        }
        let Some((registered, actual_owner)) = self
            .registry
            .upgrade()
            .and_then(|registry| registry.surface_with_owner(&self.surface_id))
        else {
            return false;
        };
        actual_owner.as_deref() == Some(owner)
            && self.surface.ptr_eq(&Arc::downgrade(&registered))
            && guard_for(&registered, &self.session)
                .is_some_and(|guard| Arc::ptr_eq(&guard, &self.guard))
    }
}

struct SharedWatch {
    owner: String,
    // Equality covers the resolved root, denied paths and symlink policy.
    guard: Arc<PathGuard>,
    subscribers: Mutex<Vec<Arc<Subscription>>>,
}

impl SharedWatch {
    fn allows(&self, path: &Path) -> bool {
        let mut subscribers = self.subscribers.lock().unwrap();
        if !subscribers.iter().any(|s| s.current(&self.owner)) {
            // An empty group is closed. A concurrent start must create a new worker.
            subscribers.clear();
            return false;
        }
        drop(subscribers);
        path.to_str()
            .is_some_and(|path| self.guard.is_allowed(path))
    }

    fn active(&self) -> bool {
        let mut subscribers = self.subscribers.lock().unwrap();
        subscribers.retain(|s| s.current(&self.owner));
        !subscribers.is_empty()
    }

    fn deliver(&self, hub: &WsHub, batch: WatchBatch) {
        let subscribers = self.subscribers.lock().unwrap().clone();
        for sub in subscribers {
            if !sub.current(&self.owner) {
                continue;
            }
            let changes: Vec<_> = batch
                .changes
                .iter()
                .filter(|change| sub.guard.is_allowed(&change.path))
                .collect();
            if !changes.is_empty() || batch.rescan_required {
                hub.broadcast_filesystem_changes(
                    &self.owner,
                    &sub.session,
                    serde_json::json!({"surfaceId": sub.surface_id, "changes": changes}),
                );
            }
        }
    }

    fn run(
        self: Arc<Self>,
        supervisor: WatcherSupervisor,
        options: ProjectWatcherOptions,
        hub: Weak<WsHub>,
        runtime: Handle,
    ) {
        let Some(authority) = hub
            .upgrade()
            .and_then(|hub| hub.config().session_authority.clone())
        else {
            return;
        };
        let owner = self.owner.clone();
        let check_read = Arc::new(move || {
            if runtime.block_on(authority.can_read_filesystem_watch(&owner)) {
                Ok(())
            } else {
                Err(Error::Excluded)
            }
        });
        let path = self.guard.project_root();
        if check_read().is_err() || !self.allows(path) {
            return;
        }
        let Ok(root) = ProjectRoot::open(path) else {
            return;
        };
        let group = self.clone();
        let root = root.with_access(Arc::new(move |path| group.allows(path)));
        while self.active() && hub.strong_count() != 0 {
            let deadline = Instant::now() + options.lifetime;
            let authorize = check_read.clone();
            let Ok(Some(watcher)) = supervisor.watch_checked(
                root.clone(),
                options.clone(),
                Cancellation::default(),
                move || authorize(),
            ) else {
                return;
            };
            loop {
                if !self.active() || hub.strong_count() == 0 {
                    return;
                }
                match watcher.try_recv() {
                    Ok(batch) => {
                        if check_read().is_err() {
                            return;
                        }
                        let Some(hub) = hub.upgrade() else { return };
                        self.deliver(&hub, batch);
                    }
                    // Later subscribers keep their own lease. Only renew an expired
                    // worker for still-authorized sessions, never retry other failures.
                    Err(TryRecvError::Disconnected) if Instant::now() >= deadline => break,
                    Err(TryRecvError::Disconnected) => return,
                    Err(TryRecvError::Empty) => std::thread::sleep(Duration::from_millis(50)),
                }
            }
        }
    }
}

pub(super) struct ProjectWatches {
    admission: Arc<Semaphore>,
    supervisor: WatcherSupervisor,
    groups: Mutex<Vec<Weak<SharedWatch>>>,
    generated_root: Option<PathBuf>,
    runtime: Handle,
}

impl ProjectWatches {
    pub(super) fn new(runtime: Handle, generated_root: Option<PathBuf>) -> Self {
        Self {
            admission: Arc::new(Semaphore::new(MAX_WATCHES)),
            supervisor: WatcherSupervisor::new(MAX_WATCHES).expect("valid watcher capacity"),
            groups: Mutex::default(),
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
        let Some(guard) = guard_for(surface, &snapshot.session_id) else {
            return;
        };
        let options = ProjectWatcherOptions {
            allow_generated_root: self
                .generated_root
                .as_ref()
                .is_some_and(|base| guard.project_root().starts_with(base)),
            ..Default::default()
        };
        // Sharing a worker must not allow an unbounded number of recipients.
        let Ok(permit) = self.admission.clone().try_acquire_owned() else {
            return;
        };
        let subscriber = Arc::new(Subscription {
            registry: registry.downgrade(),
            surface: Arc::downgrade(surface),
            surface_id: snapshot.id.clone(),
            session: snapshot.session_id.clone(),
            guard: guard.clone(),
            expires: Instant::now() + options.lifetime,
            _permit: permit,
        });
        let mut groups = self.groups.lock().unwrap();
        groups.retain(|group| group.strong_count() != 0);
        for group in groups.iter().filter_map(Weak::upgrade) {
            if group.owner == owner && group.guard == guard {
                let mut subscribers = group.subscribers.lock().unwrap();
                if !subscribers.is_empty() {
                    subscribers.push(subscriber);
                    return;
                }
            }
        }
        let group = Arc::new(SharedWatch {
            owner: owner.to_owned(),
            guard,
            subscribers: Mutex::new(vec![subscriber]),
        });
        groups.push(Arc::downgrade(&group));
        drop(groups);
        let supervisor = self.supervisor.clone();
        let runtime = self.runtime.clone();
        self.runtime
            .spawn_blocking(move || group.run(supervisor, options, hub, runtime));
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::{
        runtime::blocking::BlockingLane,
        surfaces::{filesystem::GuardOptions, registry::SurfaceStartInput},
        ws::WsHubConfig,
    };
    use std::{fs, num::NonZeroU16};

    async fn wait_until(mut predicate: impl FnMut() -> bool) {
        tokio::time::timeout(Duration::from_secs(5), async {
            while !predicate() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("watch cleanup timed out");
    }

    #[tokio::test]
    async fn shared_watch_is_scoped_to_owner_and_policy_and_releases_capacity() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/disposable")
            .join(format!("shared-watch-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&path).unwrap();
        let root = path.canonicalize().unwrap();
        let registry = SurfaceRegistry::default();
        let connection = rusqlite::Connection::open_in_memory().unwrap();
        crate::db::migrate_database(&connection).unwrap();
        let database =
            crate::db::worker::DatabaseWorker::new(connection, NonZeroU16::new(4).unwrap())
                .unwrap();
        let hub = Arc::new(WsHub::new(WsHubConfig {
            session_authority: Some(Arc::new(crate::ws_user_authority::WsUserAuthority::new(
                database,
                Duration::from_secs(5),
            ))),
            ..Default::default()
        }));
        let watches = ProjectWatches::new(Handle::current(), Some(root.clone()));
        let lane = BlockingLane::new(NonZeroU16::new(1).unwrap());
        for (id, owner, denied) in [
            ("first", "owner", vec![]),
            ("second", "owner", vec![]),
            ("other", "other-owner", vec![]),
            ("narrow", "owner", vec!["local".to_owned()]),
        ] {
            let surface: SurfaceRef = Arc::new(FileSystemSurface::new(
                id,
                GuardOptions {
                    denied_paths: denied,
                    ..Default::default()
                },
                lane.clone(),
            ));
            surface
                .start(SurfaceStartInput {
                    session_id: format!("session-{id}"),
                    project_root: root.to_str().unwrap().to_owned(),
                    node_id: None,
                    properties: Default::default(),
                })
                .await
                .unwrap();
            registry.register_instance(id, surface.clone());
            registry.set_owner(id, owner);
            watches.start(
                &registry,
                Arc::downgrade(&hub),
                &surface,
                &surface.snapshot().unwrap(),
                owner,
            );
        }
        let groups = watches.groups.lock().unwrap().clone();
        assert_eq!(groups.len(), 3);
        let shared = groups[0].upgrade().unwrap();
        assert_eq!(shared.subscribers.lock().unwrap().len(), 2);
        assert!(shared.allows(&root.join("local")));
        assert!(!groups[2].upgrade().unwrap().allows(&root.join("local")));
        registry.set_owner("first", "other-owner");
        wait_until(|| shared.subscribers.lock().unwrap().len() == 1).await;
        assert_eq!(
            shared.subscribers.lock().unwrap()[0].session,
            "session-second"
        );
        assert!(shared.allows(&root.join("local")));
        assert!(!shared.allows(&root.join(".ssh/key")));
        drop(shared);
        registry.stop_surface("second", None).await.unwrap();
        wait_until(|| groups[0].strong_count() == 0).await;
        assert_eq!(watches.admission.available_permits(), MAX_WATCHES - 2);
        registry.stop_all(None).await;
        wait_until(|| watches.admission.available_permits() == MAX_WATCHES).await;
        fs::remove_dir(&root).unwrap();
    }
}
