//! OpenRouter key checks for Auto. The account never goes into a model
//! description, a persisted choice, or the decision service's criteria.
use super::{COLD_CATALOG_WAIT, Candidate, ROUTING_BUDGET_MS};
use crate::{
    services::{
        backend_usage::BackendUsageRefresher,
        jait_models::{JaitBackend, JaitBackendInstanceConfig, JaitModelsConfig},
        subscription_usage_fetchers::UsageTransport,
        system_one::Cancellation,
    },
    text::js_trim,
};
use futures_util::{StreamExt, stream::FuturesUnordered};
use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

#[derive(PartialEq, Eq, Hash)]
pub(super) struct Account {
    id: String,
    key: Option<String>,
}

fn router_origin(value: &str) -> bool {
    let Ok(url) = url::Url::parse(value) else {
        return false;
    };
    matches!(url.scheme(), "http" | "https")
        && url.username().is_empty()
        && url.password().is_none()
        && url.host_str().is_some_and(|host| {
            host == "openrouter.ai"
                || host.strip_suffix(".openrouter.ai").is_some_and(|prefix| {
                    !prefix.is_empty() && prefix.bytes().all(|c| c.is_ascii_alphabetic())
                })
        })
}

pub(super) fn account(
    owner: &str,
    keys: &HashMap<String, String>,
    config: &JaitModelsConfig,
    backend: Option<JaitBackend>,
    instance_id: Option<&str>,
    instance: Option<&JaitBackendInstanceConfig>,
    model: &str,
) -> Option<Account> {
    let backend = backend?;
    let instance = instance.filter(|i| i.backend == backend);
    let setting = |name| keys.get(name).map(|s| js_trim(s)).filter(|s| !s.is_empty());
    let router_key = setting("OPENROUTER_API_KEY");
    let fallback = match backend {
        JaitBackend::OpenRouter => router_key,
        JaitBackend::OpenAi => {
            let url = instance
                .map(|i| i.base_url.as_str())
                .or_else(|| setting("OPENAI_BASE_URL"))
                .unwrap_or(&config.openai_base_url);
            if router_origin(url) {
                router_key
                    .or_else(|| setting("OPENAI_API_KEY"))
                    .or(Some(config.openai_api_key.as_str()))
            } else if instance_id.is_none() && model.contains('/') && router_key.is_some() {
                router_key
            } else {
                return None;
            }
        }
        _ => return None,
    };
    Some(Account {
        id: format!(
            "jait-backend:{owner}:{}",
            instance_id.unwrap_or("openrouter")
        ),
        key: instance
            .and_then(|i| i.api_key.as_deref())
            .or(fallback)
            .map(str::to_owned),
    })
}

pub(super) fn eligible(candidate: &Candidate) -> bool {
    candidate.router.is_none()
        || candidate.catalog_model_id.ends_with(":free")
        || candidate.catalog_model_id == "openrouter/free"
}

pub(super) async fn check(
    pool: &mut Vec<Candidate>,
    refresh: &BackendUsageRefresher,
    transport: &UsageTransport,
    signal: Option<&Cancellation>,
) {
    let accounts: HashSet<_> = pool.iter().filter_map(|c| c.router.clone()).collect();
    let budget = if pool.iter().any(|c| c.router.is_none()) {
        Duration::from_millis(ROUTING_BUDGET_MS)
    } else {
        COLD_CATALOG_WAIT
    };
    let mut available = HashSet::new();
    let mut pending = accounts
        .into_iter()
        .map(|account| async move {
            let response = refresh
                .open_router(&account.id, account.key.as_deref(), false, transport)
                .await;
            response
                .open_router_key_usage
                .is_some_and(|usage| usage.limit_remaining.is_none_or(|limit| limit > 0.))
                .then_some(account)
        })
        .collect::<FuturesUnordered<_>>();
    let cancelled = async {
        if let Some(signal) = signal {
            signal.cancelled().await;
        } else {
            std::future::pending::<()>().await;
        }
    };
    tokio::select! {
        biased;
        _ = cancelled => {}
        _ = tokio::time::sleep(budget) => {}
        _ = async {
            while let Some(result) = pending.next().await {
                if let Some(account) = result {
                    available.insert(account);
                }
            }
        } => {}
    }
    pool.retain_mut(|candidate| {
        candidate
            .router
            .take()
            .is_none_or(|a| available.contains(&a))
    });
}

pub(super) fn prefer_headroom(pool: &mut Vec<Candidate>) {
    fn has_headroom(candidate: &Candidate) -> bool {
        candidate.usage.as_ref().is_some_and(|usage| {
            usage.used_percent.is_some() && !usage.near_limit && !usage.using_overage
        })
    }
    if pool.iter().any(has_headroom) {
        pool.retain(has_headroom);
    }
}

#[cfg(test)]
mod tests {
    use super::super::{UsageInfo, tests::test_candidate};
    use super::*;
    use crate::services::subscription_usage_fetchers::UsageResponse;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    #[test]
    fn router_key_lookup_is_scoped_to_native_router_destinations() {
        let config = JaitModelsConfig::default();
        for url in [
            "https://openrouter.ai/api/v1",
            "https://api.openrouter.ai:443/",
        ] {
            assert!(router_origin(url));
        }
        for url in [
            "https://openrouter.ai.test.invalid",
            "https://notopenrouter.ai",
            "https://openrouter.ai@invalid.test",
            "file:///openrouter.ai",
        ] {
            assert!(!router_origin(url));
        }
        let mut keys = HashMap::from([("OPENAI_API_KEY".into(), "unrelated".to_owned())]);
        let lookup = |keys: &HashMap<String, String>| {
            account(
                "alice",
                keys,
                &config,
                Some(JaitBackend::OpenAi),
                None,
                None,
                "vendor/model",
            )
        };
        assert!(lookup(&keys).is_none());
        keys.insert("OPENROUTER_API_KEY".into(), " router ".to_owned());
        let profile = lookup(&keys).unwrap();
        assert_eq!(profile.id, "jait-backend:alice:openrouter");
        assert_eq!(profile.key.as_deref(), Some("router"));
        assert!(account("alice", &keys, &config, None, None, None, "vendor/model").is_none());
    }

    fn router_candidate(model: &str, id: &str) -> Candidate {
        let mut candidate = test_candidate(model, None, None);
        candidate.router = Some(Arc::new(Account {
            id: id.to_owned(),
            key: Some(id.to_owned()),
        }));
        candidate
    }

    #[tokio::test]
    async fn cancelled_router_check_never_dispatches_and_keeps_non_router_alternatives() {
        let signal = Cancellation::default();
        signal.abort("stopped");
        let transport: UsageTransport = Arc::new(|_| panic!("cancelled usage check dispatched"));
        let mut pool = vec![
            router_candidate("vendor/model:free", "cancelled"),
            test_candidate("other", None, None),
        ];
        check(
            &mut pool,
            &BackendUsageRefresher::new(None),
            &transport,
            Some(&signal),
        )
        .await;
        assert_eq!(pool.len(), 1);
        assert_eq!(pool[0].model, "other");
    }

    #[tokio::test]
    async fn slow_key_check_keeps_resolved_connections_and_respects_the_mixed_pool_budget() {
        let transport: UsageTransport = Arc::new(|request| {
            Box::pin(async move {
                if request.headers[0].1 == "Bearer slow" {
                    std::future::pending::<()>().await;
                }
                Ok(UsageResponse::with_chunks(
                    200,
                    vec![br#"{"data":{"usage":1,"limit_remaining":2}}"#.to_vec()],
                ))
            })
        });
        let mut pool = vec![
            router_candidate("slow:free", "slow"),
            router_candidate("ready:free", "ready"),
            test_candidate("other", None, None),
        ];
        tokio::time::timeout(
            Duration::from_millis(1500),
            check(
                &mut pool,
                &BackendUsageRefresher::new(None),
                &transport,
                None,
            ),
        )
        .await
        .expect("mixed pool stalled");
        assert_eq!(
            pool.iter().map(|c| c.model.as_str()).collect::<Vec<_>>(),
            ["ready:free", "other"]
        );
        assert!(pool.iter().all(|candidate| candidate.router.is_none()));
    }

    #[tokio::test]
    async fn filters_paid_expired_and_empty_balances_before_preferring_subscription_headroom() {
        let mut pool = vec![
            router_candidate("vendor/paid", "paid"),
            router_candidate("vendor/a:free", "zero"),
            router_candidate("vendor/b:free", "expired"),
            router_candidate("openrouter/free", "usable"),
            router_candidate("vendor/c:free", "usable"),
            test_candidate("other", None, None),
        ];
        pool.retain(eligible);
        let calls = Arc::new(AtomicUsize::new(0));
        let transport: UsageTransport = {
            let count = calls.clone();
            Arc::new(move |request| {
                count.fetch_add(1, Ordering::SeqCst);
                let body = match request.headers[0].1.as_str() {
                    "Bearer zero" => r#"{"data":{"usage":2,"limit_remaining":0}}"#,
                    "Bearer expired" => {
                        r#"{"data":{"usage":2,"limit_remaining":10,"expires_at":"2000-01-01"}}"#
                    }
                    "Bearer usable" => r#"{"data":{"usage":2,"limit_remaining":null}}"#,
                    _ => panic!("unexpected key usage request"),
                };
                Box::pin(async move {
                    Ok(UsageResponse::with_chunks(
                        200,
                        vec![body.as_bytes().to_vec()],
                    ))
                })
            })
        };
        check(
            &mut pool,
            &BackendUsageRefresher::new(None),
            &transport,
            None,
        )
        .await;
        assert_eq!(calls.load(Ordering::SeqCst), 3);
        assert_eq!(
            pool.iter().map(|c| c.model.as_str()).collect::<Vec<_>>(),
            ["openrouter/free", "vendor/c:free", "other"]
        );
        pool.last_mut().unwrap().usage = Some(UsageInfo {
            used_percent: Some(30),
            near_limit: false,
            using_overage: false,
        });
        prefer_headroom(&mut pool);
        assert_eq!(pool.len(), 1);
        assert_eq!(pool[0].model, "other");
    }
}
