//! Database-backed `/api/provider-accounts` and `/api/provider-usage` stores.
//!
//! Each gateway-owned account receives a descriptor-verified isolated home
//! lease managed by [`NativeAccountFactory`], and deletion fences new launches
//! and drops the retained lease before quarantining and removing the account
//! directory.

use std::{
    collections::{BTreeMap, HashMap},
    num::NonZeroU16,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicBool, Ordering},
    },
};

use futures_util::future::BoxFuture;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::{
    execution::process_runner::ProcessCancellation,
    providers::{
        account_process::AccountScope,
        acp_adapter::{AcpAdapter, AcpDefinition, AcpLaunch},
        acp_provider::AcpProviderConfig,
        contracts::{ProviderAuthStatus, ProviderFuture},
        provider_auth::{AuthCommandPool, AuthResult},
        registry::{ProviderAdapter, ProviderRegistry},
    },
    routes::{
        auth::AuthState,
        providers::{ProviderDirectory, RefreshMode, StoreError, UsageStore},
    },
    runtime::{blocking::BlockingLane, node_ws::ComposedNodes},
    services::{
        backend_usage::{BackendUsageRefresher, BackendUsageResult},
        jait_models::{JaitBackend, JaitBackendInstanceConfig, parse_jait_backend_instances},
        provider_accounts::{
            ACCOUNT_LABEL_CONFLICT, AccountAdapterFactory, AccountDefinition, AccountHomeLease,
            AccountLaunch, ProviderAccountRecord, ProviderAccountService,
            REFRESHABLE_USAGE_PROVIDERS,
        },
        provider_quota_fetchers::fetch_private_codex_rate_limits,
        provider_usage::ProviderUsageService,
        subscription_usage_fetchers::{UsageTransport, native_transport},
        usage_refresh_cache::{RefreshError, RefreshOptions, UsageRefreshCache},
        users::{UserService, UserSettings},
    },
    text::js_trim,
};

struct PrivateAccountAdapter {
    modes: Vec<String>,
    id: String,
    owner_user_id: String,
    provider_type: String,
    node_id: String,
    created_at: String,
    display_name: RwLock<String>,
    auth_enabled: bool,
    fenced: AtomicBool,
    local: Option<AcpAdapter>,
    scope: Option<AccountScope>,
}

impl PrivateAccountAdapter {
    fn new(
        launch: AccountLaunch,
        lease: Option<AccountHomeLease>,
        commands: &AuthCommandPool,
    ) -> Self {
        // A paired device receives metadata only, never a gateway-side process.
        let scope = lease.map(AccountScope::new);
        let local = scope.clone().map(|scope| {
            AcpAdapter::new(AcpDefinition {
                modes: launch.modes.clone(),
                config: AcpProviderConfig {
                    id: launch.account.id.clone(),
                    provider_type: launch.account.provider_type.clone(),
                    command: launch.command,
                    args: launch.args,
                    execution_node_id: None,
                },
                env: launch.env.into_iter().collect(),
                name: launch.name.clone(),
                description: String::new(),
                availability_command: None,
                auth_enabled: launch.auth,
                registry: Value::Null,
            })
            .with_auth_commands(commands.for_account(scope.clone()))
            .with_account(scope)
        });
        Self {
            modes: launch.modes,
            id: launch.account.id,
            owner_user_id: launch.account.user_id,
            provider_type: launch.account.provider_type,
            node_id: launch.account.node_id,
            created_at: launch.account.created_at,
            display_name: RwLock::new(launch.name),
            auth_enabled: launch.auth,
            fenced: AtomicBool::new(false),
            local,
            scope,
        }
    }

    fn active(&self) -> Option<&AcpAdapter> {
        self.local
            .as_ref()
            .filter(|_| !self.fenced.load(Ordering::SeqCst))
    }
}

impl ProviderAdapter for PrivateAccountAdapter {
    fn id(&self) -> &str {
        &self.id
    }

    fn execution_node_id(&self) -> Option<&str> {
        (self.node_id != "gateway").then_some(&self.node_id)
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
            "modes":self.modes,
            "auth": {"login":self.auth_enabled,"logout":false,"deviceCode":self.auth_enabled,"authenticated":null},
        })
    }

    fn check_availability(&self) -> BoxFuture<'static, Result<(), String>> {
        match self.active() {
            Some(adapter) => adapter.check_availability(),
            None => Box::pin(async { Err("The provider account cannot run locally".into()) }),
        }
    }
    fn paired_account_for_move(&self, user: &str, node: Option<&str>) -> Option<bool> {
        let device = self.execution_node_id()?;
        Some(
            !device.is_empty()
                && node == Some(device)
                && !user.is_empty()
                && user == self.owner_user_id
                && !self.fenced.load(Ordering::SeqCst),
        )
    }
    fn auth_login(&self, user: &str) -> Option<ProviderFuture<'_, AuthResult>> {
        if user != self.owner_user_id {
            return None;
        }
        self.active()?.auth_login(user)
    }
    fn auth_logout(&self) -> Option<ProviderFuture<'_, AuthResult>> {
        self.active()?.auth_logout()
    }
    fn get_auth_status(&self) -> Option<ProviderFuture<'_, ProviderAuthStatus>> {
        self.active()?.get_auth_status()
    }
    fn picker_auth_status(&self) -> Option<ProviderFuture<'_, ProviderAuthStatus>> {
        self.active()?.picker_auth_status()
    }
    fn forward_login_input(&self, user: &str, input: &str) -> bool {
        user == self.owner_user_id
            && self
                .active()
                .is_some_and(|adapter| adapter.forward_login_input(user, input))
    }
    fn acp_launch(&self) -> Option<AcpLaunch> {
        self.active()?.acp_launch()
    }
    fn catalogue_models(&self) -> BoxFuture<'static, Result<Vec<Value>, String>> {
        match self.active() {
            Some(adapter) => adapter.catalogue_models(),
            None => Box::pin(async { Err("The provider account cannot run locally".into()) }),
        }
    }
    fn invalidate_catalogue(&self) {
        if let Some(adapter) = self.active() {
            adapter.invalidate_catalogue()
        }
    }
    fn dispose(&self) -> BoxFuture<'static, Result<(), String>> {
        self.fenced.store(true, Ordering::SeqCst);
        match &self.local {
            Some(adapter) => adapter.dispose(),
            None => Box::pin(async { Ok(()) }),
        }
    }
}

struct NativeAccountFactory {
    commands: AuthCommandPool,
    adapters: Arc<Mutex<HashMap<String, Arc<PrivateAccountAdapter>>>>,
}

impl NativeAccountFactory {
    fn usage_adapter(&self, account: &ProviderAccountRecord) -> Option<Arc<PrivateAccountAdapter>> {
        let adapters = self.adapters.lock().ok()?;
        let adapter = adapters.get(&account.id)?;
        (account.node_id == "gateway"
            && adapter.owner_user_id == account.user_id
            && adapter.provider_type == account.provider_type
            && adapter.node_id == "gateway"
            && adapter.created_at == account.created_at
            && !adapter.fenced.load(Ordering::SeqCst))
        .then(|| adapter.clone())
    }
}

impl AccountAdapterFactory for NativeAccountFactory {
    fn build(&self, launch: AccountLaunch) -> Result<Arc<dyn ProviderAdapter>, String> {
        if launch.execution_node_id.is_none() {
            return Err("Descriptor-bound account launcher is required locally".into());
        }
        let id = launch.account.id.clone();
        let adapter = Arc::new(PrivateAccountAdapter::new(launch, None, &self.commands));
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
        let adapter = Arc::new(PrivateAccountAdapter::new(
            launch,
            Some(home),
            &self.commands,
        ));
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
        let id = id.to_owned();
        let adapters = self.adapters.clone();
        Box::pin(async move {
            // Keep the fence reachable on timeout so retry cannot skip a live child.
            let adapter = adapters
                .lock()
                .map_err(|_| "Account factory lock poisoned")?
                .get(&id)
                .cloned();
            if let Some(adapter) = adapter {
                adapter.dispose().await?;
                let mut entries = adapters
                    .lock()
                    .map_err(|_| "Account factory lock poisoned")?;
                if entries
                    .get(&id)
                    .is_some_and(|current| Arc::ptr_eq(current, &adapter))
                {
                    entries.remove(&id);
                }
            }
            Ok(())
        })
    }

    fn check_claude_session(&self, account: &ProviderAccountRecord) -> BoxFuture<'static, ()> {
        let adapter = self.usage_adapter(account);
        Box::pin(async move {
            if let Some(adapter) = adapter
                && adapter.provider_type == "claude-code"
                && let Some(scope) = &adapter.scope
                && let Some(executable) = usage_executable("claude")
            {
                // A concurrent login can also have completed. Only a fresh
                // credential read by the caller establishes success.
                let _ = crate::services::provider_quota_fetchers::check_private_claude_session(
                    scope,
                    &executable,
                )
                .await;
            }
        })
    }

    fn read_subscription_usage(
        &self,
        account: &ProviderAccountRecord,
    ) -> BoxFuture<'static, Result<Value, String>> {
        let adapter = self.usage_adapter(account);
        Box::pin(async move {
            let adapter = adapter.ok_or("Usage profile unavailable")?;
            let scope = adapter.scope.as_ref().ok_or("Usage profile unavailable")?;
            scope.verify()?;
            let result = match adapter.provider_type.as_str() {
                "mistral-vibe" => {
                    adapter
                        .local
                        .as_ref()
                        .ok_or("Vibe unavailable")?
                        .read_vibe_usage()
                        .await?
                }
                kind => {
                    let command = match kind {
                        "antigravity-acp" => "agy",
                        "muse" | "muse-code" => "muse",
                        _ => return Err("Unsupported usage provider".into()),
                    };
                    let muse = if command == "muse" {
                        adapter
                            .acp_launch()
                            .and_then(|launch| installed_muse(scope, &launch.config))
                    } else {
                        None
                    };
                    // Resolve account-local paths only inside the namespace. Never
                    // pass them as host bind mounts or interpolate them into a shell.
                    let (executable, args) = if let Some(muse) = muse {
                        (PathBuf::from("/usr/bin/env"), vec![muse])
                    } else {
                        let executable = usage_executable(command)
                            .ok_or_else(|| format!("{command} is unavailable on this gateway"))?;
                        (executable, Vec::new())
                    };
                    crate::services::provider_quota_fetchers::fetch_private_cli_usage(
                        scope,
                        &executable,
                        args,
                    )
                    .await
                    .map_err(|_| {
                        format!("Could not read {command} usage. Check this profile’s sign-in.")
                    })?
                }
            };
            scope.verify()?;
            Ok(result)
        })
    }

    fn read_codex_rate_limits(
        &self,
        account: &ProviderAccountRecord,
    ) -> BoxFuture<'static, Result<Value, String>> {
        let scope = self
            .usage_adapter(account)
            .filter(|adapter| adapter.provider_type == "codex")
            .and_then(|adapter| adapter.scope.clone());
        Box::pin(async move {
            let scope = scope.ok_or("Codex usage refresh failed")?;
            let executable = resolve_codex_usage_executable()
                .ok_or("The Codex CLI is unavailable on this gateway")?;
            fetch_private_codex_rate_limits(&scope, &executable).await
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

    fn reset_models(&self, id: &str) -> Result<(), String> {
        if let Some(adapter) = self
            .adapters
            .lock()
            .map_err(|_| "Account factory lock poisoned")?
            .get(id)
        {
            adapter.invalidate_catalogue()
        }
        Ok(())
    }
}

/// The registry installs the native Muse executable inside the account's
/// private namespace. The host's "muse" can be a shell shim pointing outside it.
#[cfg(target_os = "linux")]
pub(crate) fn installed_muse(scope: &AccountScope, config: &AcpProviderConfig) -> Option<String> {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    use std::os::unix::fs::PermissionsExt;

    if !config.uses_native_muse_host()
        || !Path::new(config.args.first()?).ends_with("dist/providers/acp-binary-launcher.js")
    {
        return None;
    }
    let spec: Value =
        serde_json::from_slice(&URL_SAFE_NO_PAD.decode(config.args.get(1)?).ok()?).ok()?;
    let id = spec["id"].as_str()?;
    if !matches!(id, "muse" | "muse-code")
        || !matches!(spec["cmd"].as_str(), Some("muse" | "./muse"))
    {
        return None;
    }
    let component = |name: &str| {
        spec[name].as_str().filter(|value| {
            !matches!(*value, "" | "." | "..")
                && value
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._-+".contains(&c))
        })
    };
    let relative = format!(
        ".jait/acp-agents/{id}/{}/{}/muse",
        component("version")?,
        component("target")?
    );
    scope.with_home(|home| {
        let metadata = home
            .open_regular(Path::new(&relative))
            .ok()?
            .metadata()
            .ok()?;
        (metadata.permissions().mode() & 0o111 != 0).then(|| format!("/home/agent/{relative}"))
    })
}

#[cfg(not(target_os = "linux"))]
fn installed_muse(_: &AccountScope, _: &AcpProviderConfig) -> Option<String> {
    None
}

fn resolve_codex_usage_executable() -> Option<String> {
    let configured = std::env::var("JAIT_CODEX_BIN").unwrap_or_default();
    let command = match js_trim(&configured) {
        "" => "codex",
        command => command,
    };
    let executable = usage_executable(command)?;
    // The global npm command is a JavaScript shim. Mount the actual native
    // binary inside the account, without mounting the host's package tree.
    let executable = if executable.ends_with("@openai/codex/bin/codex.js") {
        npm_codex_executable(&executable)?
    } else {
        executable
    };
    executable.into_os_string().into_string().ok()
}

fn usage_executable(command: &str) -> Option<PathBuf> {
    let path = Path::new(command);
    if path.is_absolute() {
        executable_path(path)
    } else if path.components().count() == 1 {
        std::env::split_paths(&std::env::var_os("PATH")?)
            .filter(|directory| directory.is_absolute())
            .find_map(|directory| executable_path(&directory.join(command)))
    } else {
        None
    }
}

fn executable_path(path: &Path) -> Option<PathBuf> {
    let path = path.canonicalize().ok()?;
    let metadata = path.metadata().ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o111 == 0 {
            return None;
        }
    }
    metadata.is_file().then_some(path)
}

fn npm_codex_executable(shim: &Path) -> Option<PathBuf> {
    let (dependency, target) = match std::env::consts::ARCH {
        "x86_64" => ("codex-linux-x64", "x86_64-unknown-linux-musl"),
        "aarch64" => ("codex-linux-arm64", "aarch64-unknown-linux-musl"),
        _ => return None,
    };
    let package = shim.parent()?.parent()?;
    let sibling_packages = package.parent()?;
    [
        package
            .join("node_modules/@openai")
            .join(dependency)
            .join("vendor"),
        sibling_packages.join(dependency).join("vendor"),
        package.join("vendor"),
    ]
    .iter()
    .find_map(|vendor| {
        let target = vendor.join(target);
        executable_path(&target.join("bin/codex"))
            .or_else(|| executable_path(&target.join("codex/codex")))
    })
}

/// Account types mirror the ACP definitions plus built-in OpenCode Go support.
fn definitions(acp: Vec<AcpDefinition>) -> Vec<AccountDefinition> {
    let mut list: Vec<AccountDefinition> = acp
        .into_iter()
        .map(|d| AccountDefinition {
            modes: d.modes,
            id: d.config.id,
            name: d.name,
            description: d.description,
            auth: d.auth_enabled,
            command: d.config.command,
            args: d.config.args,
            env: d.env.into_iter().collect(),
            registry: d.registry,
        })
        .collect();
    if !list.iter().any(|d| d.id == "opencode") {
        list.push(AccountDefinition {
            modes: vec!["full-access".into(), "supervised".into()],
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
        commands: AuthCommandPool,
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
            Arc::new(NativeAccountFactory {
                commands,
                adapters: Arc::default(),
            }),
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
    fn icon(&self, provider_type: &str) -> Option<String> {
        self.service
            .list_types()
            .into_iter()
            .find(|item| item["providerType"].as_str() == Some(provider_type))
            .and_then(|item| item["icon"].as_str().map(str::to_owned))
    }
    fn type_name(&self, provider_type: &str) -> Option<String> {
        self.service
            .list_types()
            .into_iter()
            .find(|item| item["providerType"].as_str() == Some(provider_type))
            .and_then(|item| item["name"].as_str().map(str::to_owned))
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
    auth: AuthState,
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
            auth: auth.clone(),
            service: auth.provider_usage.clone(),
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
    fn summary(
        &self,
        user: &str,
        mode: RefreshMode,
        profile: Option<String>,
    ) -> BoxFuture<'static, Result<Value, String>> {
        let (usage, accounts, user) =
            (self.service.clone(), self.accounts.clone(), user.to_owned());
        let transport = self.transport.clone();
        let refreshes = self.refreshes.clone();
        let nodes = self.nodes.clone();
        let auth = self.auth.clone();
        Box::pin(async move {
            let settings_owner = user.clone();
            let settings = auth
                .with_database(move |db| Ok(UserService::new(db).get_settings(&settings_owner)?))
                .await
                .map_err(|error| error.to_string())?;
            let matches_profile = |id: &str| profile.as_deref().is_none_or(|profile| profile == id);
            let backends: Vec<_> = backend_usage_profiles(&settings)
                .into_iter()
                .map(|backend| (format!("jait-backend:{user}:{}", backend.id), backend))
                .filter(|(id, _)| matches_profile(id))
                .collect();
            let read_account_rows = || async {
                Ok::<_, String>(
                    accounts
                        .list(user.clone())
                        .await?
                        .into_iter()
                        .map(record)
                        .collect::<Vec<_>>(),
                )
            };
            let rows = read_account_rows().await?;
            let keys: HashMap<_, _> = settings.api_keys.into_iter().collect();
            let force = mode == RefreshMode::Force;
            // Accounts and configured backends perform their independent checks concurrently.
            let router_transport = transport.clone();
            let account_refresh = async {
                if mode == RefreshMode::Cached
                    || !rows
                        .iter()
                        .any(|row| row["id"].as_str().is_some_and(matches_profile))
                {
                    return Ok::<_, String>((UsageRefreshResult::default(), rows));
                }
                let fingerprint =
                    Sha256::digest(serde_json::to_vec(&rows).map_err(|error| error.to_string())?);
                let key = format!("{user}:{fingerprint:x}");
                let (accounts, user, usage) = (accounts.clone(), user.clone(), usage.clone());
                let scoped_profile = profile.clone();
                let load = move || async move {
                    let errors = accounts
                        .refresh_usage_for_profile(
                            user,
                            &usage,
                            &transport,
                            force,
                            scoped_profile.as_deref(),
                        )
                        .await?;
                    Ok::<_, RefreshError>(UsageRefreshResult {
                        errors,
                        generated_at: chrono::Utc::now()
                            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
                    })
                };

                let refreshed = if profile.is_some() {
                    // Scoped checks share provider work directly. An aggregate may
                    // still hold older diagnostics for this account.
                    let refreshed = load().await.map_err(|error| error.as_str().to_owned())?;
                    refreshes.invalidate(&key);
                    refreshed
                } else {
                    refreshes
                        .run(
                            &key,
                            load,
                            RefreshOptions {
                                force,
                                ..RefreshOptions::default()
                            },
                        )
                        .await
                        .map_err(|error| error.as_str().to_owned())?
                };
                Ok((refreshed, read_account_rows().await?))
            };
            let backend_refresh = async {
                let backend_usage = BackendUsageRefresher::new(Some(usage.clone()));
                futures_util::future::join_all(backends.iter().map(|(id, backend)| {
                    let refresh = &backend_usage;
                    let keys = &keys;
                    let router_transport = &router_transport;
                    async move {
                        if mode == RefreshMode::Cached {
                            return BackendUsageResult::default();
                        }
                        if backend.backend == JaitBackend::OpenRouter {
                            let key = backend
                                .api_key
                                .as_deref()
                                .or_else(|| keys.get("OPENROUTER_API_KEY").map(String::as_str));
                            return refresh.open_router(id, key, force, router_transport).await;
                        }
                        if backend.backend == JaitBackend::Ollama {
                            refresh
                                .ollama(
                                    id,
                                    &backend.base_url,
                                    backend.api_key.as_deref(),
                                    keys,
                                    force,
                                )
                                .await
                        } else {
                            let key = backend
                                .api_key
                                .as_deref()
                                .map(js_trim)
                                .filter(|key| !key.is_empty())
                                .or_else(|| {
                                    keys.get("OPENCODE_GO_API_KEY").map(|key| js_trim(key))
                                });
                            refresh.open_code_go(id, key, force).await
                        }
                    }
                }))
                .await
            };
            let (account_result, backend_results) =
                futures_util::future::join(account_refresh, backend_refresh).await;
            let (mut refreshed, mut rows) = account_result?;
            rows.retain(|row| row["id"].as_str().is_some_and(matches_profile));
            let ids = rows
                .iter()
                .filter_map(|row| row["id"].as_str().map(str::to_owned))
                .chain(
                    backends
                        .iter()
                        .filter(|(_, b)| b.backend != JaitBackend::OpenRouter)
                        .map(|(id, _)| id.clone()),
                )
                .collect();
            let node_ids = rows
                .iter()
                .filter_map(|row| row["nodeId"].as_str())
                .filter(|node| *node != "gateway")
                .map(str::to_owned)
                .collect();
            let node_names = nodes.owned_node_names(user.clone(), node_ids).await?;
            let quotas = usage.list_for_user(user, ids).await?;
            let mut router_usage = HashMap::new();
            let backend_profiles: Vec<_> = backends.iter().zip(backend_results).map(|((id, backend), result)| {
                if let Some(error) = result.error {
                    refreshed.errors.insert(id.clone(), error);
                }
                if backend.backend == JaitBackend::OpenRouter {
                    if let Some(usage) = result.open_router_key_usage {
                        router_usage.insert(id.as_str(), usage);
                    }
                    return json!({"id":id, "quotaAccountId":id, "providerType":"openrouter",
                        "providerLabel":"OpenRouter", "profileLabel":backend.name});
                }
                let cached = quotas.iter().find(|quota| {
                    quota["accountId"].as_str() == Some(id.as_str())
                        && (quota["planType"].is_string() || quota["accountLabel"].is_string())
                });
                let account = result.account.as_ref();
                let ollama = backend.backend == JaitBackend::Ollama;
                json!({
                    "id": id,
                    "quotaAccountId": id,
                    "providerType": if ollama { "ollama" } else { "opencode-go" },
                    "providerLabel": if ollama { "Ollama" } else { "OpenCode Go" },
                    "profileLabel": backend.name,
                    "accountLabel": account.and_then(|account| account.email.as_deref().or(account.name.as_deref()))
                        .or_else(|| cached.and_then(|quota| quota["accountLabel"].as_str())),
                    "planType": if ollama {
                        account.and_then(|account| account.plan.as_deref())
                            .or_else(|| cached.and_then(|quota| quota["planType"].as_str()))
                    } else { Some("Go") },
                })
            }).collect();
            if refreshed.generated_at.is_empty() {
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
            let mut summary = crate::services::usage_summary::summarize_provider_usage(
                &rows,
                &quotas,
                &json!({
                    "quotaErrors": refreshed.errors,
                    "jaitBackendProfiles": backend_profiles,
                    "nodeNames": node_names,
                    "providerTypeLabels": provider_type_labels,
                    "providerTypeIcons": provider_type_icons,
                    "usageSupportedTypes": REFRESHABLE_USAGE_PROVIDERS,
                }),
                &refreshed.generated_at,
            );
            for profile in summary["profiles"].as_array_mut().into_iter().flatten() {
                if profile["providerType"] == "openrouter"
                    && let Some(usage) = profile["id"].as_str().and_then(|id| router_usage.get(id))
                {
                    profile["openRouterKeyUsage"] = json!(usage);
                }
            }
            Ok(summary)
        })
    }
}

fn backend_usage_profiles(settings: &UserSettings) -> Vec<JaitBackendInstanceConfig> {
    let keys = &settings.api_keys;
    let mut backends =
        parse_jait_backend_instances(keys.get("JAIT_BACKEND_INSTANCES").map(String::as_str));
    // A standalone key supplies a legacy profile only without explicit instances.
    if backends.is_empty()
        && let Some(key) = keys
            .get("OPENROUTER_API_KEY")
            .map(|k| js_trim(k))
            .filter(|k| !k.is_empty())
    {
        backends.push(JaitBackendInstanceConfig {
            id: "openrouter".into(),
            backend: JaitBackend::OpenRouter,
            name: "OpenRouter".into(),
            base_url: JaitBackend::OpenRouter.default_base_url().into(),
            api_key: Some(key.to_owned()),
            model: None,
            num_ctx: None,
        });
    }
    backends.retain(|instance| {
        matches!(
            instance.backend,
            JaitBackend::Ollama | JaitBackend::OpenCodeGo | JaitBackend::OpenRouter
        )
    });
    let legacy_ollama_url = keys
        .get("OLLAMA_URL")
        .map(|url| js_trim(url))
        .filter(|url| !url.is_empty());
    let has_cookie = keys
        .get("OLLAMA_SESSION_COOKIE")
        .is_some_and(|cookie| !cookie.is_empty());
    let go_key = keys
        .get("OPENCODE_GO_API_KEY")
        .filter(|key| !key.is_empty());
    for (backend, id, label, configured) in [
        (
            JaitBackend::Ollama,
            "ollama",
            "Ollama",
            legacy_ollama_url.is_some() || has_cookie,
        ),
        (
            JaitBackend::OpenCodeGo,
            "opencode-go",
            "OpenCode Go",
            go_key.is_some(),
        ),
    ] {
        if (configured || settings.jait_backend == id)
            && !backends.iter().any(|instance| instance.backend == backend)
        {
            let (base_url, api_key) = if backend == JaitBackend::Ollama {
                (
                    legacy_ollama_url.unwrap_or(backend.default_base_url()),
                    None,
                )
            } else {
                (backend.default_base_url(), go_key.cloned())
            };
            backends.push(JaitBackendInstanceConfig {
                id: id.into(),
                backend,
                name: label.into(),
                base_url: base_url.into(),
                api_key,
                model: None,
                num_ctx: None,
            });
        }
    }
    backends.sort_by_key(|instance| match instance.backend {
        JaitBackend::OpenRouter => 0,
        JaitBackend::OpenCodeGo => 1,
        _ => 2,
    });
    backends
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        db,
        services::{node_state_manager::NodePlatform, users::UserSettingsPatch},
    };
    use axum::{Router, http::StatusCode, routing::post};
    use std::{sync::atomic::AtomicUsize, time::Duration};
    use tokio::{net::TcpListener, sync::Barrier};

    #[tokio::test]
    async fn paired_selection_never_authorizes_launch_and_stops_on_disposal() {
        let adapter = PrivateAccountAdapter::new(
            AccountLaunch {
                account: ProviderAccountRecord {
                    id: "paired-id".into(),
                    user_id: "owner".into(),
                    provider_type: "codex".into(),
                    node_id: "desktop".into(),
                    label: "Paired".into(),
                    created_at: "now".into(),
                    updated_at: "now".into(),
                },
                modes: vec!["supervised".into()],
                name: "Paired".into(),
                command: String::new(),
                args: Vec::new(),
                env: HashMap::new(),
                auth: true,
                execution_node_id: Some("desktop".into()),
            },
            None,
            &AuthCommandPool::new(NonZeroU16::new(1).unwrap(), Vec::new(), PathBuf::new()),
        );
        let selected = |owner, node| adapter.paired_account_for_move(owner, node);
        assert_eq!(selected("owner", Some("desktop")), Some(true));
        for destination in [None, Some("gateway"), Some("other")] {
            assert_eq!(selected("owner", destination), Some(false));
        }
        assert_eq!(selected("foreign", Some("desktop")), Some(false));
        assert!(adapter.check_availability().await.is_err());
        assert!(adapter.acp_launch().is_none());
        adapter.dispose().await.unwrap();
        assert_eq!(selected("owner", Some("desktop")), Some(false));
        assert!(adapter.check_availability().await.is_err());
    }

    struct CodexProbe {
        both_started: Arc<Barrier>,
        calls: AtomicUsize,
    }

    impl AccountAdapterFactory for CodexProbe {
        fn build(&self, _: AccountLaunch) -> Result<Arc<dyn ProviderAdapter>, String> {
            panic!("a usage refresh only needs a read-only probe")
        }

        fn rename(&self, _: &str, _: &str) -> Result<(), String> {
            Ok(())
        }

        fn reset_models(&self, _: &str) -> Result<(), String> {
            Ok(())
        }

        fn read_codex_rate_limits(
            &self,
            _: &ProviderAccountRecord,
        ) -> BoxFuture<'static, Result<Value, String>> {
            let first_call = self.calls.fetch_add(1, Ordering::Relaxed) == 0;
            let both_started = self.both_started.clone();
            Box::pin(async move {
                if first_call {
                    both_started.wait().await;
                    return Err("Codex usage unavailable".into());
                }
                Ok(json!({
                    "rateLimits": {"primary": {
                        "usedPercent": 22, "windowDurationMins": 300, "resetsAt": 4_070_908_800_i64
                    }}
                }))
            })
        }
    }

    fn find_profile<'a>(summary: &'a Value, id: &str) -> &'a Value {
        summary["profiles"]
            .as_array()
            .unwrap()
            .iter()
            .find(|profile| profile["id"] == id)
            .unwrap()
    }

    #[tokio::test]
    async fn open_router_usage_is_owner_scoped_transient_and_uses_only_the_fixed_origin() {
        use crate::services::subscription_usage_fetchers::UsageResponse;
        let connection = rusqlite::Connection::open_in_memory().unwrap();
        db::migrate_database(&connection).unwrap();
        connection.execute("INSERT INTO users(id,username,password_hash,created_at,updated_at) VALUES('owner','owner','unused','now','now')", []).unwrap();
        let users = UserService::new(&connection);
        users
            .update_settings(
                "owner",
                UserSettingsPatch {
                    api_keys: Some(BTreeMap::from([(
                        "OPENROUTER_API_KEY".into(),
                        "fixture-key".into(),
                    )])),
                    ..Default::default()
                },
            )
            .unwrap();
        let mut settings = users.get_settings("owner").unwrap();
        let legacy = backend_usage_profiles(&settings);
        assert!(
            legacy
                .iter()
                .any(|b| b.id == "openrouter" && b.backend == JaitBackend::OpenRouter)
        );
        settings.api_keys.insert(
            "JAIT_BACKEND_INSTANCES".into(),
            json!([
                {"id":"custom","type":"openai","name":"Other","baseUrl":"https://test.invalid"}
            ])
            .to_string(),
        );
        assert!(
            !backend_usage_profiles(&settings)
                .iter()
                .any(|b| b.backend == JaitBackend::OpenRouter)
        );
        settings.api_keys.insert("JAIT_BACKEND_INSTANCES".into(), json!([
            {"id":"router","type":"openrouter","name":"My profile","baseUrl":"https://test.invalid","apiKey":"instance-key"}
        ]).to_string());
        users
            .update_settings(
                "owner",
                UserSettingsPatch {
                    api_keys: Some(settings.api_keys),
                    ..Default::default()
                },
            )
            .unwrap();
        let auth =
            AuthState::new(connection, "fixture-auth-key-with-enough-characters".into()).unwrap();
        let worker = auth.worker();
        let artifacts = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../.jait/artifacts");
        let accounts = ProviderAccountService::new(
            worker.clone(),
            ProviderRegistry::default(),
            vec![],
            artifacts.join("provider-accounts"),
            artifacts,
            None,
            BlockingLane::new(NonZeroU16::new(1).unwrap()),
            Arc::new(CodexProbe {
                both_started: Arc::new(Barrier::new(1)),
                calls: AtomicUsize::new(0),
            }),
        )
        .unwrap();
        let nodes = Arc::new(ComposedNodes::new(
            worker.clone(),
            tokio::runtime::Handle::current(),
            "fixture",
            NodePlatform::Linux,
        ));
        let mut store = DbUsageStore::new(&auth, accounts, nodes).unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let count = calls.clone();
        store.transport = Arc::new(move |request| {
            count.fetch_add(1, Ordering::SeqCst);
            assert_eq!(request.url, "https://openrouter.ai/api/v1/key");
            assert_eq!(request.headers[0].1, "Bearer instance-key");
            Box::pin(async {
                Ok(UsageResponse::with_chunks(
                    200,
                    vec![
                        br#"{"data":{"usage":4.25,"limit_remaining":0,"private":"hide-me"}}"#
                            .to_vec(),
                    ],
                ))
            })
        });
        let id = "jait-backend:owner:router";
        let cached = store
            .summary("owner", RefreshMode::Cached, None)
            .await
            .unwrap();
        assert_eq!(find_profile(&cached, id)["profileLabel"], "My profile");
        assert!(
            find_profile(&cached, id)
                .get("openRouterKeyUsage")
                .is_none()
        );
        let other = store
            .summary(
                "owner",
                RefreshMode::Force,
                Some("jait-backend:other:router".into()),
            )
            .await
            .unwrap();
        assert_eq!(other["profiles"], json!([]));
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        let fresh = store
            .summary("owner", RefreshMode::Force, Some(id.into()))
            .await
            .unwrap();
        let profile = find_profile(&fresh, id);
        assert_eq!(
            profile["openRouterKeyUsage"],
            json!({"usage":4.25, "limitRemaining":0.0})
        );
        assert_eq!(profile["quotas"], json!([]));
        assert!(profile["error"].is_null());
        for omitted in ["fixture-key", "instance-key", "hide-me"] {
            assert!(!fresh.to_string().contains(omitted));
        }
        let cached = store
            .summary("owner", RefreshMode::Cached, Some(id.into()))
            .await
            .unwrap();
        assert!(
            find_profile(&cached, id)
                .get("openRouterKeyUsage")
                .is_none()
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        worker.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn usage_refresh_runs_in_parallel_and_replaces_stale_results() {
        let both_started = Arc::new(Barrier::new(2));
        let ollama_started = both_started.clone();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ollama_url = format!("http://{}", listener.local_addr().unwrap());
        let ollama = tokio::spawn(async move {
            let router = Router::new().route(
                "/api/me",
                post(move || async move {
                    ollama_started.wait().await;
                    StatusCode::UNAUTHORIZED
                }),
            );
            axum::serve(listener, router).await.unwrap();
        });

        let connection = rusqlite::Connection::open_in_memory().unwrap();
        db::migrate_database(&connection).unwrap();
        connection.execute("INSERT INTO users(id,username,password_hash,created_at,updated_at) VALUES('owner','owner','unused','now','now')", []).unwrap();
        connection
            .execute(
                "INSERT INTO provider_accounts(id,user_id,provider_type,node_id,label,created_at,updated_at)
                 VALUES ('codex','owner','codex','gateway','Codex','now','now'),
                        ('remote-codex','owner','codex','paired','Remote Codex','now','now')",
                [],
            )
            .unwrap();
        UserService::new(&connection)
            .update_settings(
                "owner",
                UserSettingsPatch {
                    api_keys: Some(BTreeMap::from([("OLLAMA_URL".into(), ollama_url)])),
                    ..Default::default()
                },
            )
            .unwrap();
        let auth =
            AuthState::new(connection, "fixture-auth-key-with-enough-characters".into()).unwrap();
        let worker = auth.worker();
        let artifacts = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../.jait/artifacts");
        let codex_probe = Arc::new(CodexProbe {
            both_started,
            calls: AtomicUsize::new(0),
        });
        let accounts = ProviderAccountService::new(
            worker.clone(),
            ProviderRegistry::default(),
            vec![],
            artifacts.join("provider-accounts"),
            artifacts,
            None,
            BlockingLane::new(NonZeroU16::new(1).unwrap()),
            codex_probe.clone(),
        )
        .unwrap();
        let nodes = Arc::new(ComposedNodes::new(
            worker.clone(),
            tokio::runtime::Handle::current(),
            "fixture",
            NodePlatform::Linux,
        ));
        let store = DbUsageStore::new(&auth, accounts, nodes).unwrap();

        store
            .service
            .record_codex_rate_limits(
                "codex".into(),
                json!({"rateLimits": {"primary": {
                    "usedPercent": 100, "windowDurationMins": 300, "resetsAt": 1_577_836_800_i64
                }}}),
            )
            .await
            .unwrap();

        // Both provider checks must start before either can finish.
        let summary = tokio::time::timeout(
            Duration::from_secs(5),
            store.summary("owner", RefreshMode::Force, None),
        )
        .await
        .expect("account and backend refreshes must overlap")
        .unwrap();
        let codex = find_profile(&summary, "codex");
        assert_eq!(codex["error"], "Codex usage unavailable");
        assert_eq!(codex["quotas"][0]["resetsAt"], "2020-01-01T00:00:00.000Z");

        let scoped = store
            .summary("owner", RefreshMode::Force, Some("codex".into()))
            .await
            .unwrap();
        assert_eq!(scoped["profiles"].as_array().unwrap().len(), 1);
        let fresh = find_profile(&scoped, "codex");
        assert!(fresh["error"].is_null());
        assert_eq!(fresh["quotas"][0]["utilization"], 0.22);
        assert_eq!(fresh["quotas"][0]["resetsAt"], "2099-01-01T00:00:00.000Z");

        let summary = store
            .summary("owner", RefreshMode::Refresh, None)
            .await
            .unwrap();
        assert_eq!(find_profile(&summary, "codex"), fresh);
        assert_eq!(
            find_profile(&summary, "remote-codex")["locationLabel"],
            "Remote profile"
        );
        assert!(find_profile(&summary, "jait-backend:owner:ollama")["error"].is_string());
        assert_eq!(codex_probe.calls.load(Ordering::Relaxed), 2);
        ollama.abort();
        worker.shutdown().await.unwrap();
    }
}
