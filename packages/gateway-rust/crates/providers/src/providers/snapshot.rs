//! Provider availability/auth snapshots with stale-while-revalidate semantics.
use crate::time::Clock;
use futures_util::{
    FutureExt,
    future::{BoxFuture, Shared, join_all},
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use tokio::sync::oneshot;

pub type Availability = Arc<dyn Fn() -> BoxFuture<'static, Result<bool, String>> + Send + Sync>;
pub type AuthStatus =
    Arc<dyn Fn() -> BoxFuture<'static, Result<Option<Value>, String>> + Send + Sync>;
/// Protocol boundaries return typed futures. Probe errors are localized per provider.
#[derive(Clone)]
pub struct SnapshotProvider {
    pub id: String,
    pub provider_type: Option<String>,
    pub info: Arc<dyn Fn() -> Value + Send + Sync>,
    pub availability: Availability,
    pub auth: Option<AuthStatus>,
}
pub type Snapshot = Arc<Vec<Value>>;
pub type SnapshotFuture = Shared<BoxFuture<'static, Result<Snapshot, Arc<String>>>>;
#[derive(Default)]
struct CacheState {
    snapshot: Option<Snapshot>,
    computed_at: i64,
    inflight: Option<SnapshotFuture>,
    restart_requested: bool,
}
#[derive(Clone)]
pub struct ProviderSnapshotCache {
    state: Arc<Mutex<CacheState>>,
    registry: Arc<dyn Fn() -> Vec<SnapshotProvider> + Send + Sync>,
    clock: Clock,
}
impl ProviderSnapshotCache {
    pub fn new(
        registry: Arc<dyn Fn() -> Vec<SnapshotProvider> + Send + Sync>,
        clock: Clock,
    ) -> Self {
        Self {
            state: Arc::new(Mutex::new(CacheState::default())),
            registry,
            clock,
        }
    }
    /// Starts work immediately inside Tokio, even if the caller drops its waiter.
    pub fn get(&self, force: bool) -> SnapshotFuture {
        let state = self.state.lock().unwrap();
        if !force && let Some(snapshot) = &state.snapshot {
            let snapshot = snapshot.clone();
            let fresh = i128::from((self.clock)()) - i128::from(state.computed_at) < 60_000;
            drop(state);
            if !fresh {
                self.warm();
            }
            return futures_util::future::ready(Ok(snapshot)).boxed().shared();
        }
        drop(state);
        self.refresh()
    }
    pub fn invalidate(&self) {
        let mut state = self.state.lock().unwrap();
        state.snapshot = None;
        state.computed_at = 0;
    }
    /// A model reset supersedes active probes, unlike ordinary invalidation.
    pub fn reset_gateway(&self) {
        let mut state = self.state.lock().unwrap();
        state.snapshot = None;
        state.computed_at = 0;
        state.restart_requested = state.inflight.is_some();
    }
    pub fn warm(&self) {
        drop(self.refresh());
    }
    fn refresh(&self) -> SnapshotFuture {
        let mut state = self.state.lock().unwrap();
        if let Some(inflight) = &state.inflight {
            return inflight.clone();
        }
        let (send, receive) = oneshot::channel();
        let future = async move {
            receive
                .await
                .unwrap_or_else(|_| Err(Arc::new("Provider snapshot worker cancelled".into())))
        }
        .boxed()
        .shared();
        state.inflight = Some(future.clone());
        let cache = self.clone();
        tokio::spawn(async move {
            let result = loop {
                let computation = std::panic::AssertUnwindSafe(async {
                    let providers = (cache.registry)();
                    join_all(providers.into_iter().map(|p| async move {
                        let installed = (p.availability)().await.unwrap_or(false);
                        let auth = if let Some(auth) = p.auth {
                            match auth().await {
                                Ok(auth) => auth,
                                Err(_) => {
                                    let mut fallback = (p.info)()["auth"].clone();
                                    if let Some(map) = fallback.as_object_mut() {
                                        map.insert("authenticated".into(), Value::Null);
                                        map.insert(
                                            "detail".into(),
                                            json!("Failed to check provider auth status."),
                                        );
                                    }
                                    (!fallback.is_null()).then_some(fallback)
                                }
                            }
                        } else {
                            None
                        };
                        let info = (p.info)();
                        let mut row = json!({"id":p.id,"installed":installed});
                        for key in [
                            "name",
                            "description",
                            "available",
                            "unavailableReason",
                            "modes",
                        ] {
                            if let Some(value) = info.get(key) {
                                row[key] = value.clone();
                            }
                        }
                        if let Some(provider_type) = p
                            .provider_type
                            .map(Value::String)
                            .or_else(|| info.get("providerType").cloned())
                        {
                            row["providerType"] = provider_type;
                        }
                        if let Some(auth) = auth
                            .filter(|a| !a.is_null())
                            .or_else(|| info.get("auth").cloned())
                        {
                            row["auth"] = auth;
                        }
                        row
                    }))
                    .await
                })
                .catch_unwind()
                .await;
                let result = computation
                    .map(Arc::new)
                    .map_err(|_| Arc::new("Provider snapshot worker panicked".into()));
                let mut state = cache.state.lock().unwrap();
                // Keep the shared waiter and repeat only after the old probes finish.
                if std::mem::take(&mut state.restart_requested) {
                    continue;
                }
                if let Ok(snapshot) = &result {
                    state.snapshot = Some(snapshot.clone());
                    state.computed_at = (cache.clock)();
                }
                state.inflight = None;
                break result;
            };
            let _ = send.send(result);
        });
        future
    }
}

#[cfg(test)]
mod reset_tests {
    use super::*;
    use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering::SeqCst};
    use tokio::sync::Notify;
    use tokio::time::{Duration, timeout};

    #[tokio::test]
    async fn gateway_reset_discards_active_refresh_but_ordinary_invalidation_shares_it() {
        for reset in [false, true] {
            timeout(Duration::from_secs(3), async {
                let now = Arc::new(AtomicI64::new(0));
                let rounds = Arc::new(AtomicUsize::new(0));
                let started = Arc::new(Notify::new());
                let release = Arc::new(Notify::new());
                let cache = ProviderSnapshotCache::new(
                    Arc::new({
                        let rounds = rounds.clone();
                        let started = started.clone();
                        let release = release.clone();
                        move || {
                            let round = rounds.fetch_add(1, SeqCst);
                            let started = started.clone();
                            let release = release.clone();
                            vec![SnapshotProvider {
                                id: round.to_string(),
                                provider_type: None,
                                info: Arc::new(|| json!({})),
                                availability: Arc::new(move || {
                                    let started = started.clone();
                                    let release = release.clone();
                                    Box::pin(async move {
                                        if round == 1 {
                                            started.notify_one();
                                            release.notified().await;
                                        }
                                        Ok(true)
                                    })
                                }),
                                auth: None,
                            }]
                        }
                    }),
                    Arc::new({
                        let now = now.clone();
                        move || now.load(SeqCst)
                    }),
                );
                assert_eq!(cache.get(false).await.unwrap()[0]["id"], "0");
                now.store(60_000, SeqCst);
                assert_eq!(cache.get(false).await.unwrap()[0]["id"], "0");
                started.notified().await;
                if reset {
                    cache.reset_gateway();
                    cache.reset_gateway();
                } else {
                    cache.invalidate();
                }
                let normal = cache.get(false);
                let forced = cache.get(true);
                tokio::task::yield_now().await;
                assert_eq!(rounds.load(SeqCst), 2);
                release.notify_one();
                let expected = if reset { "2" } else { "1" };
                for rows in [normal.await, forced.await, cache.get(false).await] {
                    assert_eq!(rows.unwrap()[0]["id"], expected);
                }
                assert_eq!(rounds.load(SeqCst), if reset { 3 } else { 2 });
            })
            .await
            .expect("snapshot readers must complete");
        }
    }
}
