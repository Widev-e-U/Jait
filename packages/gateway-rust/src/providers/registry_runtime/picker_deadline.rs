use super::*;
use crate::providers::contracts::ProviderFuture;
use std::sync::atomic::{AtomicUsize, Ordering};

struct Slow {
    started: Arc<AtomicUsize>,
    installed: bool,
}

impl ProviderAdapter for Slow {
    fn id(&self) -> &str {
        "slow"
    }
    fn info(&self) -> Value {
        serde_json::json!({"id": self.id(), "auth": {"login":true}})
    }
    fn check_availability(&self) -> BoxFuture<'static, Result<(), String>> {
        let installed = self.installed;
        Box::pin(async move { installed.then_some(()).ok_or_else(|| "missing".to_owned()) })
    }
    fn picker_auth_status(&self) -> Option<ProviderFuture<'_, ProviderAuthStatus>> {
        self.started.fetch_add(1, Ordering::SeqCst);
        Some(Box::pin(std::future::pending()))
    }
}

#[tokio::test(start_paused = true)]
async fn slow_auth_has_one_budget_across_worker_waves_and_stays_unknown() {
    let started = Arc::new(AtomicUsize::new(0));
    let begin = tokio::time::Instant::now();
    let probes = (0..13)
        .map(|i| {
            let provider = Slow {
                started: started.clone(),
                installed: i != 12,
            };
            probe_gateway_provider((Arc::new(provider), None))
        })
        .collect();
    let rows = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        collect_provider_probes(probes),
    )
    .await
    .unwrap();
    assert!(begin.elapsed() >= PICKER_AUTH_BUDGET);
    assert!(begin.elapsed() <= PICKER_AUTH_BUDGET + std::time::Duration::from_millis(5));
    assert_eq!(started.load(Ordering::SeqCst), 12);
    assert_eq!(rows.len(), 13);
    for (i, (_, row)) in rows.into_iter().enumerate() {
        assert_eq!(row["installed"], i < 12);
        assert_eq!(row["available"], i < 12);
        assert_ne!(row["unavailableReason"], "Login required");
        assert!(row["auth"]["authenticated"].is_null());
    }
}
