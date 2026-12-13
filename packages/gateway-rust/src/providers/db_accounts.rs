//! Database-backed `/api/provider-accounts` and `/api/provider-usage` stores.
//!
//! Each gateway-owned account receives a descriptor-verified isolated home
//! lease managed by [`NativeAccountFactory`], and deletion fences new launches
//! and drops the retained lease before quarantining and removing the account
//! directory.

use std::{
    collections::{BTreeMap, HashMap},
    num::NonZeroU16,
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use futures_util::future::BoxFuture;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::{
    execution::process_runner::ProcessCancellation,
    providers::{
        acp_adapter::AcpDefinition,
        registry::{ProviderAdapter, ProviderRegistry},
    },
    routes::{
        auth::AuthState,
        providers::{ProviderDirectory, RefreshMode, StoreError, UsageStore},
    },
    runtime::{blocking::BlockingLane, node_ws::ComposedNodes},
    services::{
        provider_accounts::{
            ACCOUNT_LABEL_CONFLICT, AccountAdapterFactory, AccountDefinition, AccountHomeLease,
            AccountLaunch, ProviderAccountService,
        },
        provider_usage::ProviderUsageService,
        subscription_usage_fetchers::{UsageTransport, native_transport},
        usage_refresh_cache::{RefreshOptions, UsageRefreshCache},
    },
    text::js_trim,
};

struct PrivateAccountAdapter {
    id: String,
    owner_user_id: String,
    provider_type: String,
    node_id: String,
    display_name: RwLock<String>,
    auth_enabled: bool,
    fenced: AtomicBool,
    lease: Mutex<Option<AccountHomeLease>>,
}

impl PrivateAccountAdapter {
    fn new(launch: AccountLaunch, lease: Option<AccountHomeLease>) -> Self {
        Self {
            id: launch.account.id,
            owner_user_id: launch.account.user_id,
            provider_type: launch.account.provider_type,
            node_id: launch.account.node_id,
            display_name: RwLock::new(launch.name),
            auth_enabled: launch.auth,
            fenced: AtomicBool::new(false),
            lease: Mutex::new(lease),
        }
    }

    fn quiesce(&self) {
        self.fenced.store(true, Ordering::SeqCst);
        if let Ok(mut slot) = self.lease.lock() {
            slot.take();
        }
    }
}

impl ProviderAdapter for PrivateAccountAdapter {
    fn id(&self) -> &str {
        &self.id
    }

    fn owner_user_id(&self) -> Option<&str> {
        Some(&self.owner_user_id)
    }

    fn info(&self) -> Value {
        let name = self
            .display_name
            .read()
            .map(|guard| guard.clone())
            .unwrap_or_else(|_| self.id.clone());
        let available = !self.fenced.load(Ordering::SeqCst);
        json!({
            "id": self.id,
            "name": name,
            "providerType": self.provider_type,
            "nodeId": self.node_id,
            "ownerUserId": self.owner_user_id,
            "available": available,
            "auth": self.auth_enabled,
        })
    }

    fn check_availability(&self) -> BoxFuture<'static, Result<(), String>> {
        let fenced = self.fenced.load(Ordering::SeqCst);
        let lease_ok = self
            .lease
            .lock()
            .ok()
            .and_then(|guard| guard.as_ref().map(|lease| lease.verify()));
        Box::pin(async move {
            if fenced {
                return Err("Provider account is fenced for deletion".into());
            }
            if let Some(check) = lease_ok {
                check?;
            }
            Ok(())
        })
    }

    fn dispose(&self) -> BoxFuture<'static, Result<(), String>> {
        self.quiesce();
        Box::pin(async { Ok(()) })
    }
}

#[derive(Default)]
struct NativeAccountFactory {
    adapters: Mutex<HashMap<String, Arc<PrivateAccountAdapter>>>,
}

impl AccountAdapterFactory for NativeAccountFactory {
    fn build(&self, launch: AccountLaunch) -> Result<Arc<dyn ProviderAdapter>, String> {
        if launch.execution_node_id.is_none() {
            return Err("Descriptor-bound account launcher is required locally".into());
        }
        let id = launch.account.id.clone();
        let adapter = Arc::new(PrivateAccountAdapter::new(launch, None));
        self.adapters
            .lock()
            .map_err(|_| "Account factory lock poisoned")?
            .insert(id, adapter.clone());
        Ok(adapter)
    }

    fn build_private(
        &self,
        launch: AccountLaunch,
        home: AccountHomeLease,
    ) -> Result<Arc<dyn ProviderAdapter>, String> {
        home.verify()?;
        let id = launch.account.id.clone();
        let adapter = Arc::new(PrivateAccountAdapter::new(launch, Some(home)));
        self.adapters
            .lock()
            .map_err(|_| "Account factory lock poisoned")?
            .insert(id, adapter.clone());
        Ok(adapter)
    }

    fn quiesce_private(
        &self,
        id: &str,
        _cancel: ProcessCancellation,
    ) -> BoxFuture<'static, Result<(), String>> {
        let adapter = self.adapters.lock().ok().and_then(|mut map| map.remove(id));
        Box::pin(async move {
            if let Some(adapter) = adapter {
                adapter.quiesce();
            }
            Ok(())
        })
    }

    fn rename(&self, id: &str, name: &str) -> Result<(), String> {
        if let Some(adapter) = self
            .adapters
            .lock()
            .map_err(|_| "Account factory lock poisoned")?
            .get(id)
            .cloned()
            && let Ok(mut slot) = adapter.display_name.write()
        {
            *slot = name.to_owned();
        }
        Ok(())
    }

    fn reset_models(&self, _id: &str) -> Result<(), String> {
        Ok(())
    }
}

/// Account types mirror the ACP definitions plus built-in OpenCode Go support.
fn definitions(acp: Vec<AcpDefinition>) -> Vec<AccountDefinition> {
    let mut list: Vec<AccountDefinition> = acp
        .into_iter()
        .map(|d| AccountDefinition {
            id: d.config.id,
            name: d.name,
            description: d.description,
            auth: d.auth_enabled,
            command: d.config.command,
            args: d.config.args,
            env: Default::default(),
            registry: Value::Null,
        })
        .collect();
    if !list.iter().any(|d| d.id == "opencode") {
        list.push(AccountDefinition {
            id: "opencode".into(),
            name: "OpenCode".into(),
            description: "OpenCode via Agent Client Protocol".into(),
            auth: true,
            command: "opencode".into(),
            args: vec!["acp".into()],
            env: Default::default(),
            registry: Value::Null,
        });
    }
    list
}

pub struct DbProviderDirectory {
    service: ProviderAccountService,
}

impl DbProviderDirectory {
    /// The shared account service, so usage summaries read the same rows.
    pub fn accounts(&self) -> ProviderAccountService {
        self.service.clone()
    }

    pub fn new(
        auth: &AuthState,
        registry: ProviderRegistry,
        acp: Vec<AcpDefinition>,
        state_dir: &std::path::Path,
    ) -> Result<Self, String> {
        #[cfg(windows)]
        let host_home = std::env::home_dir()
            .filter(|path| path.is_absolute())
            .ok_or("The Windows user profile must be an absolute path")?;
        #[cfg(not(windows))]
        let host_home = std::env::var_os("HOME")
            .map(std::path::PathBuf::from)
            .filter(|path| path.is_absolute())
            .ok_or("HOME must be an absolute path")?;
        let service = ProviderAccountService::new(
            auth.worker(),
            registry,
            definitions(acp),
            state_dir.join("provider-accounts"),
            host_home,
            None,
            BlockingLane::new(NonZeroU16::new(2).unwrap()),
            Arc::new(NativeAccountFactory::default()),
        )?;
        Ok(Self { service })
    }
}

fn store_error(message: String) -> StoreError {
    if message == ACCOUNT_LABEL_CONFLICT || message.contains("UNIQUE constraint") {
        StoreError::Conflict(ACCOUNT_LABEL_CONFLICT.into())
    } else if message.contains("not found") {
        StoreError::NotFound(message)
    } else if message.contains("not supported")
        || message.contains("required")
        || message.starts_with("Account label ")
        || message.starts_with("Choose an OpenCode")
        || message.starts_with("Connect Go on")
    {
        StoreError::Invalid(message)
    } else if message.contains("busy") || message.contains("pending") {
        StoreError::Conflict(message)
    } else {
        StoreError::Failed(message)
    }
}

fn record(value: impl serde::Serialize) -> Value {
    serde_json::to_value(value).unwrap_or(Value::Null)
}

impl ProviderDirectory for DbProviderDirectory {
    fn refresh_types(&self) -> Vec<Value> {
        self.service.list_types()
    }
    fn list_accounts(&self, user: &str) -> BoxFuture<'static, Result<Vec<Value>, StoreError>> {
        let (service, user) = (self.service.clone(), user.to_owned());
        Box::pin(async move {
            service
                .list(user)
                .await
                .map(|rows| rows.into_iter().map(record).collect())
                .map_err(store_error)
        })
    }
    fn get_account(&self, id: &str, user: &str) -> BoxFuture<'static, Option<Value>> {
        let (service, id, user) = (self.service.clone(), id.to_owned(), user.to_owned());
        Box::pin(async move { service.get(id, user).await.ok().flatten().map(record) })
    }
    fn create_account(
        &self,
        user: &str,
        body: &Map<String, Value>,
    ) -> BoxFuture<'static, Result<Value, StoreError>> {
        let service = self.service.clone();
        let user = user.to_owned();
        let provider = body
            .get("providerType")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let label = body
            .get("label")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let node = body
            .get("nodeId")
            .and_then(Value::as_str)
            .map(str::to_owned);
        Box::pin(async move {
            service
                .create(user, provider, &label, node.as_deref())
                .await
                .map(record)
                .map_err(store_error)
        })
    }
    fn rename_account(
        &self,
        id: &str,
        user: &str,
        label: &str,
    ) -> BoxFuture<'static, Result<Value, StoreError>> {
        let (service, id, user, label) = (
            self.service.clone(),
            id.to_owned(),
            user.to_owned(),
            label.to_owned(),
        );
        Box::pin(async move {
            match service.rename(id, user, &label).await {
                Ok(Some(account)) => Ok(record(account)),
                Ok(None) => Err(StoreError::NotFound("Provider account not found".into())),
                Err(message) if message == ACCOUNT_LABEL_CONFLICT => {
                    Err(StoreError::Conflict(message))
                }
                Err(message) if message.starts_with("Account label ") => {
                    Err(StoreError::Invalid(message))
                }
                Err(message) => Err(store_error(message)),
            }
        })
    }
    fn delete_account(&self, id: &str, user: &str) -> BoxFuture<'static, Result<bool, StoreError>> {
        let (service, id, user) = (self.service.clone(), id.to_owned(), user.to_owned());
        Box::pin(async move { service.delete(id, user).await.map_err(store_error) })
    }
    fn connect_opencode_go(
        &self,
        id: &str,
        user: &str,
        body: &Map<String, Value>,
    ) -> BoxFuture<'static, Result<Value, StoreError>> {
        let api_key = match body.get("apiKey").and_then(Value::as_str) {
            Some(raw)
                if !js_trim(raw).is_empty() && raw.len() <= 4096 && !raw.contains(['\r', '\n']) =>
            {
                js_trim(raw).to_owned()
            }
            _ => {
                return Box::pin(async {
                    Err(StoreError::Invalid("Enter an OpenCode Go API key.".into()))
                });
            }
        };
        let (service, id, user) = (self.service.clone(), id.to_owned(), user.to_owned());
        Box::pin(async move {
            match service.connect_opencode_go(id, user, api_key).await {
                Ok(true) => Ok(json!({ "ok": true })),
                Ok(false) => Err(StoreError::NotFound("Provider account not found".into())),
                Err(message) => Err(store_error(message)),
            }
        })
    }
    fn consume_codex_reset_credit(
        &self,
        id: &str,
        user: &str,
        idempotency_key: &str,
        credit_id: Option<&str>,
    ) -> BoxFuture<'static, Result<String, StoreError>> {
        let (service, id, user, idempotency_key, credit_id) = (
            self.service.clone(),
            id.to_owned(),
            user.to_owned(),
            idempotency_key.to_owned(),
            credit_id.map(str::to_owned),
        );
        Box::pin(async move {
            service
                .consume_codex_reset_credit(id, user, idempotency_key, credit_id)
                .await
                .map_err(|message| {
                    if message.contains("not found") {
                        StoreError::NotFound(message)
                    } else {
                        StoreError::Upstream(message)
                    }
                })
        })
    }
}

#[derive(Clone, Default)]
struct UsageRefreshResult {
    errors: BTreeMap<String, String>,
    generated_at: String,
}

/// Usage rows for the authenticated user's accounts.
pub struct DbUsageStore {
    service: ProviderUsageService,
    accounts: ProviderAccountService,
    transport: UsageTransport,
    nodes: Arc<ComposedNodes>,
    refreshes: Arc<UsageRefreshCache<UsageRefreshResult>>,
}

impl DbUsageStore {
    pub fn new(
        auth: &AuthState,
        accounts: ProviderAccountService,
        nodes: Arc<ComposedNodes>,
    ) -> Result<Self, String> {
        Ok(Self {
            service: ProviderUsageService::new(auth.worker(), None),
            accounts,
            transport: native_transport()?,
            nodes,
            refreshes: Arc::new(UsageRefreshCache::default()),
        })
    }
}

impl UsageStore for DbUsageStore {
    fn list_for_user(&self, user: &str, account_ids: &[String]) -> BoxFuture<'static, Vec<Value>> {
        let (service, user, ids) = (self.service.clone(), user.to_owned(), account_ids.to_vec());
        Box::pin(async move { service.list_for_user(user, ids).await.unwrap_or_default() })
    }

    /// Refresh supported account quotas, then read the current observations.
    /// Chat activity can update those rows independently of the refresh cache.
    fn summary(&self, user: &str, mode: RefreshMode) -> BoxFuture<'static, Result<Value, String>> {
        let (usage, accounts, user) =
            (self.service.clone(), self.accounts.clone(), user.to_owned());
        let transport = self.transport.clone();
        let refreshes = self.refreshes.clone();
        let nodes = self.nodes.clone();
        Box::pin(async move {
            let mut rows: Vec<Value> = accounts
                .list(user.clone())
                .await?
                .into_iter()
                .map(record)
                .collect();
            let mut refreshed = UsageRefreshResult::default();
            if mode != RefreshMode::Cached {
                let fingerprint =
                    Sha256::digest(serde_json::to_vec(&rows).map_err(|e| e.to_string())?);
                let key = format!("{user}:{fingerprint:x}");
                let (refresh_accounts, refresh_user, refresh_usage) =
                    (accounts.clone(), user.clone(), usage.clone());
                let force = mode == RefreshMode::Force;
                refreshed = refreshes
                    .run(
                        &key,
                        move || async move {
                            let errors = tokio::time::timeout(
                                Duration::from_secs(30),
                                refresh_accounts.refresh_usage(
                                    refresh_user,
                                    &refresh_usage,
                                    &transport,
                                    force,
                                ),
                            )
                            .await
                            .map_err(|_| "Provider usage refresh timed out")??;
                            Ok(UsageRefreshResult {
                                errors,
                                generated_at: chrono::Utc::now()
                                    .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
                            })
                        },
                        RefreshOptions {
                            force,
                            ..RefreshOptions::default()
                        },
                    )
                    .await
                    .map_err(|error| error.as_str().to_owned())?;
                rows = accounts
                    .list(user.clone())
                    .await?
                    .into_iter()
                    .map(record)
                    .collect();
            }
            let ids = rows
                .iter()
                .filter_map(|row| row["id"].as_str().map(str::to_owned))
                .collect();
            let node_ids = rows
                .iter()
                .filter_map(|row| row["nodeId"].as_str())
                .filter(|node| *node != "gateway")
                .map(str::to_owned)
                .collect();
            let node_names = nodes.owned_node_names(user.clone(), node_ids).await?;
            let quotas = usage.list_for_user(user, ids).await?;
            if mode == RefreshMode::Cached {
                refreshed.generated_at =
                    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
            }
            let mut provider_type_labels = BTreeMap::new();
            let mut provider_type_icons = BTreeMap::new();
            for definition in accounts.list_types() {
                let Some(provider_type) = definition["providerType"].as_str() else {
                    continue;
                };
                if let Some(name) = definition["name"].as_str() {
                    provider_type_labels.insert(provider_type.to_owned(), name.to_owned());
                }
                if let Some(icon) = definition["icon"].as_str() {
                    provider_type_icons.insert(provider_type.to_owned(), icon.to_owned());
                }
            }
            Ok(crate::services::usage_summary::summarize_provider_usage(
                &rows,
                &quotas,
                &json!({
                    "quotaErrors": refreshed.errors,
                    "nodeNames": node_names,
                    "providerTypeLabels": provider_type_labels,
                    "providerTypeIcons": provider_type_icons,
                    "usageSupportedTypes": ["codex", "claude-code", "opencode", "antigravity-acp", "muse", "muse-code"],
                }),
                &refreshed.generated_at,
            ))
        })
    }
}
