//! `ProviderRuntime` view over the real provider registry and user model settings.
use super::{
    contracts::ProviderAuthStatus,
    model_fetchers::ModelFetchers,
    provider_auth::AuthResult,
    registry::ProviderRegistry,
    snapshot::{ProviderSnapshotCache, SnapshotProvider},
};
use crate::{
    routes::providers::{ProviderRuntime, SettingsStore},
    services::jait_models::{self, JaitModelsConfig, ListJaitModelsOptions, ProviderModelInfo},
};
use futures_util::future::BoxFuture;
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

impl ProviderRuntime for RegistryRuntime {
    fn list(&self) -> Vec<Value> {
        self.registry.list().iter().map(|p| p.info()).collect()
    }
    fn gateway_providers(&self, user: &str, force: bool) -> BoxFuture<'static, Vec<Value>> {
        let pending = self.snapshot.get(force);
        let registry = self.registry.clone();
        let user = user.to_owned();
        Box::pin(async move {
            let mut rows = Vec::new();
            if let Ok(snapshot) = pending.await {
                for entry in snapshot.iter() {
                    let Some(id) = entry["id"].as_str() else {
                        continue;
                    };
                    if !registry
                        .get_for_user(id, &user)
                        .is_some_and(|adapter| adapter.owner_user_id().is_none())
                    {
                        continue;
                    }
                    let mut row = entry.clone();
                    row["available"] = entry["installed"].clone();
                    if row["installed"] == false && row["unavailableReason"].is_null() {
                        row["unavailableReason"] =
                            Value::String("Provider command is unavailable on the gateway".into());
                    }
                    rows.push(row);
                }
            }
            let probes = registry
                .list()
                .into_iter()
                .filter(|provider| {
                    provider.owner_user_id() == Some(&user)
                        && provider
                            .execution_node_id()
                            .is_none_or(|node| node == "gateway")
                })
                .map(|provider| async move {
                    let mut row = provider.info();
                    let available = provider.check_availability().await;
                    row["installed"] = Value::Bool(available.is_ok());
                    row["available"] = row["installed"].clone();
                    if let Err(reason) = available {
                        row["unavailableReason"] = Value::String(reason);
                    }
                    (provider, row)
                })
                .collect::<Vec<_>>();
            use futures_util::StreamExt;
            let mut accounts = futures_util::stream::iter(probes).buffered(4);
            while let Some((provider, row)) = accounts.next().await {
                if registry
                    .get_for_user(provider.id(), &user)
                    .is_some_and(|active| Arc::ptr_eq(&active, &provider))
                {
                    rows.push(row);
                }
            }
            rows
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
        self.snapshot.invalidate();
        self.fetchers.reset();
    }
    fn info(&self, id: &str, user: &str) -> Option<Value> {
        self.registry.get_for_user(id, user).map(|p| p.info())
    }
}
