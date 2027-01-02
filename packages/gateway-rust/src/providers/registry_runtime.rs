//! `ProviderRuntime` view over the real provider registry and user model settings.
use super::{
    contracts::ProviderAuthStatus,
    model_fetchers::ModelFetchers,
    provider_auth::AuthResult,
    registry::{ProviderAdapter, ProviderRegistry},
    snapshot::{ProviderSnapshotCache, SnapshotProvider},
};
use crate::{
    routes::providers::{GatewayProviderListing, ProviderRuntime, SettingsStore},
    services::jait_models::{self, JaitModelsConfig, ListJaitModelsOptions, ProviderModelInfo},
};
use futures_util::{StreamExt, future::BoxFuture};
use serde_json::Value;
use std::{collections::HashMap, sync::Arc};

pub struct RegistryRuntime {
    pub registry: ProviderRegistry,
    pub snapshot: ProviderSnapshotCache,
    pub settings: Arc<dyn SettingsStore>,
    pub fetchers: ModelFetchers,
    pub config: JaitModelsConfig,
}

/// Only globally visible gateway commands can share a cache. Owned accounts
/// are resolved separately on every request so deletes, renames and changes of
/// ownership cannot expose an earlier user's snapshot.
pub fn gateway_snapshot(registry: ProviderRegistry) -> ProviderSnapshotCache {
    ProviderSnapshotCache::new(
        Arc::new(move || {
            registry
                .list()
                .into_iter()
                .filter(|adapter| {
                    adapter.owner_user_id().is_none()
                        && adapter
                            .execution_node_id()
                            .is_none_or(|node| node == "gateway")
                })
                .map(|adapter| {
                    let info = adapter.clone();
                    SnapshotProvider {
                        id: adapter.id().to_owned(),
                        provider_type: None,
                        info: Arc::new(move || info.info()),
                        availability: Arc::new(move || {
                            let check = adapter.check_availability();
                            Box::pin(async move { Ok(check.await.is_ok()) })
                        }),
                        // Account credentials must never be materialized in a shared
                        // snapshot. An explicit auth/status request probes the agent.
                        auth: None,
                    }
                })
                .collect()
        }),
        crate::time::default_clock(),
    )
}

type ProviderRow = (Arc<dyn ProviderAdapter>, Value);

const PICKER_AUTH_BUDGET: std::time::Duration = std::time::Duration::from_millis(200);

fn probe_gateway_provider(
    (provider, snapshot_row): (Arc<dyn ProviderAdapter>, Option<Value>),
) -> BoxFuture<'static, ProviderRow> {
    // All rows are prepared together. Spend the budget once, including time
    // queued behind other rows in the bounded stream.
    let deadline = tokio::time::Instant::now() + PICKER_AUTH_BUDGET;
    Box::pin(async move {
        let mut row = if let Some(row) = snapshot_row {
            row
        } else {
            let mut row = provider.info();
            let available = provider.check_availability().await;
            row["installed"] = Value::Bool(available.is_ok());
            if let Err(reason) = available {
                row["unavailableReason"] = Value::String(reason);
            }
            row
        };
        row["available"] = row["installed"].clone();
        if row["installed"] != true {
            if row["unavailableReason"].is_null() {
                row["unavailableReason"] =
                    Value::String("Provider command is unavailable on the gateway".into());
            }
        } else if let Some(status) = provider.picker_auth_status()
            && let Ok(Ok(status)) = tokio::time::timeout_at(deadline, status).await
        {
            if status.authenticated == Some(false) {
                row["available"] = Value::Bool(false);
                row["unavailableReason"] = Value::String("Login required".into());
            }
            // The picker advertises capabilities. Pending login errors belong
            // only in the authenticated status response.
            row["auth"] = serde_json::json!(crate::runtime::api_contracts::ProviderAuthInfo::from(
                status
            ));
        }
        (provider, row)
    })
}

async fn collect_provider_probes(probes: Vec<BoxFuture<'static, ProviderRow>>) -> Vec<ProviderRow> {
    let mut pending = futures_util::stream::iter(probes).buffered(4);
    let mut rows = Vec::new();
    while let Some(row) = pending.next().await {
        rows.push(row);
    }
    rows
}

impl ProviderRuntime for RegistryRuntime {
    fn list(&self) -> Vec<Value> {
        self.registry.list().iter().map(|p| p.info()).collect()
    }
    fn gateway_providers(
        &self,
        user: &str,
        force: bool,
    ) -> BoxFuture<'static, GatewayProviderListing> {
        let pending = self.snapshot.get(force);
        let registry = self.registry.clone();
        let user = user.to_owned();
        Box::pin(async move {
            let probes = registry
                .list()
                .into_iter()
                .filter(|provider| {
                    provider.owner_user_id() == Some(&user)
                        && provider
                            .execution_node_id()
                            .is_none_or(|node| node == "gateway")
                })
                .map(|provider| probe_gateway_provider((provider, None)))
                .collect::<Vec<_>>();
            let accounts = collect_provider_probes(probes);
            let global = async {
                let Ok(snapshot) = pending.await else {
                    return Vec::new();
                };
                let probes = snapshot
                    .iter()
                    .filter_map(|entry| {
                        let provider = registry.get_for_user(entry["id"].as_str()?, &user)?;
                        provider
                            .owner_user_id()
                            .is_none()
                            .then(|| probe_gateway_provider((provider, Some(entry.clone()))))
                    })
                    .collect::<Vec<_>>();
                collect_provider_probes(probes).await
            };
            let (global, accounts) = tokio::join!(global, accounts);
            // The route may still be waiting on paired devices and account reads.
            // A replacement can reuse the same ID while those reads finish.
            let listing: GatewayProviderListing = Box::new(move || {
                global
                    .into_iter()
                    .chain(accounts)
                    .filter_map(|(provider, row)| {
                        let active = registry.get_for_user(provider.id(), &user)?;
                        Arc::ptr_eq(&active, &provider).then_some(row)
                    })
                    .collect()
            });
            listing
        })
    }
    fn is_visible_to(&self, id: &str, user: &str) -> bool {
        self.registry.is_visible_to(id, user)
    }
    fn list_models(
        &self,
        id: &str,
        user: &str,
        refresh_ollama: bool,
    ) -> BoxFuture<'static, Result<Vec<Value>, String>> {
        let Some(provider) = self.registry.get_for_user(id, user) else {
            return Box::pin(async { Err("Unknown provider".into()) });
        };
        let fallback = provider.catalogue_models();
        let (id, user) = (id.to_owned(), user.to_owned());
        let settings = self.settings.clone();
        let fetchers = self.fetchers.clone();
        let config = self.config.clone();
        Box::pin(async move {
            let models = fallback.await?;
            if id != "jait" {
                return Ok(models);
            }
            let fallback: Vec<ProviderModelInfo> = models
                .into_iter()
                .filter_map(|m| serde_json::from_value(m).ok())
                .collect();
            let keys: HashMap<String, String> = settings
                .api_keys(&user)
                .await
                .into_iter()
                .filter_map(|(k, v)| v.as_str().map(|v| (k, v.to_owned())))
                .collect();
            let models = jait_models::list_jait_models(
                &ListJaitModelsOptions {
                    config: &config,
                    api_keys: Some(&keys),
                    fallback_models: &fallback,
                    include_cloud: Some(true),
                    refresh_ollama: Some(refresh_ollama),
                },
                &fetchers,
            )
            .await;
            Ok(models
                .into_iter()
                .filter_map(|m| serde_json::to_value(m).ok())
                .collect())
        })
    }
    fn auth_status(
        &self,
        id: &str,
        user: &str,
    ) -> BoxFuture<'static, Result<Option<ProviderAuthStatus>, String>> {
        let provider = self.registry.get_for_user(id, user);
        Box::pin(async move {
            let Some(status) = provider
                .as_ref()
                .and_then(|provider| provider.get_auth_status())
            else {
                return Ok(None);
            };
            status.await.map(Some)
        })
    }
    fn start_login(
        &self,
        id: &str,
        user: &str,
    ) -> BoxFuture<'static, Result<Option<AuthResult>, String>> {
        let provider = self.registry.get_for_user(id, user);
        let owner = user.to_string();
        Box::pin(async move {
            match provider
                .as_ref()
                .and_then(|provider| provider.auth_login(&owner))
            {
                Some(result) => result.await.map(Some),
                None => Ok(None),
            }
        })
    }
    fn logout(
        &self,
        id: &str,
        user: &str,
    ) -> BoxFuture<'static, Result<Option<AuthResult>, String>> {
        let provider = self.registry.get_for_user(id, user);
        Box::pin(async move {
            match provider
                .as_ref()
                .and_then(|provider| provider.auth_logout())
            {
                Some(result) => result.await.map(Some),
                None => Ok(None),
            }
        })
    }
    fn send_login_input(&self, id: &str, user: &str, code: &str) -> bool {
        self.registry
            .get_for_user(id, user)
            .is_some_and(|provider| provider.forward_login_input(user, code))
    }
    fn reset_models(&self, user: &str) {
        for adapter in self.registry.list() {
            if adapter.owner_user_id().is_none_or(|owner| owner == user) {
                adapter.invalidate_catalogue();
            }
        }
        self.snapshot.reset_gateway();
        self.fetchers.reset();
    }
    fn info(&self, id: &str, user: &str) -> Option<Value> {
        self.registry.get_for_user(id, user).map(|p| p.info())
    }
}

#[cfg(test)]
mod picker_deadline;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::{contracts::ProviderFuture, provider_auth::DEVICE_PROVIDER_AUTH};

    struct TestProvider(Option<bool>);

    impl ProviderAdapter for TestProvider {
        fn id(&self) -> &str {
            "fixture"
        }

        fn info(&self) -> Value {
            serde_json::json!({"id": self.id(), "auth": {"login": true}})
        }

        fn check_availability(&self) -> BoxFuture<'static, Result<(), String>> {
            Box::pin(async { Ok(()) })
        }

        fn get_auth_status(&self) -> Option<ProviderFuture<'_, ProviderAuthStatus>> {
            let authenticated = self.0;
            Some(Box::pin(async move {
                Ok(ProviderAuthStatus {
                    capabilities: DEVICE_PROVIDER_AUTH,
                    authenticated,
                    detail: None,
                    username: None,
                    login_error: None,
                })
            }))
        }
    }

    #[tokio::test]
    async fn gateway_picker_rows_include_probed_auth_for_cached_and_owned_providers() {
        for authenticated in [Some(true), Some(false), None] {
            let provider = Arc::new(TestProvider(authenticated));
            let mut cached = provider.info();
            cached["installed"] = Value::Bool(true);
            let rows = collect_provider_probes(vec![
                probe_gateway_provider((provider.clone(), Some(cached))),
                probe_gateway_provider((provider, None)),
            ])
            .await;
            for (_, row) in rows {
                assert_eq!(
                    row["auth"]["authenticated"],
                    serde_json::json!(authenticated)
                );
                assert_eq!(row["available"], authenticated != Some(false));
                assert_eq!(row["installed"], true);
            }
        }
    }

    #[tokio::test]
    async fn gateway_listing_rechecks_adapters_after_discovery() {
        use crate::providers::model_fetchers::SystemCatalogueHttp;

        struct Settings;
        impl SettingsStore for Settings {}

        struct Account(&'static str, &'static str, bool);
        impl ProviderAdapter for Account {
            fn id(&self) -> &str {
                self.0
            }
            fn owner_user_id(&self) -> Option<&str> {
                Some(self.1)
            }
            fn info(&self) -> Value {
                serde_json::json!({"id": self.id(), "auth": {"authenticated": self.2}})
            }
            fn check_availability(&self) -> BoxFuture<'static, Result<(), String>> {
                Box::pin(async { Ok(()) })
            }
        }

        let registry = ProviderRegistry::default();
        for id in ["first", "replaced", "removed", "transferred", "last"] {
            registry.register(Arc::new(Account(id, "owner", true)));
        }
        let runtime = RegistryRuntime {
            snapshot: gateway_snapshot(registry.clone()),
            registry: registry.clone(),
            settings: Arc::new(Settings),
            fetchers: ModelFetchers::new(
                Arc::new(SystemCatalogueHttp::with_client(reqwest::Client::new())),
                None,
            ),
            config: JaitModelsConfig::default(),
        };
        let listing = runtime.gateway_providers("owner", false).await;
        registry.register(Arc::new(Account("replaced", "owner", false)));
        assert!(registry.unregister("removed").await.unwrap());
        registry.register(Arc::new(Account("transferred", "other", false)));
        assert!(runtime.is_visible_to("replaced", "owner"));

        let summary = |rows: Vec<Value>| {
            rows.into_iter()
                .map(|row| {
                    (
                        row["id"].as_str().unwrap().to_owned(),
                        row["auth"]["authenticated"].as_bool().unwrap(),
                    )
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            summary(listing()),
            [("first".to_owned(), true), ("last".to_owned(), true)]
        );
        let current = runtime.gateway_providers("owner", false).await;
        assert_eq!(
            summary(current()),
            [
                ("first".to_owned(), true),
                ("replaced".to_owned(), false),
                ("last".to_owned(), true)
            ]
        );
        let other = runtime.gateway_providers("other", false).await;
        assert_eq!(summary(other()), [("transferred".to_owned(), false)]);
    }
}
