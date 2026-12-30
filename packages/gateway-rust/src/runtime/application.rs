//! Opt-in persistent account/session composition for the migration runtime.
//! Chat is separately configured; no provider, credentials or tool is discovered.
use crate::{
    config::GatewayConfig,
    db,
    health::{HealthConfig, HealthSnapshot, HealthState},
    routes::{
        assistant_profiles::AssistantProfileRoutes,
        auth::{AuthState, OidcSettings},
        calendar::CalendarRoutes,
        chat::{ChatFactory, ChatRoutes},
        environment::EnvironmentRoutes,
        filesystem::{BrowseEnvironment, FilesystemRoutes},
        floorplan::FloorplanRoutes,
        git::GitRoutes,
        plans::PlanRoutes,
        project::ProjectRoutes,
        reminders::ReminderRoutes,
        repo_proposals::RepoProposalRoutes,
        repositories::RepositoryRoutes,
        secrets::SecretRoutes,
        sessions::SessionRoutes,
        terminals::TerminalRoutes,
        threads::ThreadRoutes,
        update::UpdateRoutes,
        user_questions::UserQuestionRoutes,
        voice::{VoiceRouteConfig, VoiceRoutes},
    },
    runtime::Gateway,
    services::calendar::service::CalendarService,
};
use axum::{Json, Router, extract::State, http::StatusCode, response::IntoResponse, routing::get};
use std::{
    fs::{File, OpenOptions},
    future::Future,
    net::SocketAddr,
    num::NonZeroU16,
    path::PathBuf,
    sync::{Arc, Mutex},
};

pub type ApplicationError = Box<dyn std::error::Error + Send + Sync>;

/// All state locations and credentials are explicit. Never discovers host .env or state.
pub struct ApplicationConfig {
    pub database_path: PathBuf,
    pub project_root: PathBuf,
    pub jwt_secret: String,
    pub cors_origin: String,
    pub auth_origin: Option<String>,
    pub auth_oidc: Option<OidcSettings>,
    pub health: Option<HealthConfig>,
    /// Built web UI directory served on the gateway port; `None` serves no UI.
    pub web_root: Option<PathBuf>,
}

impl ApplicationConfig {
    /// The default executable remains stateless. An invalid opt-in fails closed.
    /// Validate all fields before opening SQLite, including an explicit signing secret.
    pub fn from_lookup(
        lookup: impl Fn(&str) -> Option<String>,
    ) -> Result<Option<Self>, ApplicationError> {
        match lookup("JAIT_RUST_APPLICATION").as_deref() {
            None | Some("") | Some("0") => return Ok(None),
            Some("1") => {}
            _ => return Err("JAIT_RUST_APPLICATION must be 0 or 1".into()),
        }
        let config = Self {
            database_path: required_path(&lookup, "JAIT_RUST_DB")?,
            project_root: required_path(&lookup, "JAIT_RUST_PROJECT_ROOT")?,
            jwt_secret: lookup("JWT_SECRET")
                .map(|value| crate::text::js_trim(&value).to_owned())
                .filter(|value| !value.is_empty())
                .ok_or("JWT_SECRET is required for the Rust application")?,
            cors_origin: lookup("CORS_ORIGIN").unwrap_or_default(),
            auth_origin: lookup("JAIT_AUTH_ORIGIN")
                .map(|value| crate::text::js_trim(&value).to_owned())
                .filter(|value| !value.is_empty()),
            auth_oidc: OidcSettings::from_lookup(&lookup),
            // Provider activation is separate; do not imply configured model execution.
            health: None,
            web_root: lookup("JAIT_WEB_DIR")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from),
        };
        config.validate()?;
        Ok(Some(config))
    }

    fn validate(&self) -> Result<(), ApplicationError> {
        if !self.database_path.is_absolute() {
            return Err("JAIT_RUST_DB must be an absolute file path".into());
        }
        if !self.project_root.is_absolute() {
            return Err("JAIT_RUST_PROJECT_ROOT must be an absolute directory path".into());
        }
        if crate::text::js_trim(&self.jwt_secret).is_empty() {
            return Err("JWT_SECRET is required for the Rust application".into());
        }
        if let Some(origin) = &self.auth_origin {
            let error =
                "JAIT_AUTH_ORIGIN must be an HTTPS origin or http://localhost for development";
            let url = url::Url::parse(origin).map_err(|_| error)?;
            if url.origin().ascii_serialization() != origin.strip_suffix('/').unwrap_or(origin)
                || !(url.scheme() == "https"
                    || (url.scheme() == "http" && url.host_str() == Some("localhost")))
            {
                return Err(error.into());
            }
        }
        if self.auth_origin.is_some()
            && let Some(oidc) = &self.auth_oidc
        {
            oidc.validate()?;
        }
        if self
            .web_root
            .as_ref()
            .is_some_and(|root| !root.is_absolute())
        {
            return Err("JAIT_WEB_DIR must be an absolute directory path".into());
        }
        Ok(())
    }
}

fn required_path(
    lookup: &impl Fn(&str) -> Option<String>,
    key: &'static str,
) -> Result<PathBuf, ApplicationError> {
    let value = lookup(key).filter(|value| !value.is_empty()).ok_or(key)?;
    let path = PathBuf::from(value);
    if !path.is_absolute() {
        return Err(format!("{key} must be an absolute path").into());
    }
    Ok(path)
}

// Lock the database file before opening SQLite or running migrations and recovery.
// Linux flock and the Windows ownership byte both leave SQLite's locks usable.
// All participating gateways must honor the ownership lock. Keep the database
// file in place while a gateway is running.
struct DatabaseOwner(File);

impl Drop for DatabaseOwner {
    fn drop(&mut self) {
        // A fork can briefly inherit the descriptor before exec. Releasing the
        // lock here lets the next gateway bind as soon as the last owner drops.
        #[cfg(not(windows))]
        let _ = self.0.unlock();
        #[cfg(windows)]
        super::windows_database_ownership::unlock(&self.0);
    }
}

fn acquire_database_owner(path: &std::path::Path) -> Result<Arc<DatabaseOwner>, ApplicationError> {
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let _ = path;
        return Err(
            "Rust gateway database ownership is supported only on Linux and Windows".into(),
        );
    }
    #[cfg(any(target_os = "linux", windows))]
    {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        #[cfg(windows)]
        super::windows_database_ownership::prevent_delete(&mut options);
        let file = options.open(path)?;
        if !file.metadata()?.is_file() {
            return Err("Gateway database must be a regular file".into());
        }
        #[cfg(target_os = "linux")]
        let result = file.try_lock();
        #[cfg(windows)]
        let result = super::windows_database_ownership::try_lock(&file);
        result.map_err(|_| "Gateway database is already owned or cannot be locked")?;
        Ok(Arc::new(DatabaseOwner(file)))
    }
}

/// Explicit, offline conversion of a stopped Node database. Neither mode
/// starts any gateway, runs migrations, opens providers, or creates a database.
pub fn node_history(
    path: &std::path::Path,
    apply: bool,
) -> Result<serde_json::Value, ApplicationError> {
    if !path.is_absolute() || !path.symlink_metadata()?.is_file() {
        return Err("JAIT_RUST_DB must name an existing absolute database file".into());
    }
    let _owner = acquire_database_owner(path)?;
    #[cfg(any(target_os = "linux", windows))]
    ensure_node_orchestration_stopped(path)?;
    let access = if apply {
        rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE
    } else {
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
    };
    let mut db = rusqlite::Connection::open_with_flags(
        path,
        access | rusqlite::OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    db.execute_batch("PRAGMA foreign_keys=ON; PRAGMA trusted_schema=OFF;")?;
    super::chat_history_import::run(&mut db, apply)
}

// The Node gateway uses a separate plan-worker lease. This protects the handoff
// before Rust migrations and recovery under the database lock. Running both
// gateways against the same database remains unsupported.
#[cfg(any(target_os = "linux", windows))]
fn ensure_node_orchestration_stopped(database: &std::path::Path) -> Result<(), ApplicationError> {
    #[derive(serde::Deserialize)]
    struct Lease {
        pid: i32,
    }

    let lease_path = database.with_file_name("orchestration.lease.json");
    let record = match std::fs::read(lease_path) {
        Ok(record) => record,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    let lease: Lease = serde_json::from_slice(&record)
        .map_err(|_| "Cannot establish ownership of the Node plan orchestration lease")?;
    if lease.pid <= 0 {
        return Err("Cannot establish ownership of the Node plan orchestration lease".into());
    }
    #[cfg(target_os = "linux")]
    let exited = {
        // SAFETY: a positive PID targets one process and signal 0 only checks its existence.
        let missing = unsafe { libc::kill(lease.pid, 0) } != 0;
        missing && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
    };
    #[cfg(windows)]
    let exited = super::windows_database_ownership::process_has_exited(lease.pid as u32);
    if exited {
        return Ok(());
    }
    Err("The Node plan orchestration lease belongs to a live process".into())
}

/// Account and session routes share one bounded SQLite worker and shutdown lifecycle.
// The lock remains held until the worker has drained and closed SQLite, even
// when an application future is cancelled while a blocking job is running.
struct OwnedDatabase {
    connection: rusqlite::Connection,
    _owner: Arc<DatabaseOwner>,
}
impl db::worker::ConnectionOwner for OwnedDatabase {
    fn connection_mut(&mut self) -> &mut rusqlite::Connection {
        &mut self.connection
    }
}

struct DatabaseAdmission(db::worker::DatabaseWorker);
impl Drop for DatabaseAdmission {
    fn drop(&mut self) {
        let _ = self.0.close();
    }
}

// Closing admission is synchronous, including when the application or its
// unpolled serve future is dropped. The retained supervisor can still be drained.
struct StoreOwner(Arc<crate::integrations::clawhub::store_adapter::StoreSupervisor>);
impl Drop for StoreOwner {
    fn drop(&mut self) {
        self.0.close();
    }
}

// Retain synchronous cancellation even if serve is dropped before or during shutdown.
struct ChatOwner(Arc<ChatRoutes>);
impl Drop for ChatOwner {
    fn drop(&mut self) {
        self.0.close();
    }
}

// Terminal routes are authenticated by the shared account state and fail closed for
// non-default sessions. Unix hosts get the real PTY control; other platforms keep the
// fail-closed default rather than pretending the capability exists.
/// Code graph on the real database worker. The graphify command and its managed
/// runtime live under the state directory beside the database; nothing is
/// provisioned until an index is requested.
fn composed_code_graph_routes(
    auth: AuthState,
    project_root: &std::path::Path,
    state_dir: &std::path::Path,
) -> Result<crate::routes::code_graph::CodeGraphRoutes, ApplicationError> {
    use crate::services::code_graph::{
        engine::native_executor,
        runner::{GraphifyRunner, RunnerOptions},
        runtime::GraphifyRuntime,
        service::CodeGraphService,
    };
    let home = std::env::var("HOME").unwrap_or_default();
    let mut env = std::collections::BTreeMap::new();
    for key in ["PATH", "HOME", "JAIT_GRAPHIFY_COMMAND"] {
        if let Ok(value) = std::env::var(key) {
            env.insert(key.to_owned(), value);
        }
    }
    let execute = native_executor(
        project_root.to_path_buf(),
        std::time::Duration::from_secs(3600),
        2,
    )
    .map_err(|error| ApplicationError::from(error.to_string()))?;
    let runtime = GraphifyRuntime::new(
        state_dir.to_string_lossy().into_owned(),
        env.clone(),
        execute.clone(),
    );
    let runner = GraphifyRunner::new(runtime, RunnerOptions::default());
    let service = Arc::new(CodeGraphService::with_worker(
        auth.worker(),
        state_dir
            .join("data")
            .join("code-graphs")
            .to_string_lossy()
            .into_owned(),
        home,
        CodeGraphService::runner_build(runner),
        CodeGraphService::revision_executor(execute, env),
    ));
    Ok(crate::routes::code_graph::CodeGraphRoutes {
        auth: auth.clone(),
        backend: Arc::new(crate::routes::code_graph::NativeCodeGraphBackend {
            service,
            projects: crate::routes::code_graph::owned_projects_from_auth(auth),
        }),
        cwd: project_root.to_string_lossy().into_owned(),
    })
}
/// `index.ts` `surfaceRegistry.onSurfaceStarted` / `onSurfaceStopped`: announce each surface
/// start and stop as `surface.updated` / `surface.disconnected`. A failed broadcast never fails
/// the surface operation. The callbacks do not keep the WebSocket hub alive.
fn wire_surface_lifecycle_events(
    registry: &crate::surfaces::registry::SurfaceRegistry,
    hub: &Arc<crate::ws::WsHub>,
    watches: super::project_watch::ProjectWatches,
) {
    use crate::surfaces::registry::{StartedCallback, StoppedCallback, SurfaceRef};
    let announce = {
        let hub = Arc::downgrade(hub);
        move |owner: Option<&str>, surface: &SurfaceRef, kind: &str, payload| {
            if let Some(hub) = hub.upgrade() {
                let session = surface.session_id().filter(|session| !session.is_empty());
                hub.broadcast_surface_event(owner, session.as_deref(), kind, payload);
            }
        }
    };
    let started: StartedCallback = {
        let announce = announce.clone();
        let hub = Arc::downgrade(hub);
        let registry = registry.downgrade();
        Arc::new(move |_: &str, surface: &SurfaceRef, owner: Option<&str>| {
            if let Ok(snapshot) = surface.snapshot() {
                if let (Some(registry), Some(owner)) = (registry.upgrade(), owner) {
                    watches.start(&registry, hub.clone(), surface, &snapshot, owner);
                }
                announce(
                    owner,
                    surface,
                    "surface.updated",
                    serde_json::json!({ "surface": snapshot }),
                );
            }
            Ok(())
        })
    };
    let stopped: StoppedCallback = Arc::new(
        move |id: &str, surface: &SurfaceRef, owner: Option<&str>, reason: Option<&str>| {
            if let Ok(snapshot) = surface.snapshot() {
                announce(
                    owner,
                    surface,
                    "surface.disconnected",
                    serde_json::json!({ "surfaceId": id, "surface": snapshot, "reason": reason }),
                );
            }
            Ok(())
        },
    );
    registry.on_started(Some(started));
    registry.on_stopped(Some(stopped));
}

// Advertisement is independent of permission to dispatch a remote filesystem operation.
struct GatewayFilesystemNodes {
    gateway: std::sync::Mutex<Option<serde_json::Value>>,
    registry: Arc<crate::runtime::node_ws::ComposedNodes>,
    hub: Arc<Mutex<Option<Arc<crate::ws::WsHub>>>>,
}
impl crate::routes::filesystem::FilesystemNodes for GatewayFilesystemNodes {
    fn register_gateway(&self, node: serde_json::Value) {
        *self.gateway.lock().expect("filesystem nodes") = Some(node);
    }
    fn nodes<'a>(
        &'a self,
        user_id: &'a str,
    ) -> futures_util::future::BoxFuture<'a, serde_json::Value> {
        Box::pin(async move {
            let gateway = self.gateway.lock().expect("filesystem nodes").clone();
            let remote = self
                .registry
                .filesystem_nodes(user_id.to_owned())
                .await
                .unwrap_or_default();
            serde_json::Value::Array(gateway.into_iter().chain(remote).collect())
        })
    }
    fn roots<'a>(
        &'a self,
        user_id: &'a str,
        node: serde_json::Value,
    ) -> crate::routes::filesystem::BrowseFuture<'a> {
        Box::pin(self.read(user_id, node, None))
    }
    fn browse<'a>(
        &'a self,
        user_id: &'a str,
        node: serde_json::Value,
        path: serde_json::Value,
    ) -> crate::routes::filesystem::BrowseFuture<'a> {
        Box::pin(self.read(user_id, node, Some(path)))
    }
}

impl GatewayFilesystemNodes {
    async fn read(
        &self,
        user: &str,
        node: serde_json::Value,
        path: Option<serde_json::Value>,
    ) -> Result<serde_json::Value, crate::routes::filesystem::BrowseError> {
        use crate::{routes::filesystem::BrowseError, ws::FilesystemRequestError};
        let hub = self.hub.lock().ok().and_then(|slot| slot.clone());
        let Some((hub, node)) = hub.zip(node.as_str()) else {
            return Err(BrowseError::Message(
                FilesystemRequestError::Unavailable.message(""),
            ));
        };
        hub.request_filesystem_read(user, node, path)
            .await
            .map_err(|error| BrowseError::Message(error.message(node)))
    }
}
/// The gateway's own hostname, as the filesystem and node routes advertise it.
fn gateway_hostname() -> String {
    hostname::get()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The gateway's node platform, mapped the way the filesystem routes map it.
fn gateway_node_platform() -> crate::services::node_state_manager::NodePlatform {
    use crate::services::node_state_manager::NodePlatform;
    match std::env::consts::OS {
        "windows" => NodePlatform::Windows,
        "macos" => NodePlatform::Macos,
        _ => NodePlatform::Linux,
    }
}

fn composed_filesystem_routes(
    auth: AuthState,
    project_root: &std::path::Path,
    nodes: Arc<GatewayFilesystemNodes>,
) -> FilesystemRoutes {
    FilesystemRoutes::new(
        auth,
        local_filesystem_environment(project_root),
        Some(nodes),
        chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
    )
}

pub(crate) fn local_filesystem_environment(project_root: &std::path::Path) -> BrowseEnvironment {
    BrowseEnvironment {
        home: std::env::home_dir().unwrap_or_else(|| project_root.to_path_buf()),
        cwd: project_root.to_path_buf(),
        hostname: gateway_hostname(),
        platform: match std::env::consts::OS {
            "windows" => "win32",
            "macos" => "darwin",
            other => other,
        }
        .to_owned(),
        drives: Arc::new(|| Err("drive discovery is unavailable".to_owned())),
    }
}

struct EnvironmentNodes {
    registry: Arc<crate::runtime::node_ws::ComposedNodes>,
    filesystem: Arc<GatewayFilesystemNodes>,
}

impl crate::routes::environment::EnvironmentControlPlane for EnvironmentNodes {
    fn nodes(&self) -> Result<Vec<serde_json::Value>, String> {
        self.registry
            .live_nodes()?
            .into_iter()
            .map(|node| serde_json::to_value(node).map_err(|error| error.to_string()))
            .collect()
    }

    fn filesystem_nodes<'a>(
        &'a self,
        owner: &'a str,
    ) -> futures_util::future::BoxFuture<'a, Result<Vec<serde_json::Value>, String>> {
        Box::pin(async move {
            let gateway = self
                .filesystem
                .gateway
                .lock()
                .map_err(|_| "filesystem node registry lock poisoned".to_owned())?
                .clone();
            let remote = self
                .registry
                .filesystem_nodes(owner.to_owned())
                .await
                .map_err(|error| error.to_string())?;
            Ok(gateway.into_iter().chain(remote).collect())
        })
    }
}

type RuntimeModeSync = Arc<dyn Fn(&str, crate::providers::contracts::RuntimeMode) + Send + Sync>;

pub struct Application {
    utcp_review: super::utcp::PendingReview,
    gateway: Gateway,
    auth: AuthState,
    providers: crate::providers::registry::ProviderRegistry,
    chat: Option<ChatOwner>,
    runtime_mode_sync: RuntimeModeSync,
    loop_wakeups: Option<crate::routes::chat::loops::WakeReceiver>,
    terminal_monitor: crate::services::background_command_monitor::BackgroundCommandMonitor,
    _database_owner: Arc<DatabaseOwner>,
    _database_admission: DatabaseAdmission,
    store_supervisor: Option<StoreOwner>,
    ws_transport: Option<crate::runtime::ws_transport::WsTransport>,
    ws_hub: Arc<Mutex<Option<Arc<crate::ws::WsHub>>>>,
    /// Screen-share sessions shared by the REST routes and the socket hub.
    screen_shares: crate::ws::ScreenShares,
    screen_control: Option<Arc<dyn crate::routes::screen_share::ScreenShareControlPort>>,
    nodes: Arc<crate::runtime::node_ws::ComposedNodes>,
    consent: Option<crate::security::consent_manager::ConsentManager>,
    /// WebSocket `consent.approve` / `consent.reject` handler: the composed HTTP consent
    /// routes themselves, so a socket decision takes the same session-ownership check,
    /// leased claim and audit record as an HTTP one.
    consent_decisions: Option<Arc<dyn crate::ws::WsConsentControl>>,
    questions: crate::services::input_requests::UserQuestionService,
    secret_input: crate::services::input_requests::SecretInputService,
    preview_routes: Arc<crate::routes::preview::PreviewRoutes>,
    #[cfg(unix)]
    preview_runtime: Arc<super::preview_mount::PreviewRuntime>,
    preview_ports: crate::routes::preview_proxy::PreviewPortRegistry,
    live_view_ports: crate::routes::preview_proxy::PreviewPortRegistry,
    terminals: TerminalRoutes,
    #[cfg(unix)]
    local_terminals: Arc<crate::surfaces::local_terminal::LocalTerminalControl>,
    meetings: crate::services::meeting_worker::MeetingWorker,
    plan_worker: Option<crate::services::plan_worker::PlanWorker>,
    scheduler: crate::scheduler::service::SchedulerService,
    scheduler_stop: crate::execution::process_runner::ProcessCancellation,
    /// Per-chat waiting state, broadcast as `session-wait.updated` and served to the
    /// `root:/session-wait` snapshot.
    session_waits: super::session_waits_host::SessionWaits,
    external_mcp: super::external_mcp::Hub,
    state_dir: PathBuf,
    devtools: crate::routes::browser_devtools::BrowserDevToolsState,
    /// Shared with the email routes; `serve` owns its background inbox refresh.
    email: Arc<crate::services::email::EmailService>,
    responsibility_sources: crate::services::agent_work::sources::Sources,
    /// Shared with the channel routes; `serve` owns auto-starting enabled channels.
    channels: Arc<super::channels_host::NativeChannelHost>,
    /// Shared with the plugin routes; `serve` owns startup plugin discovery (`pluginBootstrap`).
    plugins: crate::routes::plugins::PluginManagerPort,
    /// Shared with the provider routes; `serve` owns periodic CLI update checks.
    provider_updates: Option<crate::services::provider_updates::ProviderUpdateService>,
    provider_login_watches: crate::routes::providers::ProviderLoginWatches,
    /// Shared Matrix messenger routes and background connection/presence/reauth services.
    messenger_bridge: Arc<crate::services::messenger_bridge::MessengerBridge>,
    messenger: Arc<crate::routes::messenger::NativeMessengerService>,
    /// Shared per-user browser profiles state and active setup sessions.
    browser_profiles: Arc<crate::routes::browser_profiles::BrowserProfileState>,
    /// Periodic saved-agent self-check runner (`personaSelfCheck` parity).
    persona_self_check: Arc<crate::services::persona_self_check::PersonaSelfCheck>,
}

struct SchedulerOwner {
    stopped: crate::execution::process_runner::ProcessCancellation,
    task: tokio::task::JoinHandle<Result<(), String>>,
}
impl Drop for SchedulerOwner {
    fn drop(&mut self) {
        self.stopped.cancel();
        self.task.abort();
    }
}

// The application grants maintenance authority only to the scheduled worker on
// its own database. Each batch checks the captured operator policy and cancellation.
struct LocalRetentionAuthority {
    policy: crate::services::database_retention::DatabaseRetentionPolicy,
    stopped: crate::execution::process_runner::ProcessCancellation,
}

impl crate::services::database_retention::RetentionAuthority for LocalRetentionAuthority {
    fn authorize(
        &self,
        step: &crate::services::database_retention::RetentionStep,
    ) -> Result<Arc<dyn Send + Sync>, String> {
        use crate::services::database_retention::RetentionMutation::*;

        let policy = &self.policy;
        let enabled = match step.mutation {
            SearchIndexRowsRemoved => policy.search_index_cleanup_enabled,
            ContextFlowsCompacted | ToolCallsCompacted | ActivityPayloadsCompacted => {
                policy.enabled
            }
            TransientActivitiesDeleted => {
                policy.enabled && policy.transient_activity_days.is_some()
            }
            AuditPayloadsCleared => policy.enabled && policy.audit_payload_days.is_some(),
            AuditRowsDeleted => policy.enabled && policy.audit_row_days.is_some(),
            StaleSessionsArchived => policy.enabled && policy.stale_session_days.is_some(),
        };
        if enabled && !self.stopped.is_cancelled() {
            Ok(Arc::new(self.stopped.clone()))
        } else {
            Err("Database retention mutation is outside the effective host policy".into())
        }
    }
}

struct LocalJanitorAuthority {
    stopped: crate::execution::process_runner::ProcessCancellation,
}

impl crate::services::disk_janitor::JanitorAuthority for LocalJanitorAuthority {
    fn lease_entry(
        &self,
        _entry: &crate::services::disk_janitor::ReapedEntry,
    ) -> Result<Arc<dyn Send + Sync>, String> {
        if self.stopped.is_cancelled() {
            return Err("Disk janitor shutting down".into());
        }
        Ok(Arc::new(self.stopped.clone()))
    }

    fn authorize_git(
        &self,
        _entry: &crate::services::disk_janitor::ReapedEntry,
        _request: &crate::execution::process_runner::ProcessRequest,
    ) -> Result<Arc<dyn Send + Sync>, String> {
        if self.stopped.is_cancelled() {
            return Err("Disk janitor shutting down".into());
        }
        Ok(Arc::new(self.stopped.clone()))
    }
}

struct DiskJanitorOwner {
    stopped: crate::execution::process_runner::ProcessCancellation,
    task: tokio::task::JoinHandle<Result<(), String>>,
}

impl DiskJanitorOwner {
    fn start(db: db::worker::DatabaseWorker, state_dir: PathBuf) -> Self {
        use crate::services::disk_janitor::{DiskJanitor, DiskJanitorPolicy, DiskJanitorRoots};
        let env: std::collections::BTreeMap<String, String> = std::env::vars_os()
            .filter_map(|(k, v)| {
                let k = k.into_string().ok()?;
                if k.starts_with("JAIT_DISK_JANITOR_") {
                    Some((k, v.into_string().ok()?))
                } else {
                    None
                }
            })
            .collect();
        let policy = DiskJanitorPolicy::from_env(&env);
        let roots = DiskJanitorRoots {
            worktrees: state_dir.join("worktrees"),
            sandbox_storage: state_dir.join("sandboxes"),
            temp: state_dir.join("tmp"),
        };
        let stopped = crate::execution::process_runner::ProcessCancellation::default();
        let authority = Arc::new(LocalJanitorAuthority {
            stopped: stopped.clone(),
        });
        let cancel = stopped.clone();
        let task = tokio::spawn(async move {
            let service = DiskJanitor::new(
                db,
                super::blocking::BlockingLane::new(std::num::NonZeroU16::new(2).unwrap()),
                crate::execution::process_runner::ProcessPool::new(
                    std::num::NonZeroU16::new(2).unwrap(),
                ),
                std::collections::HashMap::new(),
                policy,
                roots,
            );
            let (reports, mut rx) = tokio::sync::watch::channel(None);
            let scheduled = service.run_scheduled(authority, cancel, reports);
            tokio::pin!(scheduled);
            loop {
                tokio::select! {
                    result = &mut scheduled => return result,
                    Ok(()) = rx.changed() => {
                        let _ = rx.borrow_and_update();
                    }
                }
            }
        });
        Self { stopped, task }
    }
}

impl Drop for DiskJanitorOwner {
    fn drop(&mut self) {
        self.stopped.cancel();
        self.task.abort();
    }
}

struct PeriodicSweepOwner {
    stopped: crate::execution::process_runner::ProcessCancellation,
    task: tokio::task::JoinHandle<()>,
}

impl PeriodicSweepOwner {
    fn start(
        interval_ms: u64,
        sweep: impl FnMut() -> futures_util::future::BoxFuture<'static, ()> + Send + 'static,
    ) -> Self {
        Self::spawn(interval_ms, false, sweep)
    }

    /// Like `start`, but runs the first sweep immediately instead of after one interval.
    fn start_now(
        interval_ms: u64,
        sweep: impl FnMut() -> futures_util::future::BoxFuture<'static, ()> + Send + 'static,
    ) -> Self {
        Self::spawn(interval_ms, true, sweep)
    }

    fn spawn(
        interval_ms: u64,
        immediate: bool,
        mut sweep: impl FnMut() -> futures_util::future::BoxFuture<'static, ()> + Send + 'static,
    ) -> Self {
        let stopped = crate::execution::process_runner::ProcessCancellation::default();
        let cancel = stopped.clone();
        let interval = std::time::Duration::from_millis(interval_ms.clamp(25, 3_600_000));
        let task = tokio::spawn(async move {
            if immediate {
                tokio::select! {
                    _ = cancel.wait_cancelled() => return,
                    _ = sweep() => {}
                }
            }
            loop {
                tokio::select! {
                    _ = cancel.wait_cancelled() => break,
                    _ = tokio::time::sleep(interval) => {
                        if cancel.is_cancelled() {
                            break;
                        }
                        sweep().await;
                    }
                }
            }
        });
        Self { stopped, task }
    }
}

impl Drop for PeriodicSweepOwner {
    fn drop(&mut self) {
        self.stopped.cancel();
        self.task.abort();
    }
}

struct RetentionOwner {
    stopped: crate::execution::process_runner::ProcessCancellation,
    task: tokio::task::JoinHandle<Result<(), db::worker::DatabaseError>>,
}

impl RetentionOwner {
    fn start(db: db::worker::DatabaseWorker) -> Self {
        use crate::services::database_retention::{
            DatabaseRetentionPolicy, DatabaseRetentionService,
        };

        let env = std::env::vars_os()
            .filter_map(|(key, value)| {
                let key = key.into_string().ok()?;
                if key.starts_with("JAIT_RETENTION_") || key == "JAIT_SEARCH_INDEX_CLEANUP_ENABLED"
                {
                    return Some((key, value.into_string().ok()?));
                }
                None
            })
            .collect();
        let policy = DatabaseRetentionPolicy::from_env(&env);
        let stopped = crate::execution::process_runner::ProcessCancellation::default();
        let authority = Arc::new(LocalRetentionAuthority {
            policy: policy.clone(),
            stopped: stopped.clone(),
        });
        let cancellation = stopped.clone();
        let task = tokio::spawn(async move {
            let retention = DatabaseRetentionService::new(db, policy);
            let (reports, mut receiver) = tokio::sync::watch::channel(None);
            let scheduled = retention.run_scheduled(authority, cancellation, reports);
            tokio::pin!(scheduled);
            loop {
                tokio::select! {
                    result = &mut scheduled => return result,
                    Ok(()) = receiver.changed() => {
                        if let Some(report) = receiver.borrow_and_update().as_ref() {
                            for error in &report.errors {
                                eprintln!("[retention] Batch failed: {error}");
                            }
                        }
                    }
                }
            }
        });
        Self { stopped, task }
    }
}

impl Drop for RetentionOwner {
    fn drop(&mut self) {
        self.stopped.cancel();
    }
}

struct SessionRuntimeAdapter {
    titles: Option<super::session_title::SessionTitles>,
    chat: Option<ChatRoutes>,
    hub: Arc<Mutex<Option<Arc<crate::ws::WsHub>>>>,
    providers: crate::providers::registry::ProviderRegistry,
    nodes: Option<Arc<super::node_ws::ComposedNodes>>,
    runtime_mode_sync: Option<RuntimeModeSync>,
}

impl crate::routes::sessions::SessionRuntime for SessionRuntimeAdapter {
    fn turn_active(&self, session: &str) -> bool {
        self.chat
            .as_ref()
            .is_some_and(|chat| chat.turn_active(session))
    }

    fn device_change_lease(&self, session: &str) -> Option<Box<dyn Send>> {
        match &self.chat {
            Some(chat) => chat.reserve_idle_session(session),
            None => Some(Box::new(())),
        }
    }

    fn sync_queue(&self, owner: &str, session: &str, value: serde_json::Value) {
        if let Ok(slot) = self.hub.lock()
            && let Some(hub) = slot.as_ref()
        {
            hub.broadcast_to_user_session(
                owner,
                session,
                "ui.state-sync",
                serde_json::json!({"key":"queued_messages","value":value}),
            );
        }
    }

    fn drain_queued_chat(&self, owner: &str, session: &str) {
        if let Some(chat) = &self.chat {
            chat.drain_queued_soon(owner, session);
        }
    }

    fn sync_active_runtime_mode(
        &self,
        session: &str,
        mode: crate::providers::contracts::RuntimeMode,
    ) {
        if let Some(sync) = &self.runtime_mode_sync {
            sync(session, mode);
        }
    }

    fn broadcast(&self, user: &str, event: serde_json::Value) {
        if let Ok(slot) = self.hub.lock()
            && let Some(hub) = slot.as_ref()
        {
            hub.broadcast_user_event(user, event);
        }
    }

    fn selection_changed(&self, user: &str, session: &str, selection: Option<serde_json::Value>) {
        if let Ok(slot) = self.hub.lock()
            && let Some(hub) = slot.as_ref()
        {
            let _ = hub.chat_selection_changes.send(session.to_owned());
            if let Some(value) = selection {
                hub.broadcast_to_user_session(
                    user,
                    session,
                    "ui.state-sync",
                    serde_json::json!({"key":"chat.selection", "value":value}),
                );
            }
        }
    }

    fn provider_state_sync(&self, user: &str, session: &str, _now: &str) {
        if let Ok(slot) = self.hub.lock()
            && let Some(hub) = slot.as_ref()
        {
            hub.broadcast_to_user_session(
                user,
                session,
                "ui.state-sync",
                serde_json::json!({"key":"chat.provider","value":"jait"}),
            );
        }
    }

    fn project_supports_provider<'a>(
        &'a self,
        user: &'a str,
        provider: &'a str,
        node: Option<&'a str>,
    ) -> crate::routes::sessions::ProviderAvailabilityFuture<'a> {
        use crate::services::session_provider_availability::project_supports_provider;
        Box::pin(async move {
            if provider == "jait" {
                return true;
            }
            let mut registered = None;
            let Ok(visible) = self.providers.lookup_for_user(provider, user) else {
                // A private account hidden from this user is never a generic device capability.
                return false;
            };
            if let Some(adapter) = visible {
                let mut info = adapter.info();
                info["executionNodeId"] = serde_json::json!(adapter.execution_node_id());
                let available = match adapter.paired_account_for_move(user, node) {
                    Some(matches) => matches,
                    None => adapter.check_availability().await.is_ok(),
                };
                info["available"] = serde_json::json!(available);
                registered = Some(info);
            }
            let devices = if node.is_some_and(|node| !node.is_empty() && node != "gateway") {
                if let Some(nodes) = &self.nodes {
                    nodes
                        .filesystem_nodes(user.to_owned())
                        .await
                        .unwrap_or_default()
                } else {
                    Vec::new()
                }
            } else {
                Vec::new()
            };
            project_supports_provider(provider, node, registered.as_ref(), &devices)
        })
    }

    /// The selected CLI gets a fresh text-only turn before the existing
    /// account API and prompt-derived title fallbacks.
    fn title(
        &self,
        request: crate::routes::sessions::TitleRequest,
    ) -> crate::routes::sessions::TitleFuture<'_> {
        Box::pin(async move {
            if let Some(provider) = request.provider.as_deref().filter(|id| *id != "jait")
                && let Some(titles) = &self.titles
                && let Some(title) = titles.selected(&self.providers, &request, provider).await
            {
                return Ok(title);
            }
            let settings = request.settings;
            let options = serde_json::json!({
                "task": request.prompt,
                "apiKeys": settings.as_ref().map(|s| &s.api_keys),
                "jaitBackend": settings.as_ref().map(|s| s.jait_backend.as_str()).unwrap_or(""),
                "model": request.model,
                "config": {},
            });
            crate::services::thread_title::generate_title_via_api(
                &options,
                &crate::services::thread_title::native_title_port(),
            )
            .await
            .map(|title| String::from_utf16_lossy(&title.0))
            .map_err(crate::services::thread_title::TitleError::message)
        })
    }

    fn title_warning(&self, session: &str, model: Option<&str>, error: &str) {
        // The reference logs this warning. The native gateway has no structured logger here,
        // so it writes the same fields to stderr.
        eprintln!(
            "Session title generation failed for {session} (model {}): {error}",
            model.unwrap_or("default")
        );
    }
}

impl Application {
    /// Registry of live browser view (noVNC) ports a caller may query; a host registers a port per owner.
    pub fn live_view_ports(&self) -> crate::routes::preview_proxy::PreviewPortRegistry {
        self.live_view_ports.clone()
    }
    /// The pending user-question registry the agent loop asks through and the HTTP routes answer.
    pub fn user_questions(&self) -> crate::services::input_requests::UserQuestionService {
        self.questions.clone()
    }

    /// The pending secret-prompt registry the agent loop asks through and the HTTP routes answer.
    pub fn secret_inputs(&self) -> crate::services::input_requests::SecretInputService {
        self.secret_input.clone()
    }

    /// The consent queue shared by the chat executor and the consent routes, when chat is mounted.
    pub fn consent_manager(&self) -> Option<crate::security::consent_manager::ConsentManager> {
        self.consent.clone()
    }
    /// Registry of preview ports the dev proxy may reach; a host registers a port per owning user.
    pub fn preview_ports(&self) -> crate::routes::preview_proxy::PreviewPortRegistry {
        self.preview_ports.clone()
    }
    pub async fn bind(
        listener: GatewayConfig,
        config: ApplicationConfig,
    ) -> Result<Self, ApplicationError> {
        Self::bind_inner(listener, config, None, false, None).await
    }
    /// Production entry: chat runs on the authenticated user's own saved provider settings.
    pub async fn bind_with_settings_chat(
        listener: GatewayConfig,
        config: ApplicationConfig,
    ) -> Result<Self, ApplicationError> {
        Self::bind_inner(listener, config, None, true, None).await
    }
    pub async fn bind_with_chat(
        listener: GatewayConfig,
        config: ApplicationConfig,
        factory: Option<Arc<dyn ChatFactory>>,
    ) -> Result<Self, ApplicationError> {
        Self::bind_inner(listener, config, factory, false, None).await
    }
    /// The desktop sidecar provides the state directory and existing hook key
    /// after acquiring the desktop host lock and reading its private secrets.
    pub async fn bind_desktop_host(
        listener: GatewayConfig,
        config: ApplicationConfig,
        state_dir: PathBuf,
        hook_secret: String,
    ) -> Result<Self, ApplicationError> {
        Self::bind_inner(listener, config, None, true, Some((state_dir, hook_secret))).await
    }

    async fn bind_inner(
        listener: GatewayConfig,
        config: ApplicationConfig,
        factory: Option<Arc<dyn ChatFactory>>,
        settings_chat: bool,
        desktop_state: Option<(PathBuf, String)>,
    ) -> Result<Self, ApplicationError> {
        config.validate()?;
        // Refuse a non-loopback bind before opening or migrating a database.
        if !listener.address.ip().is_loopback() && !listener.allow_non_loopback {
            return Err("migration gateway requires loopback".into());
        }
        let (state_dir, desktop_hook) = match desktop_state {
            Some((state_dir, hook_secret)) => (state_dir, Some(hook_secret)),
            None => {
                let default_state_dir = config
                    .database_path
                    .parent()
                    .map(std::path::Path::to_path_buf)
                    .ok_or("database path must have a parent directory")?;
                let resolved = std::env::var("JAIT_STATE_DIR")
                    .ok()
                    .map(|value| crate::text::js_trim(&value).to_owned())
                    .filter(|value| !value.is_empty())
                    .map(PathBuf::from)
                    .filter(|candidate| {
                        candidate.is_absolute() && config.database_path.starts_with(candidate)
                    })
                    .unwrap_or(default_state_dir);
                (resolved, None)
            }
        };
        let preview_state_dir = state_dir.clone();
        let database_path = config.database_path;
        let jwt_secret = config.jwt_secret;
        let secrets_key = jwt_secret.clone();
        let provider_registry = crate::providers::registry::ProviderRegistry::default();
        let explicit_acp_providers = std::env::var("JAIT_ACP_PROVIDERS")
            .ok()
            .filter(|raw| !raw.trim().is_empty());
        let acp_definitions =
            crate::providers::acp_adapter::definitions_from_env(explicit_acp_providers.as_deref());
        let account_definitions = if explicit_acp_providers.is_some() {
            acp_definitions.clone()
        } else {
            crate::providers::acp_adapter::account_definitions_from_env(
                std::env::var("JAIT_ACP_ACCOUNT_DEFINITIONS")
                    .ok()
                    .as_deref(),
                &acp_definitions,
            )
        };
        // Bounded capacity for provider CLI auth-status commands (`codex login status`, ...).
        let auth_commands = crate::providers::provider_auth::AuthCommandPool::new(
            NonZeroU16::new(4).unwrap(),
            std::env::vars().map(|(k, v)| (k, Some(v))).collect(),
            std::env::var_os("HOME")
                .map(std::path::PathBuf::from)
                .unwrap_or_default(),
        );
        if explicit_acp_providers.is_some() {
            crate::providers::acp_adapter::register_all(
                &provider_registry,
                acp_definitions,
                Some(&auth_commands),
            );
        } else {
            // Match the Node gateway (`if (acpProvider.auth === false)`): only
            // auth-disabled built-in adapters register globally. Auth-required
            // providers appear only after a user connects their own account.
            crate::providers::acp_adapter::register_authless(
                &provider_registry,
                acp_definitions,
                Some(&auth_commands),
            );
        }
        // The native agent loop is always available, as in the Node gateway.
        provider_registry.register(Arc::new(
            crate::providers::jait_provider::JaitProvider::new(NonZeroU16::new(8).unwrap(), 1024)?,
        ));
        let (mut auth, database_owner, managed_preview) = tokio::task::spawn_blocking(move || {
            let owner = acquire_database_owner(&database_path)?;
            #[cfg(unix)]
            let managed_preview = if settings_chat {
                match (
                    std::env::var_os("JAIT_RUST_PREVIEW_DOCKER_EXECUTABLE"),
                    std::env::var_os("JAIT_RUST_PREVIEW_DOCKER_SOCKET"),
                ) {
                    (Some(executable), Some(socket)) => Some(super::preview_mount::ManagedPreviewConfig::new(
                        &preview_state_dir,
                        std::path::Path::new(&executable),
                        std::path::Path::new(&socket),
                    ).map_err(|error| format!("Invalid managed preview configuration: {error:?}"))?),
                    (None, None) => None,
                    _ => return Err("Set both JAIT_RUST_PREVIEW_DOCKER_EXECUTABLE and JAIT_RUST_PREVIEW_DOCKER_SOCKET".into()),
                }
            } else {
                None
            };
            #[cfg(not(unix))]
            let managed_preview = ();
            #[cfg(any(target_os = "linux", windows))]
            ensure_node_orchestration_stopped(&database_path)?;
            let mut database = db::open_database(&database_path)?;
            db::migrate_database(&database)?;
            // Runtime-private read/stream indexes and cache tables; preserves migration schema version and TS compatibility.
            database.execute_batch(
                "DROP INDEX IF EXISTS idx_rust_session_events_session_type_log;
                 CREATE INDEX IF NOT EXISTS idx_session_events_session_type_log ON session_events(session_id, type, log_id);
                 CREATE INDEX IF NOT EXISTS idx_sessions_status ON sessions(status);",
            )?;
            super::chat_projection::ensure_cache_schema(&database)?;
            crate::routes::node_pairing::ensure_schema(&database)?;
            let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
            crate::services::thread_recovery::queue_restart_recovery(&mut database, &now)
                .map_err(|error| format!("Thread startup recovery failed: {error}"))?;
            crate::services::persona_self_check::recover_checks(&mut database, &now)
                .map_err(|error| format!("Self-check recovery failed: {error}"))?;
            // Run before either the execution worker or new team posts can claim a delivery.
            super::team_chat_mount::recover_deliveries(&mut database)
                .map_err(|error| format!("Team chat startup recovery failed: {error}"))?;
            #[cfg(unix)]
            super::browser_workflows::recover(&mut database,&now)
                .map_err(|error|format!("Browser workflow startup recovery failed: {error}"))?;
            crate::services::plan_runs::PlanRunStore(&database)
                .recover_interrupted(&now)
                .map_err(|error| format!("Plan run startup recovery failed: {error}"))?;
            let reader_count = std::thread::available_parallelism()
                .map(|n| n.get().clamp(2, 6))
                .unwrap_or(4);
            let mut readers = Vec::with_capacity(reader_count);
            for _ in 0..reader_count {
                if let Ok(read_conn) = db::open_read_database(&database_path) {
                    readers.push(OwnedDatabase {
                        connection: read_conn,
                        _owner: owner.clone(),
                    });
                }
            }
            let worker = db::worker::DatabaseWorker::new_owned_with_readers(
                OwnedDatabase {
                    connection: database,
                    _owner: owner.clone(),
                },
                readers,
                NonZeroU16::new(512).unwrap(),
                NonZeroU16::new(256).unwrap(),
            )?;
            Ok::<_, ApplicationError>((AuthState::from_worker(worker, jwt_secret)?, owner, managed_preview))
        })
        .await??;
        #[cfg(not(unix))]
        let () = managed_preview;
        auth.cors_origin = config.cors_origin;
        let calendar = Arc::new(CalendarService::new(
            auth.worker(),
            crate::services::user_secrets::UserSecretService::new(&secrets_key),
            crate::services::calendar::configured_transport().map_err(ApplicationError::from)?,
        ));
        let profile_store = crate::services::browser_profiles::BrowserProfiles::new(&state_dir);
        let browser_tools =
            super::browser_tools::BrowserTools::new(profile_store.clone(), auth.worker());
        let calendar_tools = Arc::new(crate::tools::calendar::CalendarTools::new(calendar.clone()));
        auth.auth_origin = config
            .auth_origin
            .map(|origin| origin.trim_end_matches('/').to_owned());
        auth.configure_oidc(config.auth_oidc);
        // The settings page lists the tools this gateway can really run, the same set `/api/tools` offers.
        auth.tools = Some(Arc::new(
            super::chat_tools::project_tool_definitions()
                .map_err(ApplicationError::from)?
                .iter()
                .map(|d| {
                    let text =
                        |key: &str, default: &str| d[key].as_str().unwrap_or(default).to_owned();
                    crate::routes::auth::ToolSettingsInfo {
                        name: text("name", ""),
                        display_name: d["displayName"].as_str().map(str::to_owned),
                        description: text("description", ""),
                        tier: text("tier", "standard"),
                        category: text("category", "general"),
                        source: text("source", "builtin"),
                    }
                })
                .collect(),
        ));
        let provider_directory = Arc::new(crate::providers::db_accounts::DbProviderDirectory::new(
            &auth,
            provider_registry.clone(),
            account_definitions,
            auth_commands.clone(),
            &state_dir,
        )?);
        // Restore owner-scoped registrations before chat, jobs and provider
        // routes can observe the registry. This does not start an agent.
        if let Err(error) = provider_directory.accounts().load().await {
            auth.shutdown().await?;
            return Err(error.into());
        }
        if let Err(error) = super::execution_sessions::prepare(&auth, database_owner.clone()).await
        {
            auth.shutdown().await?;
            return Err(error);
        }
        // One queue backs both the chat executor and the consent routes, so an approval
        // reaches the tool call that is waiting on it.
        let consent = crate::security::consent_manager::ConsentManager::new(
            crate::security::consent_manager::ConsentManagerOptions {
                store: Some(Arc::new(
                    crate::security::consent_manager::DatabaseWorkerConsentStore {
                        worker: auth.worker(),
                    },
                )),
                ..crate::security::consent_manager::ConsentManagerOptions::default()
            },
        );
        // Network Git prompts go through the same queue and need the owner's approval.
        let git_network = super::git_network::NetworkGuard::new(consent.clone());
        let nodes = Arc::new(crate::runtime::node_ws::ComposedNodes::new(
            auth.worker(),
            tokio::runtime::Handle::current(),
            &gateway_hostname(),
            gateway_node_platform(),
        ));
        let ws_hub: Arc<Mutex<Option<Arc<crate::ws::WsHub>>>> = Arc::new(Mutex::new(None));
        let messenger_bridge =
            Arc::new(crate::services::messenger_bridge::MessengerBridge::default());
        let messenger = Arc::new(crate::routes::messenger::NativeMessengerService::new(
            state_dir.clone(),
            Arc::downgrade(&ws_hub),
        ));
        messenger_bridge.set_gateway_handler(Some(messenger.gateway_assistant()));
        let owner_events: crate::routes::threads::ThreadLifecycleSink = {
            let hub = ws_hub.clone();
            Arc::new(move |owner, kind, payload| {
                if let Ok(slot) = hub.lock()
                    && let Some(hub) = slot.as_ref()
                {
                    hub.broadcast_user_event(owner, serde_json::json!({
                        "type": kind,
                        "sessionId": "",
                        "timestamp": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
                        "payload": payload,
                    }));
                }
            })
        };
        // Built before the scheduler wiring so scheduled runs, chat,
        // `/api/tools/execute` and MCP all share one session-terminal runtime:
        // `terminal.run` returns its real id and reuses the session terminal
        // everywhere (Node parity).
        let mobile_push = super::mobile_mount::mobile_push_service(&auth);
        let runtime = tokio::runtime::Handle::current();
        // Every raise or clear sends the chat's full wait list to its owners (`index.ts`
        // `sessionWaits.setBroadcaster`).
        let (loop_wake, loop_wakeups) = tokio::sync::mpsc::unbounded_channel::<String>();
        let session_waits = super::session_waits_host::SessionWaits::spawn(
            {
                let hub = Arc::downgrade(&ws_hub);
                let wake = loop_wake.clone();
                Arc::new(move |session: &str, payload: serde_json::Value| {
                    let _ = wake.send(session.to_owned());
                    if let Some(hub) = hub.upgrade()
                        && let Ok(slot) = hub.lock()
                        && let Some(hub) = slot.as_ref()
                    {
                        hub.broadcast_to_session_owners(session, "session-wait.updated", payload);
                    }
                })
            },
            Some(super::session_waits_host::AttentionHost {
                transport: Box::new(super::session_waits_host::HubAttention {
                    hub: Arc::downgrade(&ws_hub),
                    database: auth.worker(),
                    runtime: runtime.clone(),
                }),
                sink: mobile_push.clone().map(|push| {
                    Arc::new(crate::services::mobile_push::MobilePushAttentionSink(push))
                        as Arc<dyn crate::services::attention::AttentionSink>
                }),
                spawn: Box::new(move |delivery| {
                    runtime.spawn(delivery);
                }),
            }),
        );
        let session_waits = match session_waits {
            Ok(waits) => waits,
            Err(error) => {
                auth.shutdown().await?;
                return Err(error.into());
            }
        };
        // Secret prompts reach only the owner's sockets (Node broadcasts them to every socket),
        // and each raises a `secret` wait that the resolution clears (`index.ts` `SecretInputService`).
        // The payloads carry the request metadata, never the secret value.
        let secret_observer = |resolved: bool| {
            let hub = ws_hub.clone();
            let waits = session_waits.clone();
            Arc::new(
                move |request: crate::services::input_requests::InputRequest| {
                    if let Some(owner) =
                        request.user_id.as_deref().filter(|owner| !owner.is_empty())
                        && let Ok(slot) = hub.lock()
                        && let Some(hub) = slot.as_ref()
                    {
                        let (kind, payload) = if resolved {
                            (
                                "secret.resolved",
                                serde_json::json!({"id": request.id, "sessionId": request.session_id, "status": request.status}),
                            )
                        } else {
                            ("secret.requested", serde_json::json!(request))
                        };
                        hub.broadcast_to_user_session(owner, &request.session_id, kind, payload);
                    }
                    if resolved {
                        waits.secret_resolved(&request.id);
                    } else {
                        waits.secret_requested(&request);
                    }
                },
            ) as crate::services::input_requests::Observer
        };
        let secret_input = crate::services::input_requests::SecretInputService::new(
            crate::time::default_clock(),
            120_000.0,
            Some(secret_observer(false)),
            Some(secret_observer(true)),
        );
        // Chat commands run in the same terminal registry the terminal routes and sockets serve.
        let terminals = TerminalRoutes::new(auth.clone())
            .with_project_root(config.project_root.to_string_lossy().into_owned())
            .with_ws_hub(ws_hub.clone());
        #[cfg(unix)]
        let local_terminals = crate::surfaces::local_terminal::LocalTerminalControl::new();
        #[cfg(unix)]
        let terminals = terminals.with_control(local_terminals.clone());
        let terminal_monitor =
            crate::services::background_command_monitor::BackgroundCommandMonitor::new();
        let floorplan = crate::services::floorplan::FloorplanService::from_env(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../gateway/skills/floorplan"),
        )
        .with_ws_hub(ws_hub.clone());
        #[cfg(target_os = "linux")]
        let floorplan = if desktop_hook.is_some() {
            floorplan.with_desktop_compile_cache(&state_dir)
        } else {
            floorplan
        };
        let floorplan = Arc::new(floorplan);
        let chat_terminals = cfg!(unix).then(|| {
            super::chat_terminal::ChatTerminals::new(
                auth.clone(),
                terminals.clone(),
                ws_hub.clone(),
                terminal_monitor.clone(),
                super::chat_tools::session_effect_authority(
                    auth.clone(),
                    config.project_root.clone(),
                ),
            )
            .with_secrets(secret_input.clone())
        });
        let homeassistant = Arc::new(super::homeassistant::HomeAssistant::new(&auth).await);
        let paired_mcp = std::env::var("JAIT_PUBLIC_URL")
            .ok()
            .and_then(|url| crate::providers::paired_mcp::Grants::from_public_url(url.trim()));
        let plan_run_events: crate::services::plan_worker::PlanRunEvents = {
            let hub = ws_hub.clone();
            Arc::new(move |owner, run_id, plan_id| {
                if let Ok(slot) = hub.lock()
                    && let Some(hub) = slot.as_ref()
                {
                    hub.broadcast_user_event(
                        owner,
                        serde_json::json!({
                            "type": "plan.run.changed",
                            "sessionId": "",
                            "timestamp": crate::security::protocols::now_iso8601(),
                            "payload": {"runId": run_id, "planId": plan_id},
                        }),
                    );
                }
            })
        };
        let integration =
            super::plan_integration::PlanIntegration::new(config.project_root.clone(), &state_dir);
        let graph_routes =
            composed_code_graph_routes(auth.clone(), &config.project_root, &state_dir)?;
        let query_tools = super::query_tools::QueryTools::new(graph_routes.clone())
            .with_devices(nodes.clone(), Arc::downgrade(&ws_hub));
        let plan_worker = settings_chat.then(|| {
            crate::services::plan_worker::PlanWorker::new(
                auth.worker(),
                plan_run_events.clone(),
                consent.clone(),
                integration.clone(),
                query_tools.clone(),
                provider_registry.clone(),
            )
        });
        let thread_routes = ThreadRoutes::with_provider_check(auth.clone(), {
            let registry = provider_registry.clone();
            Arc::new(move |user: &str, provider: &str| registry.is_visible_to(provider, user))
        })
        .with_paired_mcp(paired_mcp.clone())
        .with_plan_worker(plan_worker.clone())
        .with_persona_node_provider_check({
            let nodes = nodes.clone();
            Arc::new(move |owner, provider| {
                let nodes = nodes.clone();
                Box::pin(async move {
                    nodes.filesystem_nodes(owner).await.is_ok_and(|nodes| {
                        nodes.iter().any(|node| {
                            node["providers"].as_array().is_some_and(|providers| {
                                providers.iter().any(|id| id.as_str() == Some(&provider))
                            })
                        })
                    })
                })
            })
        });
        let thread_control = Arc::new(thread_routes.clone());
        let scheduler_stop = crate::execution::process_runner::ProcessCancellation::default();
        // Reconcile scheduler state before starting services that retain database ownership.
        let mut scheduler_options = crate::scheduler::service::SchedulerOptions::new(
            auth.worker(),
            config.project_root.to_string_lossy().into_owned(),
            super::tools_mount::scheduled_tool_executor(
                auth.clone(),
                consent.clone(),
                config.project_root.clone(),
                scheduler_stop.clone(),
                messenger_bridge.clone(),
                Some(calendar_tools.clone()),
                Some(homeassistant.clone()),
                chat_terminals.clone(),
                Some(thread_control.clone()),
            ),
        );
        scheduler_options.on_executed = Some({
            let events = owner_events.clone();
            Arc::new(move |owner, result| {
                if let Some(owner) = owner {
                    let mut payload = result.clone();
                    payload["type"] = serde_json::json!("scheduler.executed");
                    events(owner, "session.created", payload);
                }
                Ok(())
            })
        });
        let scheduler = crate::scheduler::service::SchedulerService::new(scheduler_options);
        if let Err(error) = scheduler.reconcile_interrupted_runs().await {
            auth.shutdown().await?;
            return Err(error.into());
        }
        let screen_shares: crate::ws::ScreenShares = Arc::new(Mutex::new(Default::default()));
        let screen_routes = super::channels_mount::screen_share_routes(
            &auth,
            screen_shares.clone(),
            Arc::downgrade(&ws_hub),
        );
        let screen_control = screen_routes.control.clone();
        let filesystem_nodes = Arc::new(GatewayFilesystemNodes {
            gateway: std::sync::Mutex::new(None),
            registry: nodes.clone(),
            hub: ws_hub.clone(),
        });
        let question_observer = |kind: &'static str| {
            let hub = ws_hub.clone();
            let waits = session_waits.clone();
            Arc::new(
                move |request: crate::services::input_requests::InputRequest| {
                    if let Some(owner) =
                        request.user_id.as_deref().filter(|owner| !owner.is_empty())
                        && let Ok(slot) = hub.lock()
                        && let Some(hub) = slot.as_ref()
                    {
                        let payload = if kind == "user-question.resolved" {
                            serde_json::json!({"id": request.id, "sessionId": request.session_id, "status": request.status})
                        } else {
                            serde_json::json!(request)
                        };
                        hub.broadcast_to_user_session(owner, &request.session_id, kind, payload);
                    }
                    // As in `index.ts`, the wait follows the question event.
                    if kind == "user-question.resolved" {
                        waits.question_resolved(&request.id, request.status == "submitted");
                    } else {
                        waits.question_requested(&request);
                    }
                },
            ) as crate::services::input_requests::Observer
        };
        let questions = crate::services::input_requests::UserQuestionService::new(
            crate::time::default_clock(),
            Some(question_observer("user-question.requested")),
            Some(question_observer("user-question.resolved")),
        );
        let model_fetchers = crate::providers::model_fetchers::ModelFetchers::new(
            Arc::new(
                crate::providers::model_fetchers::SystemCatalogueHttp::with_client(
                    reqwest::Client::builder()
                        .redirect(reqwest::redirect::Policy::none())
                        .build()
                        .map_err(|e| ApplicationError::from(e.to_string()))?,
                ),
            ),
            None,
        );
        let provider_runtime = Arc::new(crate::providers::registry_runtime::RegistryRuntime {
            snapshot: crate::providers::registry_runtime::gateway_snapshot(
                provider_registry.clone(),
            ),
            registry: provider_registry.clone(),
            settings: Arc::new(crate::routes::providers::DbSettingsStore::new(&auth)),
            fetchers: model_fetchers.clone(),
            config: crate::services::jait_models::JaitModelsConfig {
                openai_api_key: std::env::var("OPENAI_API_KEY").unwrap_or_default(),
                openai_base_url: std::env::var("OPENAI_BASE_URL").unwrap_or_else(|_| {
                    crate::services::jait_models::JaitModelsConfig::default().openai_base_url
                }),
                ollama_url: std::env::var("OLLAMA_URL").unwrap_or_else(|_| {
                    crate::services::jait_models::JaitModelsConfig::default().ollama_url
                }),
                omniroute_base_url: std::env::var("OMNIROUTE_BASE_URL").unwrap_or_else(|_| {
                    crate::services::jait_models::JaitModelsConfig::default().omniroute_base_url
                }),
                omniroute_api_key: std::env::var("OMNIROUTE_API_KEY").unwrap_or_default(),
            },
        });
        auth.configure_auto_warm(provider_runtime.clone());
        // The settings factory needs the opened auth state, so it is built here on request.
        let repository_events: crate::routes::repositories::RepositoryEventSink = {
            let hub = ws_hub.clone();
            Arc::new(move |owner, kind, payload| {
                if let Ok(slot) = hub.lock()
                    && let Some(hub) = slot.as_ref()
                {
                    hub.broadcast_to_user(owner, kind, payload);
                }
            })
        };
        let team_tools = super::team_chat_mount::TeamTools::new(auth.worker());
        let acp_mcp = super::acp_mcp::Grants::with_settings_key(auth.signing_secret());
        let acp_sessions = super::chat_acp::AcpSessionPool::new();
        let external_mcp = super::external_mcp::Hub::new(
            state_dir.clone(),
            config.project_root.clone(),
            auth.clone(),
        );
        #[cfg(target_os = "linux")]
        let secret_files = super::secret_files::SecretFiles::new(
            auth.clone(),
            config.project_root.clone(),
            secret_input.clone(),
            crate::services::user_secrets::UserSecretService::new(&secrets_key),
            external_mcp.clone(),
        );
        let channel_events_hub = Arc::downgrade(&ws_hub);
        let channels = super::channels_host::native_channel_host(
            &auth,
            Arc::new(move |id| {
                if let Some(slot) = channel_events_hub.upgrade()
                    && let Ok(slot) = slot.lock()
                    && let Some(hub) = slot.as_ref()
                {
                    hub.broadcast_channel_status_changed(id);
                }
            }),
        )
        .map_err(std::io::Error::other)?;
        let plan_routes = crate::routes::plan_runs::PlanRunRoutes {
            auth: auth.clone(),
            worker: plan_worker.clone(),
            events: plan_run_events.clone(),
            integration,
            consent: Some(consent.clone()),
        };
        let account_tools = super::account_tools::AccountTools::new(
            auth.clone(),
            config.project_root.clone(),
            #[cfg(target_os = "linux")]
            state_dir.clone(),
            secret_input.clone(),
            crate::services::user_secrets::UserSecretService::new(&secrets_key),
            channels.clone(),
        );
        let mut email_routes = super::channels_mount::email_routes(&auth, &secrets_key)
            .await
            .map_err(std::io::Error::other)?;
        email_routes.calendar = Some(calendar.clone());
        let email = email_routes.email.clone();
        let responsibility_sources = crate::services::agent_work::sources::Sources::new(
            calendar.clone(),
            email.clone(),
            messenger.clone(),
        );
        let utcp_review = super::utcp::PendingReview::default();
        let personal_tools = super::tools_mount::PersonalTools {
            mail_questions: questions.clone(),
            utcp_review: utcp_review.clone(),
            utcp_dir: state_dir.clone(),
            account: account_tools,
            mail: super::mail_tools::MailTools {
                paired: None,
                auth: auth.clone(),
                root: config.project_root.clone(),
                email: email.clone(),
                hub: ws_hub.clone(),
            },
            plans: super::plan_tools::PlanTools::new(
                plan_routes.clone(),
                repository_events.clone(),
                config.project_root.clone(),
            ),
        };
        let (factory, saved_loops) = match (factory, settings_chat) {
            (Some(factory), _) => (Some(factory), None),
            (None, true) => {
                let factory = super::chat_settings::SettingsChatFactory::new(
                    auth.clone(),
                    consent.clone(),
                    config.project_root.clone(),
                )
                .with_node_hub(ws_hub.clone())
                .with_acp(super::chat_settings::SettingsChatFactory::acp_from_env())
                .with_acp_mcp(acp_mcp.clone())
                .with_acp_sessions(acp_sessions.clone())
                .with_gateway_tools(
                    external_mcp.clone(),
                    personal_tools.clone(),
                    #[cfg(target_os = "linux")]
                    secret_files.clone(),
                )
                .with_registered_acp(provider_registry.clone())
                .with_model_fetchers(model_fetchers.clone())
                .with_questions(questions.clone())
                .with_messenger(messenger_bridge.clone(), messenger.clone())
                .with_calendar(calendar_tools.clone())
                .with_browser_tools(browser_tools.clone())
                .with_query_tools(query_tools.clone())
                .with_floorplan(floorplan.clone())
                .with_team_tools(team_tools.clone())
                .with_thread_control(thread_control.clone())
                .with_homeassistant(homeassistant.clone())
                .with_saved_loops(
                    repository_events.clone(),
                    {
                        let wake = loop_wake.clone();
                        Arc::new(move |session: &str| {
                            let _ = wake.send(session.to_owned());
                            Ok(())
                        })
                    },
                    state_dir.clone(),
                    terminal_monitor.clone(),
                    Some(session_waits.clone()),
                )
                // Only Unix builds attach a local terminal runtime to the routes.
                .with_terminals(chat_terminals.clone());
                let saved_loops = factory.saved_loops();
                (Some(Arc::new(factory) as Arc<dyn ChatFactory>), saved_loops)
            }
            (None, false) => (None, None),
        };
        let thread_events: crate::routes::threads::ThreadEventSink = {
            let hub = ws_hub.clone();
            Arc::new(move |kind: &str, payload: serde_json::Value| {
                if let Ok(slot) = hub.lock()
                    && let Some(hub) = slot.as_ref()
                {
                    hub.broadcast_all(kind, payload);
                }
            })
        };
        let session_events: crate::routes::chat::SessionEventSink = {
            let hub = ws_hub.clone();
            Arc::new(
                move |owner: &str, session: &str, kind: &str, payload: serde_json::Value| {
                    if let Ok(slot) = hub.lock()
                        && let Some(hub) = slot.as_ref()
                    {
                        if matches!(kind, "message.started" | "message.complete") {
                            hub.broadcast_to_session(session, kind, payload);
                        } else {
                            hub.broadcast_to_user_session(owner, session, kind, payload);
                        }
                    }
                },
            )
        };
        let project_activity: crate::services::projects::ProjectActivitySink = {
            let hub = ws_hub.clone();
            Arc::new(move |project, timestamp, audience| {
                if let Ok(slot) = hub.lock()
                    && let Some(hub) = slot.as_ref()
                {
                    hub.broadcast_project_activity(project, timestamp, audience);
                }
            })
        };
        let runtime_mode_sync: RuntimeModeSync = {
            let acp_sessions = acp_sessions.clone();
            let acp_mcp = acp_mcp.clone();
            let runtime = tokio::runtime::Handle::current();
            Arc::new(move |session, mode| {
                let _guard = runtime.enter();
                acp_mcp.set_session_runtime_mode(session, mode);
                acp_sessions.set_runtime_mode(session, mode);
            })
        };
        let consent_routes = settings_chat.then(|| {
            let mut routes = super::consent_mount::composed_consent_routes(&auth, consent.clone());
            let worker = auth.worker();
            let runtime = tokio::runtime::Handle::current();
            let hub = ws_hub.clone();
            let sync = runtime_mode_sync.clone();
            routes.on_switch_to_full_access = Some(Arc::new(move |user, session| {
                let (user_id, session_id) = (user.to_owned(), session.to_owned());
                let sync = sync.clone();
                let owned = runtime
                    .block_on(worker.run(move |db| {
                        if crate::services::sessions::SessionService::new(db)
                            .get(&session_id, Some(&user_id))?
                            .is_none()
                        {
                            return Ok(false);
                        }
                        let entries = serde_json::Map::from_iter([(
                            "chat.providerRuntimeMode".into(),
                            serde_json::json!("full-access"),
                        )]);
                        crate::services::json_state::SessionStateService::new(db)
                            .set(&session_id, &entries)?;
                        sync(
                            &session_id,
                            crate::providers::contracts::RuntimeMode::FullAccess,
                        );
                        Ok(true)
                    }))
                    .map_err(|error| error.to_string())?;
                if !owned {
                    return Ok(());
                }
                if let Ok(slot) = hub.lock()
                    && let Some(hub) = slot.as_ref()
                {
                    hub.broadcast_to_user_session(
                        user,
                        session,
                        "ui.state-sync",
                        serde_json::json!({
                            "key": "chat.providerRuntimeMode",
                            "value": "full-access",
                        }),
                    );
                }
                Ok(())
            }));
            routes
        });
        let (skill_routes, turn_skills) = super::skills_mount::composed_skill_routes(
            auth.clone(),
            &config.project_root,
            &std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| config.project_root.clone()),
            state_dir.to_str(),
        );
        let chat = factory
            .map(|factory| {
                ChatRoutes::new(
                    auth.clone(),
                    factory,
                    super::chat_sessions::SessionTurnManager::new(NonZeroU16::new(64).unwrap()),
                    config.project_root.clone(),
                )
                .map(|mut chat| {
                    chat.limits.max_active = NonZeroU16::new(64).unwrap();
                    chat.limits.channel_capacity = 32;
                    #[cfg(target_os = "linux")]
                    {
                        chat.loop_guards = Some(super::chat_loop_guard::LoopGuardStore::new(
                            state_dir.clone(),
                        ));
                    }
                    chat.team_wake = team_tools.wake.clone();
                    chat.upload_slots = Some(Arc::new(tokio::sync::Semaphore::new(2)));
                    chat.turn_skills = turn_skills.clone();
                    chat.auto_provider = Some(provider_runtime.clone());
                    chat.provider_directory = Some(provider_directory.clone());
                    chat.project_activity = Some(project_activity.clone());
                    chat.consent = Some(consent.clone());
                    chat.consent_claim = consent_routes
                        .as_ref()
                        .and_then(|routes| routes.claim.clone());
                    chat.completion = Some(super::chat_completion::completion_sink(
                        auth.worker(),
                        ws_hub.clone(),
                        mobile_push.clone(),
                    ));
                    chat.thread_completion = Some(super::chat_completion::user_notification_sink(
                        ws_hub.clone(),
                        mobile_push.clone(),
                    ));
                    chat.loop_attention = Some(super::chat_completion::loop_attention_sink(
                        auth.worker(),
                        ws_hub.clone(),
                        mobile_push.clone(),
                    ));
                    chat.session_waits = Some(session_waits.clone());
                    chat.paired_mcp = paired_mcp.clone();
                    chat.filesystem_nodes = Some(filesystem_nodes.clone());
                    if settings_chat {
                        chat.loop_wake = Some(loop_wake.clone());
                    }
                    chat.with_database_owner(database_owner.clone())
                        .with_user_events(repository_events.clone())
                        .with_thread_events(thread_events.clone())
                        .with_session_events(session_events.clone())
                        .with_ws_hub(ws_hub.clone())
                })
            })
            .transpose()?;
        let turn_cancel: crate::routes::threads::TurnCancel = {
            let chat = chat.clone();
            Arc::new(move |owner: &str, session: &str| {
                chat.as_ref()
                    .and_then(|chat| chat.cancel_thread_turn(owner, session))
            })
        };
        let mut sessions = SessionRoutes::new(
            auth.clone(),
            config.project_root.to_string_lossy().into_owned(),
        );
        sessions.project_activity = Some(project_activity.clone());
        sessions.runtime = Arc::new(SessionRuntimeAdapter {
            titles: Some(super::session_title::SessionTitles {
                auth: auth.clone(),
                root: config.project_root.clone(),
                consent: consent.clone(),
                hub: ws_hub.clone(),
                directory: provider_directory.clone(),
            }),
            chat: chat.clone(),
            hub: ws_hub.clone(),
            providers: provider_registry.clone(),
            nodes: Some(nodes.clone()),
            runtime_mode_sync: Some(runtime_mode_sync.clone()),
        });
        let health = HealthState::new(config.health, HealthSnapshot::default());
        let terminal_routes = terminals.clone();
        // Project roots come from the project records the same store confirms, so the
        // router needs no separately configured root and cannot be pointed elsewhere.
        let mut projects =
            ProjectRoutes::new(auth.clone()).with_surfaces(terminals.registry().clone());
        projects.project_activity = Some(project_activity.clone());
        projects.node_hub = Arc::downgrade(&ws_hub);
        let meeting_routes = crate::routes::meeting_recordings::MeetingRecordingRoutes::new(
            auth.clone(),
            crate::services::user_secrets::UserSecretService::new(&secrets_key),
        )
        .map_err(|error| ApplicationError::from(error.to_string()))?
        .with_provider(super::meeting_provider::provider(
            auth.clone(),
            provider_runtime.clone(),
            consent.clone(),
        ));
        let voice_config = VoiceRouteConfig::from_env();
        let mut voice = VoiceRoutes::new(auth.clone(), voice_config.clone())
            .with_meeting_dictation(meeting_routes.dictation())
            .with_settings(Arc::new(crate::routes::voice::DbVoiceSettings::new(&auth)));
        if let Ok(transport) = crate::services::system_one::HttpDecisionTransport::new(1 << 20) {
            voice = voice.with_system_one(Arc::new(crate::services::system_one::SystemOne::new(
                Arc::new(transport),
            )));
        }
        if let Some(stt) = crate::voice::http::configured_from_env(&voice_config).await {
            voice = voice.with_transcription(Arc::new(stt));
        }
        let assessments =
            super::channels_mount::assessment_registry().map_err(std::io::Error::other)?;
        let preview_ports = crate::routes::preview_proxy::PreviewPortRegistry::default();
        let mut project_collection =
            crate::routes::projects::ProjectCollectionRoutes::new(auth.clone());
        project_collection.events = Some(repository_events.clone());
        project_collection.filesystem_hub = Some(ws_hub.clone());
        project_collection.project_activity = Some(project_activity);
        project_collection.project_events = Some(owner_events.clone());
        let repo_generator = super::repository_generation::strategy_generator(
            &auth,
            consent.clone(),
            ws_hub.clone(),
            provider_directory.clone(),
            provider_registry.clone(),
            filesystem_nodes.clone(),
        );
        let mut repository_routes = RepositoryRoutes::new(auth.clone());
        repository_routes.events = Some(repository_events.clone());
        repository_routes.generator = Some(repo_generator.clone());
        // Consent requests raise "Waiting for approval" and an attention item for the chat's
        // owner until decided; the bridge stops with the scheduler at shutdown.
        use super::session_waits_host::{ConsentAttentionResolver, ConsentAttentionTarget};
        let session_owner: ConsentAttentionResolver = {
            let auth = auth.clone();
            Arc::new(move |session: String| {
                let auth = auth.clone();
                Box::pin(async move {
                    auth.with_database(move |db| {
                        if session.starts_with("workflow:") {
                            let owner = crate::security::control_access::workflow_consent_owner(
                                db, &session,
                            )?;
                            return Ok(owner.map_or_else(
                                ConsentAttentionTarget::default,
                                |owner| ConsentAttentionTarget {
                                    user_id: Some(owner.user_id),
                                    origin_session_id: owner.origin_session_id,
                                },
                            ));
                        }
                        let user_id = crate::services::sessions::SessionService::new(db)
                            .get(&session, None)?
                            .and_then(|record| record.user_id)
                            .filter(|user| !user.is_empty());
                        Ok(ConsentAttentionTarget {
                            user_id,
                            origin_session_id: None,
                        })
                    })
                    .await
                    .unwrap_or_default()
                })
            })
        };
        if let Err(error) = session_waits.spawn_consent_bridge(
            consent.clone(),
            Some(session_owner),
            scheduler_stop.clone(),
        ) {
            auth.shutdown().await?;
            return Err(error.into());
        }
        let meetings = meeting_routes.worker();
        let git_routes = GitRoutes::new(auth.clone())
            .with_device_inventory(Arc::downgrade(&ws_hub))
            .with_authority(super::git_mount::git_authority(
                &auth,
                Some(git_network.clone()),
            ))
            .with_network(super::git_network::gate(git_network.clone()))
            .with_user_secrets(Some(crate::services::user_secrets::UserSecretService::new(
                &secrets_key,
            )));
        let mut pull_requests = crate::routes::pull_requests::PullRequestRoutes::new(auth.clone());
        let pull_request_port = crate::routes::git::pull_request_port(
            git_routes.clone(),
            super::git_mount::pull_request_authority(state_dir.clone(), git_network),
        );
        pull_requests.reads = Some(pull_request_port.clone());
        pull_requests.writes = Some(pull_request_port);
        #[cfg(unix)]
        let managed_sign_in = managed_preview.is_some();
        #[cfg(not(unix))]
        let managed_sign_in = false;
        let command_setup =
            std::env::var("JAIT_BROWSER_PROFILE_SETUP_CMD").is_ok_and(|s| !s.trim().is_empty());
        let sign_in_enabled = if command_setup {
            std::env::var("JAIT_BROWSER_PROFILE_STOP_CMD").is_ok_and(|s| !s.trim().is_empty())
        } else {
            managed_sign_in
        };
        let profile_launcher: Arc<dyn crate::routes::browser_profiles::ProfileBrowserLauncher> =
            Arc::new(crate::routes::browser_profiles::EnvOrUnavailableProfileLauncher);
        // Keep explicit command overrides paired. Private setup shares the pinned
        // local engine, never an ambient Docker context or a project mount.
        #[cfg(unix)]
        let profile_launcher = match &managed_preview {
            Some(config)
                if !std::env::var("JAIT_BROWSER_PROFILE_SETUP_CMD")
                    .is_ok_and(|cmd| !cmd.trim().is_empty()) =>
            {
                config.profile_launcher()
            }
            _ => profile_launcher,
        };
        let browser_profiles = Arc::new(crate::routes::browser_profiles::BrowserProfileState::new(
            profile_store.clone(),
            profile_launcher,
        ));
        let live_view_ports = crate::routes::preview_proxy::PreviewPortRegistry::with_profiles(
            browser_profiles.clone(),
        );
        let persona_self_check = Arc::new(
            crate::services::persona_self_check::PersonaSelfCheck::new(auth.worker())
                .with_private_review(super::meeting_provider::private_review(
                    auth.clone(),
                    provider_runtime.clone(),
                    consent.clone(),
                ))
                .with_chat(chat.clone()),
        );
        let provider_updates =
            super::provider_updates::local_service().map_err(ApplicationError::from)?;
        let provider_login_watches = crate::routes::providers::ProviderLoginWatches::default();
        let interactive_tools = super::tools_mount::InteractiveTools {
            personal_tools,
            query_tools,
            #[cfg(target_os = "linux")]
            secret_files,
            external_mcp: external_mcp.clone(),
            floorplan: floorplan.clone(),
            homeassistant,
            messenger: messenger_bridge.clone(),
            calendar: calendar_tools.clone(),
            browser_tools: browser_tools.clone(),
            team_tools: team_tools.clone(),
            thread_control: thread_control.clone(),
            chat_terminals: chat_terminals.clone(),
        };
        let provider_routes = crate::routes::providers::ProviderRoutes {
            nodes: nodes.clone(),
            auth: auth.clone(),
            directory: Some(provider_directory.clone()),
            providers: Some(provider_runtime.clone()),
            usage: Some(Arc::new(
                crate::providers::db_accounts::DbUsageStore::new(
                    &auth,
                    provider_directory.accounts(),
                    nodes.clone(),
                )
                .map_err(ApplicationError::from)?,
            )),
            settings: Some(Arc::new(crate::routes::providers::DbSettingsStore::new(
                &auth,
            ))),
            probes: Some(Arc::new(
                crate::providers::http_probes::HttpProviderProbes::from_env()
                    .map_err(ApplicationError::from)?,
            )),
            ws_hub: ws_hub.clone(),
            updates: provider_updates.clone(),
            update_checks_enabled: super::provider_updates::background_checks_enabled(),
            remote_updates: crate::routes::providers::remote::RemoteUpdates::new(
                super::provider_updates::background_checks_enabled(),
            ),
            login_watches: provider_login_watches.clone(),
        };
        let router = Router::new()
            .route("/health", get(application_health))
            .with_state((auth.clone(), health))
            .merge(auth.clone().router())
            .merge(sessions.clone().router_with_chat_trajectory(chat.clone()))
            .merge(terminals.router())
            .merge(super::tools_mount::tools_routes(
                &auth,
                consent.clone(),
                config.project_root.clone(),
                ws_hub.clone(),
                interactive_tools.clone(),
            ))
            .merge(projects.router())
            .merge(project_collection.router())
            .merge(crate::routes::node_credentials::NodeCredentialRoutes { auth: auth.clone(), hub: ws_hub.clone() }.router())
            .merge(crate::routes::node_pairing::router(auth.clone()))
            .merge(crate::routes::terminal_chat::TerminalChatRoutes {
                auth: auth.clone(),
                sessions: sessions.clone(),
                chat: chat.clone(),
                providers: provider_routes.clone(),
                skills: skill_routes.clone(),
            }.router())
            .merge(
                thread_routes
                .with_responsibility_sources(responsibility_sources.clone())
                .with_self_check(persona_self_check.clone())
                .with_thread_lifecycle(owner_events.clone())
                .with_turn_cancel(turn_cancel.clone())
                .with_thread_turn_starter({
                    let chat = chat.clone();
                    // Tool execution runs on the chat-tools thread's
                    // current-thread runtime; turns admitted there can be
                    // dropped when that execution context moves on. Admit on
                    // the main runtime so detached turns outlive the call.
                    let main_handle = tokio::runtime::Handle::try_current().ok();
                    Arc::new(move |owner, thread_id, kind, payload| {
                        let chat = chat.clone();
                        let main_handle = main_handle.clone();
                        Box::pin(async move {
                            let Some(chat) = chat else {
                                return Err("Thread runner is unavailable on this gateway.".into());
                            };
                            match main_handle {
                                Some(handle) => handle
                                    .spawn(async move {
                                        chat.mounted_admit_thread_turn(&owner, &thread_id, &kind, payload)
                                            .await
                                    })
                                    .await
                                    .map_err(|error| error.to_string())?,
                                None => {
                                    chat.mounted_admit_thread_turn(&owner, &thread_id, &kind, payload)
                                        .await
                                }
                            }
                        })
                    })
                })
                .with_git_runner({
                    let git_routes = git_routes.clone();
                    Arc::new(move |owner, cwd, action, commit_message, feature_branch, base_branch, github_token| {
                        let git_routes = git_routes.clone();
                        Box::pin(async move {
                            if action == "commit" {
                                // Local-only commit inside the git routes'
                                // scoped worker (no network authority).
                                git_routes
                                    .execute_commit_action(
                                        &owner,
                                        &cwd,
                                        commit_message,
                                        feature_branch,
                                        base_branch,
                                    )
                                    .await
                                    .map_err(|(_status, message)| message)
                            } else {
                                // Push/PR go through the git routes so network
                                // authority and consent checks apply.
                                git_routes
                                    .execute_stacked_pr(
                                        &owner,
                                        &cwd,
                                        commit_message,
                                        base_branch,
                                        None,
                                        github_token,
                                    )
                                    .await
                                    .map_err(|(_status, message)| message)
                            }
                        })
                    })
                })
                .with_ws_hub(ws_hub.clone())
                .with_pr_runner({
                    let git_routes = git_routes.clone();
                    Arc::new(move |owner, cwd, commit_message, base_branch, expected_branch| {
                        let git_routes = git_routes.clone();
                        Box::pin(async move {
                            git_routes
                                .execute_stacked_pr(
                                    &owner,
                                    &cwd,
                                    commit_message,
                                    base_branch,
                                    expected_branch,
                                    None,
                                )
                                .await
                        })
                    })
                })
                .router(),
            )
            .merge(ReminderRoutes::new(auth.clone()).with_native_projects().with_native_threads().with_native_memory().router())
            .merge(composed_filesystem_routes(auth.clone(), &config.project_root, filesystem_nodes.clone()).router())
            .merge(AssistantProfileRoutes { auth: auth.clone() }.router())
            .merge(
                FloorplanRoutes::new(auth.clone(), floorplan)
                .with_ws_hub(ws_hub.clone())
                .router(),
            )
            .merge(
                UserQuestionRoutes {
                    auth: auth.clone(),
                    questions: questions.clone(),
                }
                .router(),
            )
            .merge({
                let mut plans = PlanRoutes::new(auth.clone());
                plans.events = Some(repository_events.clone());
                plans.generator = Some(repo_generator.clone());
                plans.router()
            })
            .merge(plan_routes.router())
            .merge(meeting_routes.router())
            .merge(super::team_chat_mount::TeamChatRoutes {
                auth: auth.clone(),
                wake: chat.as_ref().map(|chat| chat.team_wake.clone()),
            }.router())
            .merge(graph_routes.router())
            .merge(
                UpdateRoutes {
                    auth: auth.clone(),
                    backend: Arc::new(
                        crate::routes::update::NativeUpdateBackend::new(state_dir.clone())
                            .map_err(|error| ApplicationError::from(error.detail))?,
                    ),
                    nodes: Some(nodes.clone()),
                    node_dispatch: ws_hub.clone(),
                    current_version: crate::VERSION.to_owned(),
                    systemd_managed: std::env::var_os("INVOCATION_ID")
                        .is_some_and(|value| !value.is_empty()),
                }
                .router(),
            )
            .merge(crate::routes::providers::router(provider_routes))
            .merge({
                let mut proposals = RepoProposalRoutes::new(auth.clone());
                proposals.generator = Some(repo_generator.clone());
                proposals.router()
            })
            .merge(repository_routes.router())
            .merge(voice.router())
            .merge(
                Router::new()
                    .route("/api/voice-assistant/status", get(voice_assistant_status))
                    .with_state(auth.clone()),
            )
            .merge(skill_routes.router())
            .merge(
                EnvironmentRoutes {
                    auth: auth.clone(),
                    assistants: Some(auth.worker()),
                    projects: Some(auth.worker()),
                    repositories: Some(auth.worker()),
                    network_hosts: Some(auth.worker()),
                    providers: Some(provider_registry.clone()),
                    nodes: Some(Arc::new(EnvironmentNodes { registry: nodes.clone(), filesystem: filesystem_nodes.clone() })),
                    clock: crate::time::default_clock(),
                }
                .router(),
            )
            .merge(pull_requests.router())
            .merge(screen_routes.router())
            .merge(
                super::channels_mount::github_app_routes(&auth, &secrets_key)
                    .map_err(std::io::Error::other)?
                    .0
                    .router(),
            )
            .merge({
                let mut routes = crate::routes::agent_control::AgentControlRoutes::new(auth.clone());
                let halt_checks = persona_self_check.clone();
                let halt_chat = chat.clone();
                let halt_grants = paired_mcp.clone();
                let halt_plans = plan_worker.clone();
                let plan_run_events = plan_run_events.clone();
                routes.on_halt_persisted = Arc::new(move |db, owner| {
                    halt_checks.halt(owner);
                    if let Some(grants) = &halt_grants {
                        grants.revoke_owner(owner);
                    }
                    if let Some(chat) = &halt_chat {
                        chat.cancel_owner_threads(owner);
                    }
                    if halt_plans.is_some() {
                        for (run_id, plan_id) in
                            crate::services::plan_runs::PlanRunStore(db).pause_owner_runs(owner)?
                        {
                            plan_run_events(owner, &run_id, plan_id.as_deref());
                        }
                    }
                    Ok(())
                });
                let hub = ws_hub.clone();
                let team_wake = chat.as_ref().map(|chat| chat.team_wake.clone());
                routes.on_change = Arc::new(move |owner, state| {
                    if !state.halted && let Some(wake) = &team_wake {
                        wake.notify_one();
                    }
                    if let Ok(slot) = hub.lock()
                        && let Some(hub) = slot.as_ref()
                    {
                        hub.broadcast_user_event(owner, serde_json::json!({
                            "type": "agent.halted",
                            "sessionId": "",
                            "timestamp": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
                            "payload": state,
                        }));
                    }
                    Ok(())
                });
                let halt_auth = auth.clone();
                let halt_worker = plan_worker.clone();
                let halt_hub = ws_hub.clone();
                let thread_events = owner_events.clone();
                routes.stop_running = std::sync::Arc::new(move |owner| {
                    let halt_auth = halt_auth.clone();
                    let halt_worker = halt_worker.clone();
                    let halt_hub = halt_hub.lock().ok().and_then(|slot| slot.clone());
                    let thread_events = thread_events.clone();
                    Box::pin(async move {
                        let paired_owner = owner.clone();
                        let paired_auth = halt_auth.clone();
                        let stop_paired = async move {
                            crate::routes::threads::halt_paired_threads(
                                &paired_auth, halt_hub, &paired_owner, &thread_events,
                            ).await
                        };
                        let now = chrono::Utc::now()
                            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
                        let stop_local = halt_auth
                            .with_database(move |db| {
                                let mut count: u64 = 0;
                                // Stop running chat loops persisted in sessions.metadata.
                                let mut loop_stmt = db.prepare(
                                    "SELECT id, metadata FROM sessions
                                     WHERE user_id = ?1 AND metadata LIKE '%\"loop\"%'",
                                )?;
                                let loop_rows: Vec<(String, String)> = loop_stmt
                                    .query_map(rusqlite::params![&owner], |row| {
                                        Ok((row.get(0)?, row.get(1)?))
                                    })?
                                    .filter_map(Result::ok)
                                    .collect();
                                for (sid, raw_meta) in loop_rows {
                                    if let Ok(mut meta) = serde_json::from_str::<serde_json::Value>(&raw_meta)
                                        && let Some(gl) = meta
                                            .get_mut("loop")
                                            .and_then(serde_json::Value::as_object_mut)
                                        && gl.get("status").and_then(serde_json::Value::as_str)
                                            == Some("running")
                                    {
                                        gl.insert("status".into(), serde_json::json!("stopped"));
                                        gl.insert("updatedAt".into(), serde_json::json!(&now));
                                        if let Ok(serialized) = serde_json::to_string(&meta) {
                                            let _ = db.execute(
                                                "UPDATE sessions SET metadata = ?1 WHERE id = ?2",
                                                rusqlite::params![&serialized, &sid],
                                            );
                                            count += 1;
                                        }
                                    }
                                }
                                // Like Node `orchestrator.stopForUser`: abort the owner's
                                // active attempt (recorded as interrupted because the halt is
                                // already persisted) and leave runs paused, never cancelled.
                                if let Some(worker) = &halt_worker
                                    && worker.cancel_owner(&owner)
                                {
                                    count += 1;
                                }
                                Ok(count)
                            });
                        let (local, paired) = tokio::join!(stop_local, stop_paired);
                        let (mut stopped, mut errors) = paired.unwrap_or_else(|error| (0, vec![error]));
                        match local {
                            Ok(count) => stopped += count,
                            Err(error) => errors.push(error.to_string()),
                        }
                        Ok(crate::services::agent_control::AgentStopResult::Details {
                            stopped: stopped as f64,
                            errors,
                        })
                    })
                });
                routes.router()
            })
            .merge(
                crate::routes::trust::TrustRoutes {
                    auth: auth.clone(),
                    trust: crate::security::trust_worker::TrustWorker::from_worker(auth.worker()),
                }
                .router(),
            )
            .merge(
                super::channels_mount::hook_routes(
                    &auth,
                    scheduler.clone(),
                    &config.project_root,
                    desktop_hook,
                )
                .router(),
            )
            .merge(email_routes.router());
        #[cfg(unix)]
        let (preview_routes, preview_browser_host, preview_runtime) =
            super::preview_mount::mount_preview(
                auth.clone(),
                consent.clone(),
                preview_ports.clone(),
                live_view_ports.clone(),
                ws_hub.clone(),
                managed_preview,
            );
        #[cfg(unix)]
        {
            browser_tools.attach(&preview_runtime, questions.clone());
            browser_tools.attach_preview_tools(super::preview_chat::new(
                preview_routes.clone(),
                auth.clone(),
                Arc::downgrade(&ws_hub),
            ));
        }
        #[cfg(not(unix))]
        let (preview_routes, preview_browser_host) = super::preview_mount::preview_routes_with_host(
            auth.clone(),
            consent.clone(),
            preview_ports.clone(),
            live_view_ports.clone(),
            ws_hub.clone(),
        );
        let preview_routes = Arc::new(preview_routes);
        let router = router
            .merge(preview_routes.as_ref().clone().router())
            .merge(crate::routes::preview_file::PreviewFileRoutes { auth: auth.clone() }.router())
            .merge(
                crate::routes::browser_screenshot::BrowserScreenshotRoutes { auth: auth.clone() }
                    .router(),
            )
            .merge(
                crate::routes::preview_proxy::PreviewProxyRoutes {
                    auth: auth.clone(),
                    ports: preview_ports.clone(),
                    live_ports: live_view_ports.clone(),
                }
                .router(),
            )
            .merge(
                super::channels_mount::network_routes(&auth, assessments.clone())
                    .map_err(std::io::Error::other)?
                    .with_terminals(Arc::new(terminal_routes.clone()))
                    .router(),
            )
            .merge(
                super::channels_mount::security_workbench_routes(
                    &auth,
                    &assessments,
                    scheduler.clone(),
                    &config.project_root,
                )
                .await
                .map_err(std::io::Error::other)?
                .router(),
            )
            .merge(
                super::channels_mount::mcp_routes(
                    &auth,
                    consent.clone(),
                    config.project_root.clone(),
                    interactive_tools,
                    super::channels_mount::McpRouteServices {
                        questions: questions.clone(),
                        acp: acp_mcp.clone(),
                        paired: paired_mcp.clone(),
                        ws_hub: ws_hub.clone(),
                        saved_loops,
                    },
                )
                .map_err(std::io::Error::other)?,
            );
        let plugins = super::channels_mount::plugin_manager_port(&auth, &config.project_root);
        let devtools = crate::routes::browser_devtools::BrowserDevToolsState::new(
            auth.clone(),
            secrets_key.clone(),
        )
        .with_db_sessions()
        .with_host(preview_browser_host);
        let mut router = router
            .merge(devtools.clone().router())
            .merge(
                crate::routes::security_assessments::SecurityAssessmentRoutes {
                    auth: auth.clone(),
                    assessments,
                    project_database: Some(auth.clone()),
                }
                .router(),
            )
            .merge(
                crate::routes::plugins::PluginRoutes {
                    auth: auth.clone(),
                    manager: plugins.clone(),
                }
                .router(),
            )
            .merge(
                crate::routes::channels::ChannelRoutes {
                    auth: auth.clone(),
                    host: channels.clone(),
                }
                .router(),
            )
            .merge(
                crate::routes::jobs::JobRoutes {
                    auth: auth.clone(),
                    // Scheduled tools run through the chat's consent executor on the owner's
                    // own session; tools the gateway cannot run natively fail the run.
                    scheduler: scheduler.clone(),
                    project_root: config.project_root.to_string_lossy().into_owned(),
                    clock: crate::time::default_clock(),
                    providers: Some(provider_registry.clone()),
                    provider_models: {
                        Arc::new(move |provider| {
                            Box::pin(async move {
                                provider
                                    .catalogue_models()
                                    .await?
                                    .into_iter()
                                    .map(|model| {
                                        serde_json::from_value(model)
                                            .map_err(|error| error.to_string())
                                    })
                                    .collect()
                            })
                        })
                    },
                    jait_models: Some(crate::routes::jobs::JaitModelCatalogue {
                        config: provider_runtime.config.clone(),
                        fetchers: Arc::new(provider_runtime.fetchers.clone()),
                        user_api_keys: {
                            let settings = provider_runtime.settings.clone();
                            Arc::new(move |user| {
                                let settings = settings.clone();
                                Box::pin(async move {
                                    Ok(settings
                                        .api_keys(&user)
                                        .await
                                        .into_iter()
                                        .filter_map(|(key, value)| {
                                            value.as_str().map(|v| (key, v.to_owned()))
                                        })
                                        .collect())
                                })
                            })
                        },
                    }),
                }
                .router(),
            )
            .merge(
                crate::routes::maintenance::MaintenanceRoutes {
                    auth: auth.clone(),
                    backend: Arc::new(
                        super::maintenance_mount::ServiceBackend::new(auth.worker())
                            .map_err(ApplicationError::from)?,
                    ),
                    broadcast: {
                        let hub = ws_hub.clone();
                        Some(Arc::new(move |event| {
                            if let Ok(slot) = hub.lock()
                                && let Some(hub) = slot.as_ref()
                                && let Some(kind) =
                                    event.get("type").and_then(serde_json::Value::as_str)
                            {
                                hub.broadcast_all(kind, event["payload"].clone());
                            }
                            Ok(())
                        }))
                    },
                    notifications: {
                        let hub = ws_hub.clone();
                        let notifications =
                            crate::services::notifications::NotificationService::new(Arc::new(
                                move |event| {
                                    if let Ok(slot) = hub.lock()
                                        && let Some(hub) = slot.as_ref()
                                        && let Some(kind) =
                                            event.get("type").and_then(serde_json::Value::as_str)
                                    {
                                        hub.broadcast_all(kind, event["payload"].clone());
                                    }
                                    Ok(())
                                },
                            ));
                        Some(Arc::new(move |notification| {
                            notifications
                                .notify(
                                    notification.level,
                                    notification.title,
                                    &notification.body,
                                    notification.link.as_deref(),
                                )
                                .map_err(crate::tools::maintenance::MaintenanceError::Message)
                        }))
                    },
                    clock: crate::time::default_clock(),
                }
                .router(),
            )
            .merge(
                CalendarRoutes {
                    auth: auth.clone(),
                    calendar: calendar.clone(),
                    public_base: None,
                }
                .router(),
            )
            .merge(
                crate::routes::browser_profiles::BrowserProfileRoutes {
                    auth: auth.clone(),
                    state: browser_profiles.clone(),
                }
                .router(),
            )
            .merge(git_routes.router())
            .merge(
                SecretRoutes {
                    auth: auth.clone(),
                    secret_input: secret_input.clone(),
                    user_secrets: Some(crate::services::user_secrets::UserSecretService::new(
                        &secrets_key,
                    )),
                }
                .router(),
            );
        router = router.merge(crate::routes::chat_usage::router(auth.clone()));
        if let Some(chat) = &chat {
            router = router.merge(chat.router_without_trajectory());
        } else {
            router = router.merge(
                Router::new()
                    .route("/api/sessions/streaming", get(sessions_streaming))
                    .with_state(auth.clone()),
            );
        }
        let mut consent_decisions: Option<Arc<dyn crate::ws::WsConsentControl>> = None;
        if let Some(routes) = consent_routes {
            consent_decisions = Some(Arc::new(routes.clone()));
            router = router.merge(routes.router());
        }
        let calendar_callback = Arc::new(std::sync::OnceLock::new());
        router = router.merge(
            crate::routes::messenger::MessengerRoutes {
                auth: auth.clone(),
                service: messenger.clone(),
                vault: Some(crate::services::user_secrets::UserSecretService::new(
                    &secrets_key,
                )),
                calendar: Some(calendar.clone()),
                sign_in: sign_in_enabled.then(|| browser_profiles.clone()),
                calendar_callback: calendar_callback.clone(),
            }
            .router(),
        );
        router = router.merge(
            super::mobile_mount::composed_mobile_routes(&auth, consent.clone(), scheduler.clone())
                .with_notification_hub(ws_hub.clone())
                .router(),
        );
        if let Some(root) = config
            .web_root
            .as_deref()
            .filter(|r| r.join("index.html").is_file())
        {
            router = router.fallback_service(crate::runtime::web_ui::service(root));
        } else {
            router = router.route(
                "/",
                axum::routing::get(crate::runtime::web_ui::gateway_info),
            );
        }
        let gateway = Gateway::bind_router(listener, router).await;
        if let Ok(gateway) = &gateway
            && let Ok(addr) = gateway.local_addr()
        {
            acp_mcp.set_endpoint(addr);
            if let Some(uri) = crate::routes::messenger::teams_login::callback(
                addr.port(),
                std::env::var("JAIT_PUBLIC_URL").ok().as_deref(),
            ) {
                let _ = calendar_callback.set(uri);
            }
        }
        match gateway {
            Ok(gateway) => Ok(Self {
                gateway,
                _database_admission: DatabaseAdmission(auth.worker()),
                auth,
                providers: provider_registry,
                chat: chat.map(|routes| {
                    let owner = ChatOwner(Arc::new(routes));
                    team_tools.bind(&owner.0);
                    owner
                }),
                runtime_mode_sync,
                loop_wakeups: settings_chat.then_some(loop_wakeups),
                terminal_monitor,
                _database_owner: database_owner,
                store_supervisor: None,
                ws_transport: None,
                ws_hub,
                screen_shares,
                screen_control,
                nodes,
                consent: settings_chat.then_some(consent),
                consent_decisions,
                questions,
                secret_input,
                preview_routes,
                #[cfg(unix)]
                preview_runtime,
                preview_ports,
                live_view_ports,
                terminals: terminal_routes,
                #[cfg(unix)]
                local_terminals,
                meetings,
                plan_worker,
                scheduler,
                scheduler_stop,
                session_waits,
                state_dir,
                utcp_review,
                external_mcp,
                devtools,
                email,
                responsibility_sources,
                channels,
                plugins,
                provider_updates,
                provider_login_watches,
                messenger_bridge,
                messenger,
                browser_profiles,
                persona_self_check,
            }),
            Err(error) => {
                scheduler_stop.cancel();
                auth.shutdown().await?;
                Err(error.into())
            }
        }
    }

    /// Mount a store supplied by an authorized host and retain the matching
    /// supervisor. The registry is owned by the store lane and discovery must
    /// use the returned supervisor so it shares that ownership.
    pub fn with_store(
        &mut self,
        client: crate::integrations::clawhub::ClawHubClient,
        registry: crate::integrations::skills::SkillRegistry,
        store: crate::integrations::skills::install::SkillStore,
        parallelism: NonZeroU16,
        authority: crate::integrations::clawhub::store_adapter::RequestAuthority,
        clock: Arc<dyn Fn() -> u64 + Send + Sync>,
    ) -> Result<Arc<crate::integrations::clawhub::store_adapter::StoreSupervisor>, ApplicationError>
    {
        if self.store_supervisor.is_some() {
            return Err("store already mounted".into());
        }
        let (port, supervisor) =
            crate::integrations::clawhub::store_adapter::owned_supervised_store_port(
                client,
                registry,
                store,
                parallelism,
                authority,
                clock,
            );
        let supervisor = Arc::new(supervisor);
        self.gateway.mount_store(crate::routes::store::StoreRoutes {
            auth: self.auth.clone(),
            port,
        });
        self.store_supervisor = Some(StoreOwner(supervisor.clone()));
        Ok(supervisor)
    }

    pub fn local_addr(&self) -> std::io::Result<SocketAddr> {
        self.gateway.local_addr()
    }

    /// Mount the WebSocket hub using this application's own storage.
    ///
    /// The database-backed authority is installed here rather than taken from the
    /// caller, so a mounted hub can only admit identities that the same store the
    /// authenticated routes use still confirms. Any `user_authority` already present
    /// in `config` is replaced. A hub mounted twice fails closed.
    pub fn mount_websocket(
        &mut self,
        mut config: crate::ws::WsHubConfig,
        max_connections: std::num::NonZeroUsize,
        authority_timeout: std::time::Duration,
    ) -> Result<crate::runtime::ws_transport::WsTransport, ApplicationError> {
        if self.ws_transport.is_some() {
            return Err("websocket hub already mounted".into());
        }
        config.questions = Some(self.questions.clone());
        config.queued_chat = self.chat.as_ref().map(|owner| Arc::downgrade(&owner.0));
        config.runtime_mode_sync = Some(self.runtime_mode_sync.clone());
        config.pending_consents = self.consent.clone();
        config.session_authority = Some(Arc::new(crate::ws_user_authority::WsUserAuthority::new(
            self.auth.worker(),
            authority_timeout,
        )));
        config.user_authority = Some(Arc::new(crate::ws_user_authority::WsUserAuthority::new(
            self.auth.worker(),
            authority_timeout,
        )));
        // Always verify with the gateway's own signing secret: a hub mounted by the
        // production runtime must not depend on an embedder-supplied token table.
        config.token_verifier = Arc::new(crate::security::ws_verifier::JwtTokenVerifier::new(
            self.auth.signing_secret(),
        ));
        // Consent decisions are the composed HTTP routes' own handler (session-ownership
        // check, leased claim, audit), never one the embedder supplied. Terminal controls
        // are always the supervised, owner-scoped ones below, whatever the embedder supplied.
        config.consent = self.consent_decisions.clone();
        config.terminals = Some(Arc::new(
            crate::runtime::terminal_ws::SupervisedTerminalControl::new(self.terminals.clone()),
        ));
        let terminal_streams =
            crate::runtime::terminal_ws::TerminalStreams::new(self.terminals.clone());
        config.terminal_replay = Some(Arc::new(terminal_streams.clone()));
        config.surfaces = Some(self.terminals.registry().clone());
        config.authorizer = Some(Arc::new(
            crate::runtime::terminal_ws::ComposedWsAuthorizer::new(self.terminals.clone()),
        ));
        // Node grants run on this runtime's own database, like the HTTP node routes, so an
        // embedder cannot substitute its own permission store. The output pump below also
        // needs a runtime; retain the explicit error instead of panicking without one.
        let runtime = tokio::runtime::Handle::try_current()
            .map_err(|_| "websocket hub requires a tokio runtime")?;
        config.nodes = Some(self.nodes.clone());
        config.chat_notification_read = super::mobile_mount::mobile_push_service(&self.auth)
            .map(super::chat_completion::read_sink);
        config.session_waits = Some(self.session_waits.clone());
        config.preview_routes = Some(Arc::downgrade(&self.preview_routes));
        config.screen_shares = Some(self.screen_shares.clone());
        config.screen_control = self.screen_control.clone();
        config.messenger = Some(self.messenger_bridge.clone());
        let hub = Arc::new(crate::ws::WsHub::new(config));
        let generated_root = std::env::var_os("JAIT_RUST_WATCH_GENERATED_ROOT")
            .map(std::path::PathBuf::from)
            .filter(|root| {
                root.is_absolute() && root.components().any(|part| part.as_os_str() == ".jait")
            });
        wire_surface_lifecycle_events(
            self.terminals.registry(),
            &hub,
            super::project_watch::ProjectWatches::new(runtime, generated_root),
        );
        crate::runtime::terminal_ws::spawn_output_pump(terminal_streams, &hub);
        let transport = crate::runtime::ws_transport::WsTransport::with_origin_policy(
            hub,
            max_connections,
            self.auth.cors_origin.clone(),
        );
        if let Some(consent) = &self.consent {
            crate::runtime::consent_ws::spawn(consent.clone(), transport.hub())?;
        }
        *self
            .ws_hub
            .lock()
            .map_err(|_| "repository hub lock poisoned")? = Some(transport.hub());
        self.gateway.mount_websocket(transport.clone());
        let voice = crate::runtime::voice_assistant_ws::VoiceAssistantHost::from_lookup(
            self.auth.clone(),
            transport.hub(),
            |key| std::env::var(key).ok(),
            self.consent.clone(),
            self.providers.clone(),
        );
        self.gateway
            .mount_router(transport.voice_assistant_router(Arc::new(voice)));
        self.gateway.mount_router(
            transport.live_view_router(self.auth.clone(), self.live_view_ports.clone()),
        );
        self.gateway
            .mount_router(transport.devtools_socket_router(self.devtools.clone()));
        self.ws_transport = Some(transport.clone());
        Ok(transport)
    }

    pub async fn serve(
        self,
        shutdown: impl Future<Output = ()> + Send + 'static,
    ) -> Result<(), ApplicationError> {
        let scheduler = self.scheduler.clone();
        let scheduler_stop = self.scheduler_stop.clone();
        let terminal_dispatch = self.chat.as_ref().map(|chat| {
            crate::routes::chat::terminal_dispatch::install(
                &chat.0,
                &self.terminal_monitor,
                scheduler_stop.clone(),
            )
        });
        let question_dispatch = self.chat.as_ref().map(|chat| {
            crate::routes::chat::question_dispatch::install(
                &chat.0,
                &self.questions,
                scheduler_stop.clone(),
            )
        });
        let loop_worker = self
            .loop_wakeups
            .zip(self.chat.as_ref())
            .map(|(wakeups, chat)| {
                tokio::spawn(crate::routes::chat::loops::run_saved_loops(
                    chat.0.as_ref().clone(),
                    wakeups,
                    self.terminal_monitor.clone(),
                    scheduler_stop.clone(),
                ))
            });
        let poller = scheduler.clone();
        let stopped = scheduler_stop.clone();
        let mut scheduler_owner = SchedulerOwner {
            stopped: scheduler_stop.clone(),
            task: tokio::spawn(async move { poller.run_until_stopped(stopped, 30_000).await }),
        };
        // Serialize the initial import and subsequent refreshes. Cancellation
        // stops admission between batches, leaving the saved cursor resumable.
        let usage_worker = self.auth.worker();
        let usage_stop = crate::execution::process_runner::ProcessCancellation::default();
        let usage_cancel = usage_stop.clone();
        let mut usage_refresh = PeriodicSweepOwner {
            stopped: usage_stop.clone(),
            task: tokio::spawn(async move {
                let mut ticks = tokio::time::interval(std::time::Duration::from_secs(15 * 60));
                ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                loop {
                    tokio::select! {
                        _ = usage_cancel.wait_cancelled() => break,
                        _ = ticks.tick() => {}
                    }
                    while !usage_cancel.is_cancelled() {
                        match usage_worker
                            .run_mut(crate::services::chat_usage_history::refresh_batch)
                            .await
                        {
                            Ok(true) => tokio::task::yield_now().await,
                            Ok(false) => break,
                            Err(error) => {
                                eprintln!("Chat usage refresh failed: {error}");
                                break;
                            }
                        }
                    }
                }
            }),
        };
        let mut retention = RetentionOwner::start(self.auth.worker());
        let retention_stop = retention.stopped.clone();
        let mut disk_janitor = DiskJanitorOwner::start(self.auth.worker(), self.state_dir.clone());
        let disk_janitor_stop = disk_janitor.stopped.clone();
        let devtools_interval = std::env::var("JAIT_DEVTOOLS_CLEANUP_INTERVAL_MS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(60_000);
        let devtools_state = self.devtools.clone();
        let mut devtools_cleanup = PeriodicSweepOwner::start(devtools_interval, move || {
            let devtools_state = devtools_state.clone();
            Box::pin(async move {
                let _ = devtools_state.purge_expired_grants();
            })
        });
        let devtools_cleanup_stop = devtools_cleanup.stopped.clone();
        // emailInboxRefresh: warm each mailbox's first inbox page at startup and every
        // 10 minutes (Node EmailService.startInboxRefresh).
        let email_refresh_interval = std::env::var("JAIT_EMAIL_INBOX_REFRESH_INTERVAL_MS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(10 * 60 * 1000);
        let email = self.email.clone();
        let mut email_refresh = PeriodicSweepOwner::start_now(email_refresh_interval, move || {
            let email = email.clone();
            Box::pin(async move {
                email.refresh_inboxes().await;
            })
        });
        let email_refresh_stop = email_refresh.stopped.clone();
        // providerUpdateChecks: check installed provider CLI versions at startup and
        // periodically in the background (Node ProviderUpdateService.start).
        let provider_updates = self.provider_updates.clone();
        if let Some(updates) = &provider_updates
            && super::provider_updates::background_checks_enabled()
        {
            updates.start();
        }
        let terminal_reaper_interval = std::env::var("JAIT_TERMINAL_REAPER_INTERVAL_MS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(60_000);
        let reaper_surfaces = self.terminals.registry().clone();
        let mut terminal_reaper = PeriodicSweepOwner::start(terminal_reaper_interval, move || {
            let reaper_surfaces = reaper_surfaces.clone();
            Box::pin(async move {
                if let Ok(snapshots) = reaper_surfaces.snapshots() {
                    for snap in snapshots {
                        if matches!(snap.kind.as_str(), "terminal" | "browser")
                            && matches!(
                                snap.state,
                                crate::surfaces::contracts::SurfaceState::Stopped
                                    | crate::surfaces::contracts::SurfaceState::Error
                            )
                        {
                            let reason = if snap.kind == "browser" {
                                "browser-reaper"
                            } else {
                                "terminal-reaper"
                            };
                            let _ = reaper_surfaces
                                .stop_surface(&snap.id, Some(reason.into()))
                                .await;
                        }
                    }
                }
            })
        });
        let terminal_reaper_stop = terminal_reaper.stopped.clone();
        // Periodic background maintenance sweeps: CLI idle reaper, orchestrator worktree sweep,
        // orchestrator lease heartbeat / standby wake, and thread review sync.
        let bg_interval = std::env::var("JAIT_BG_SWEEP_INTERVAL_MS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(60_000);
        let bg_auth = self.auth.clone();
        let bg_state_dir = self.state_dir.clone();
        let bg_plan_worker = self.plan_worker.clone();
        let mut background_sweeps = PeriodicSweepOwner::start(bg_interval, move || {
            let bg_auth = bg_auth.clone();
            let bg_state_dir = bg_state_dir.clone();
            let bg_plan_worker = bg_plan_worker.clone();
            Box::pin(async move {
                // orchestratorWorktreeSweep: prune empty workflow worktree run directories.
                let wf_root = bg_state_dir.join("worktrees/workflows");
                if let Ok(mut entries) = tokio::fs::read_dir(&wf_root).await {
                    while let Ok(Some(entry)) = entries.next_entry().await {
                        if entry.file_type().await.is_ok_and(|k| k.is_dir()) {
                            let _ = tokio::fs::remove_dir(entry.path()).await;
                        }
                    }
                }
                // orchestratorLeaseHeartbeat + orchestratorStandby + cliSessionIdleReaper + threadReviewSync
                let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
                let wake_worker = bg_auth
                    .with_database(move |db| {
                        let _ = db.execute(
                            "UPDATE orchestration_runs SET updated_at = ?1 WHERE status = 'running'",
                            rusqlite::params![&now],
                        );
                        let queued: i64 = db
                            .query_row(
                                "SELECT COUNT(*) FROM orchestration_runs WHERE status = 'queued'",
                                [],
                                |r| r.get(0),
                            )
                            .unwrap_or(0);
                        Ok(queued > 0)
                    })
                    .await
                    .unwrap_or(false);
                if wake_worker && let Some(worker) = &bg_plan_worker {
                    worker.wake();
                }
            })
        });
        let background_sweeps_stop = background_sweeps.stopped.clone();
        // sandboxMaintenance: periodically sweep expired sandbox directories under `<state_dir>/sandboxes`.
        let sandbox_interval = std::env::var("JAIT_SANDBOX_MAINTENANCE_INTERVAL_MS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(10 * 60 * 1000);
        let sandbox_max_age_secs = std::env::var("JAIT_SANDBOX_MAX_AGE_SECS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(3600);
        let sandbox_state_dir = self.state_dir.clone();
        let mut sandbox_maintenance = PeriodicSweepOwner::start(sandbox_interval, move || {
            let sandbox_state_dir = sandbox_state_dir.clone();
            Box::pin(async move {
                let _ = super::boot_services::sweep_stale_sandboxes(
                    &sandbox_state_dir,
                    sandbox_max_age_secs,
                )
                .await;
            })
        });
        let sandbox_maintenance_stop = sandbox_maintenance.stopped.clone();
        // personaSelfCheck: periodic saved-agent self-check sweep (Node PersonaSelfCheck.start).
        let self_check_runner = self.persona_self_check.clone();
        let self_check_interval_ms = self_check_runner.interval().as_millis().max(1) as u64;
        let mut persona_self_check_sweep =
            PeriodicSweepOwner::start_now(self_check_interval_ms, move || {
                let runner = self_check_runner.clone();
                Box::pin(async move {
                    runner.sweep().await;
                })
            });
        let persona_self_check_stop = persona_self_check_sweep.stopped.clone();
        let reviews = self.persona_self_check.clone();
        let mut project_reviews = PeriodicSweepOwner::start(
            crate::services::persona_self_check::PROJECT_REVIEW_TICK_MS,
            move || {
                let runner = reviews.clone();
                Box::pin(async move {
                    runner.drain_reviews().await;
                })
            },
        );
        let project_reviews_stop = project_reviews.stopped.clone();
        let private_stop = crate::execution::process_runner::ProcessCancellation::default();
        let mut private_work = crate::services::agent_work::enabled().then(|| {
            let db = self.auth.worker();
            let stop = private_stop.clone();
            let sources = self.responsibility_sources.clone();
            PeriodicSweepOwner {
                stopped: stop.clone(),
                task: tokio::spawn(crate::services::agent_work::agent_responsibility_runner(
                    db, stop, sources,
                )),
            }
        });
        let private_shutdown = private_stop.clone();
        // Bootstrap external services and remove stale sandbox state.
        let recovery_state_dir = self.state_dir.clone();
        let auto_start_channels = self.channels.clone();
        let boot_plugins = self.plugins.clone();
        let boot_mcp = self.external_mcp.clone();
        let boot_stop = scheduler_stop.clone();
        let startup_review = super::utcp::start_review(
            self.state_dir.clone(),
            self.auth.clone(),
            self.utcp_review.clone(),
            scheduler_stop.clone(),
        );
        let startup_recovery = tokio::spawn(async move {
            let config_dir = recovery_state_dir.clone();
            let _ = tokio::task::spawn_blocking(move || super::utcp::inspect(&config_dir)).await;
            // channelAutoStart: start persisted channels marked enabled (Node ChannelManager.startEnabled).
            auto_start_channels.start_enabled().await;
            // pluginBootstrap: discover and sync local plugin manifests on boot (Node pluginManager.syncAndLoad).
            let _ = boot_plugins(crate::routes::plugins::PluginOperation::SyncAndLoad).await;
            // graphifyBootstrap: probe/ensure Graphify runtime on boot (Node ensureGraphifyRuntime).
            super::boot_services::ensure_graphify_runtime_on_boot(
                recovery_state_dir.clone(),
                boot_stop.clone(),
            )
            .await;
            // mcpConfiguredConnections: connect configured HTTP MCP servers on boot (Node mcpManager.connectAll).
            super::boot_services::connect_configured_mcp_servers(boot_mcp, boot_stop).await;
            // browserSandboxBootCleanup: remove empty stale sandbox directories on boot.
            let sandboxes = recovery_state_dir.join("sandboxes");
            if let Ok(mut entries) = tokio::fs::read_dir(&sandboxes).await {
                while let Ok(Some(entry)) = entries.next_entry().await {
                    if entry.file_type().await.is_ok_and(|k| k.is_dir()) {
                        let _ = tokio::fs::remove_dir(entry.path()).await;
                    }
                }
            }
        });
        #[cfg(unix)]
        let mut idle_terminal_reaper = {
            let stopped = scheduler_stop.clone();
            let local_terminals = self.local_terminals.clone();
            let registry = self.terminals.registry().clone();
            SchedulerOwner {
                stopped: stopped.clone(),
                task: tokio::spawn(async move {
                    local_terminals.run_idle_reaper(registry, stopped).await
                }),
            }
        };
        let meetings = self.meetings.clone();
        let meeting_task = self.meetings.start();
        let plan_worker = self.plan_worker.clone();
        let plan_task = self
            .plan_worker
            .map(crate::services::plan_worker::PlanWorker::start);
        let shutdown_error = Arc::new(Mutex::new(None));
        let error_slot = shutdown_error.clone();
        let chat = self.chat;
        let shutdown_chat = chat.as_ref().map(|owner| owner.0.clone());
        let team_delivery = shutdown_chat.as_ref().map(|worker| {
            let worker = worker.clone();
            let stopped = scheduler_stop.clone();
            tokio::spawn(async move { worker.run_team_deliveries(stopped).await })
        });
        let session_recovery = shutdown_chat.as_ref().map(|worker| {
            let worker = worker.clone();
            let stopped = scheduler_stop.clone();
            tokio::spawn(async move { super::execution_sessions::recover(&worker, stopped).await })
        });
        let store_close = self.store_supervisor.as_ref().map(|owner| owner.0.clone());
        let messenger_conn_task = {
            let svc = self.messenger.clone();
            let stop = scheduler_stop.clone();
            tokio::spawn(async move { svc.run_connection_loop(stop).await })
        };
        let messenger_presence_task = {
            let svc = self.messenger.clone();
            let stop = scheduler_stop.clone();
            tokio::spawn(async move { svc.run_presence_loop(stop).await })
        };
        let messenger_bridge_probe_task = {
            let svc = self.messenger.clone();
            let stop = scheduler_stop.clone();
            tokio::spawn(async move { svc.run_bridge_status_probe(stop).await })
        };
        let shutdown_messenger = self.messenger.clone();
        let shutdown_messenger_bridge = self.messenger_bridge.clone();
        let shutdown_browser_profiles = self.browser_profiles.clone();
        let shutdown_persona_self_check = self.persona_self_check.clone();
        let shutdown_channels = self.channels.clone();
        let shutdown_mcp = self.external_mcp.clone();
        let shutdown_provider_updates = provider_updates.clone();
        let shutdown_provider_login_watches = self.provider_login_watches.clone();
        let shutdown_surfaces = self.terminals.registry().clone();
        let shutdown_terminal_monitor = self.terminal_monitor.clone();
        let ws = self.ws_transport.clone();
        #[cfg(unix)]
        let preview_runtime = self.preview_runtime;
        let shutdown = async move {
            shutdown.await;
            // Mark interrupted chats before closing any resources their turns may be using.
            scheduler_stop.cancel();
            if let Some(chat) = &shutdown_chat {
                chat.close();
            }
            shutdown_provider_login_watches.stop();
            shutdown_terminal_monitor.close();
            shutdown_mcp.close();
            shutdown_surfaces.stop_all(Some("shutdown")).await;
            usage_stop.cancel();
            retention_stop.cancel();
            disk_janitor_stop.cancel();
            devtools_cleanup_stop.cancel();
            email_refresh_stop.cancel();
            terminal_reaper_stop.cancel();
            background_sweeps_stop.cancel();
            sandbox_maintenance_stop.cancel();
            persona_self_check_stop.cancel();
            project_reviews_stop.cancel();
            private_shutdown.cancel();
            shutdown_persona_self_check.close();
            shutdown_messenger.stop_all_reauth();
            shutdown_browser_profiles.shutdown().await;
            shutdown_messenger_bridge.stop();
            let _ = messenger_conn_task.await;
            let _ = messenger_presence_task.await;
            let _ = messenger_bridge_probe_task.await;
            if let Some(updates) = &shutdown_provider_updates {
                updates.stop();
            }
            shutdown_channels.shutdown().await;
            #[cfg(unix)]
            preview_runtime.shutdown().await;
            meetings.close();
            if let Some(worker) = plan_worker {
                worker.close();
            }
            // Refuse new upgrades and wait out live sockets first: their handlers issue
            // bounded reads through the chat and database workers closed below.
            if let Some(transport) = &ws {
                transport.close();
                transport.drain().await;
            }
            if let Some(supervisor) = store_close {
                supervisor.close();
            }
            if let Some(chat) = shutdown_chat
                && let Err(error) = chat.shutdown().await
            {
                *error_slot.lock().unwrap() = Some(error);
            }
        };
        let gateway = self
            .gateway
            .with_browser_cors(self.auth.cors_origin.clone());
        let result = if let Some(supervisor) = self.store_supervisor {
            gateway.serve_with_store(shutdown, &supervisor.0).await
        } else {
            gateway.serve(shutdown).await
        };
        self.provider_login_watches.stop();
        scheduler_owner.stopped.cancel();
        usage_refresh.stopped.cancel();
        retention.stopped.cancel();
        disk_janitor.stopped.cancel();
        devtools_cleanup.stopped.cancel();
        email_refresh.stopped.cancel();
        terminal_reaper.stopped.cancel();
        background_sweeps.stopped.cancel();
        sandbox_maintenance.stopped.cancel();
        persona_self_check_sweep.stopped.cancel();
        project_reviews.stopped.cancel();
        private_stop.cancel();
        if let Some(worker) = &mut private_work {
            worker.stopped.cancel();
            let _ = (&mut worker.task).await;
        }
        self.persona_self_check.close();
        if let Some(updates) = &provider_updates {
            updates.stop();
        }
        let _ = (&mut usage_refresh.task).await;
        let retention_result = (&mut retention.task).await;
        let _ = (&mut disk_janitor.task).await;
        let _ = (&mut devtools_cleanup.task).await;
        let _ = (&mut email_refresh.task).await;
        let _ = (&mut terminal_reaper.task).await;
        let _ = (&mut background_sweeps.task).await;
        let _ = (&mut sandbox_maintenance.task).await;
        let _ = (&mut persona_self_check_sweep.task).await;
        let _ = (&mut project_reviews.task).await;
        if let Some(task) = startup_review {
            let _ = task.await;
        }
        let _ = startup_recovery.await;
        if let Some(loop_worker) = loop_worker {
            let _ = loop_worker.await;
        }
        if let Some(terminal_dispatch) = terminal_dispatch {
            let _ = terminal_dispatch.await;
        }
        if let Some(question_dispatch) = question_dispatch {
            let _ = question_dispatch.await;
        }
        let scheduler_result = match (&mut scheduler_owner.task).await {
            Ok(result) => result,
            Err(_) => {
                eprintln!("Scheduler owner task failed");
                Err("Scheduler owner task failed".to_owned())
            }
        };
        #[cfg(unix)]
        let reaper_result = (&mut idle_terminal_reaper.task)
            .await
            .map_err(|error| format!("Terminal idle reaper task failed: {error}"));
        let meeting_result = meeting_task.shutdown().await;
        let plan_result = match plan_task {
            Some(task) => task.shutdown().await,
            None => Ok(()),
        };
        let terminal_monitor_result = self
            .terminal_monitor
            .shutdown(std::time::Duration::from_secs(8))
            .await;
        drop(chat);
        let team_delivery_result = match team_delivery {
            Some(task) => task.await,
            None => Ok(()),
        };
        let session_recovery_result = match session_recovery {
            Some(task) => task.await,
            None => Ok(()),
        };
        let recovered = scheduler.reconcile_interrupted_runs().await;
        let cleanup = self.auth.shutdown().await;
        result?;
        terminal_monitor_result?;
        scheduler_result?;
        retention_result.map_err(|_| "Database retention task failed".to_owned())??;
        #[cfg(unix)]
        reaper_result??;
        meeting_result
            .map_err(|_| ApplicationError::from("Meeting worker task failed".to_owned()))?;
        plan_result.map_err(|_| ApplicationError::from("Plan worker task failed".to_owned()))?;
        team_delivery_result
            .map_err(|_| ApplicationError::from("Team delivery task failed".to_owned()))?;
        session_recovery_result.map_err(|_| {
            ApplicationError::from("Execution session recovery task failed".to_owned())
        })?;
        recovered?;
        cleanup?;
        if let Some(error) = shutdown_error.lock().unwrap().take() {
            return Err(error.into());
        }
        Ok(())
    }
}

async fn application_health(
    State((auth, mut health)): State<(AuthState, HealthState)>,
) -> axum::response::Response {
    let snapshot = auth
        .with_read_database(|database| {
            let (schema_version, sessions, user_count): (i64, i64, i64) = database
                .prepare_cached(
                    "SELECT COALESCE((SELECT MAX(id) FROM _migrations), 0),
                            (SELECT count(*) FROM sessions WHERE status='active'),
                            (SELECT count(*) FROM users)",
                )?
                .query_row([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
            Ok(HealthSnapshot {
                schema_version: schema_version.max(0) as u64,
                sessions: sessions.max(0) as u64,
                user_count: user_count.max(0) as u64,
                ..HealthSnapshot::default()
            })
        })
        .await;
    match snapshot {
        Ok(snapshot) => {
            health.snapshot = snapshot;
            Json(health.response()).into_response()
        }
        // A broken or saturated storage worker must never advertise healthy readiness.
        Err(_) => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!({"healthy":false})),
        )
            .into_response(),
    }
}

#[cfg(all(test, target_os = "linux"))]
mod ownership_tests {
    use super::*;
    use std::{
        process::{Command, Stdio},
        time::{Duration, Instant},
    };

    fn fixture() -> PathBuf {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/gateway-rust/database-ownership")
            .join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("gateway.sqlite")
    }

    #[tokio::test]
    async fn websocket_mount_fails_closed_if_consent_bridge_cannot_subscribe() {
        let path = fixture();
        let mut app = Application::bind(
            GatewayConfig {
                address: "127.0.0.1:0".parse().unwrap(),
                allow_non_loopback: false,
            },
            ApplicationConfig {
                database_path: path.clone(),
                project_root: path.parent().unwrap().to_path_buf(),
                jwt_secret: "fixture-secret".into(),
                cors_origin: String::new(),
                auth_origin: None,
                auth_oidc: None,
                web_root: None,
                health: None,
            },
        )
        .await
        .unwrap();
        let consent = crate::security::consent_manager::ConsentManager::default();
        app.consent = Some(consent.clone());
        let receivers: Vec<_> = (0..128)
            .map(|_| consent.try_subscribe_pending_changes().unwrap().1)
            .collect();
        let result = app.mount_websocket(
            crate::ws::WsHubConfig::default(),
            std::num::NonZeroUsize::new(4).unwrap(),
            Duration::from_secs(1),
        );
        assert_eq!(
            result.err().unwrap().to_string(),
            "consent subscriber limit reached"
        );
        drop(receivers);
        let transport = app
            .mount_websocket(
                crate::ws::WsHubConfig::default(),
                std::num::NonZeroUsize::new(4).unwrap(),
                Duration::from_secs(1),
            )
            .unwrap();
        drop(transport);
        drop(app);
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[tokio::test]
    async fn websocket_mount_supervises_terminals_and_replaces_embedder_consent() {
        struct Controls;
        impl crate::ws::WsConsentControl for Controls {
            fn decide(&self, _: &str, _: &str, _: bool, _: Option<String>) -> Result<bool, String> {
                panic!("unsupervised consent callback must not be mounted")
            }
        }
        impl crate::ws::WsTerminalControl for Controls {
            fn write(&self, _: &str, _: &str, _: &str) -> Result<(), String> {
                panic!("unsupervised terminal callback must not be mounted")
            }
            fn resize(&self, _: &str, _: &str, _: u16, _: u16) -> Result<(), String> {
                panic!("unsupervised terminal callback must not be mounted")
            }
        }
        let path = fixture();
        let mut app = Application::bind(
            GatewayConfig {
                address: "127.0.0.1:0".parse().unwrap(),
                allow_non_loopback: false,
            },
            ApplicationConfig {
                database_path: path.clone(),
                project_root: path.parent().unwrap().to_path_buf(),
                jwt_secret: "fixture-secret".into(),
                cors_origin: String::new(),
                auth_origin: None,
                auth_oidc: None,
                web_root: None,
                health: None,
            },
        )
        .await
        .unwrap();
        let config = crate::ws::WsHubConfig {
            consent: Some(Arc::new(Controls)),
            terminals: Some(Arc::new(Controls)),
            ..Default::default()
        };
        let transport = app
            .mount_websocket(
                config,
                std::num::NonZeroUsize::new(4).unwrap(),
                Duration::from_secs(1),
            )
            .unwrap();
        // A plain application has no consent queue, so no decision control is mounted at
        // all: the embedder's panicking one is dropped rather than kept.
        assert!(transport.hub().config().consent.is_none());
        // The embedder's control is replaced: an unknown terminal is refused by the
        // supervisor before it could reach `Controls`, which panics if it is called.
        let terminals = transport
            .hub()
            .config()
            .terminals
            .clone()
            .expect("supervised terminal control is mounted");
        assert!(terminals.write("nobody", "missing", "x").is_err());
        assert!(terminals.resize("nobody", "missing", 80, 24).is_err());
        drop(transport);
        drop(app);
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();

        // With settings-backed chat the consent queue exists and socket decisions are the
        // composed routes' own: a request that is not pending is refused by them before it
        // could reach the embedder's `Controls`, which panics if it is called.
        let path = fixture();
        let root = path.parent().unwrap().canonicalize().unwrap();
        let mut app = Application::bind_with_settings_chat(
            GatewayConfig {
                address: "127.0.0.1:0".parse().unwrap(),
                allow_non_loopback: false,
            },
            ApplicationConfig {
                database_path: path,
                project_root: root.clone(),
                jwt_secret: "fixture-secret".into(),
                cors_origin: String::new(),
                auth_origin: None,
                auth_oidc: None,
                web_root: None,
                health: None,
            },
        )
        .await
        .unwrap();
        let config = crate::ws::WsHubConfig {
            consent: Some(Arc::new(Controls)),
            ..Default::default()
        };
        let transport = app
            .mount_websocket(
                config,
                std::num::NonZeroUsize::new(4).unwrap(),
                Duration::from_secs(1),
            )
            .unwrap();
        let consent = transport
            .hub()
            .config()
            .consent
            .clone()
            .expect("composed consent control is mounted");
        assert!(!consent.decide("nobody", "missing", true, None).unwrap());
        drop(transport);
        drop(app);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn application_chat_owner_closes_on_unpolled_and_cancelled_serve() {
        use crate::{
            routes::chat::PreparedChat, security::http_auth::AuthUser,
            services::sessions::SessionRecord,
        };
        struct UnusedFactory;
        impl ChatFactory for UnusedFactory {
            fn prepare(
                &self,
                _: AuthUser,
                _: SessionRecord,
                _: crate::routes::chat::TurnSelection,
            ) -> futures_util::future::BoxFuture<
                '_,
                Result<PreparedChat, crate::routes::chat::PrepareError>,
            > {
                Box::pin(async { Err(crate::routes::chat::PrepareError::Unavailable) })
            }
        }
        for poll in [false, true] {
            let path = fixture();
            let app = Application::bind_with_chat(
                GatewayConfig {
                    address: "127.0.0.1:0".parse().unwrap(),
                    allow_non_loopback: false,
                },
                ApplicationConfig {
                    database_path: path.clone(),
                    project_root: path.parent().unwrap().to_path_buf(),
                    jwt_secret: "fixture-secret".into(),
                    cors_origin: String::new(),
                    auth_origin: None,
                    auth_oidc: None,
                    web_root: None,
                    health: None,
                },
                Some(Arc::new(UnusedFactory)),
            )
            .await
            .unwrap();
            let chat = app.chat.as_ref().unwrap().0.clone();
            let runtime = SessionRuntimeAdapter {
                titles: None,
                chat: Some(chat.as_ref().clone()),
                hub: Arc::new(Mutex::new(None)),
                providers: Default::default(),
                nodes: None,
                runtime_mode_sync: None,
            };
            use crate::routes::sessions::SessionRuntime;
            assert!(!runtime.turn_active("test-session"));
            let device_change = runtime.device_change_lease("test-session").unwrap();
            assert!(runtime.device_change_lease("test-session").is_none());
            drop(device_change);
            let (lease, _) = chat.test_admit();
            assert!(runtime.device_change_lease("test-session").is_none());
            assert!(runtime.turn_active("test-session"));
            assert!(!runtime.turn_active("other-session"));
            drop(lease);
            assert!(!runtime.turn_active("test-session"));
            assert!(!chat.is_closed());
            if poll {
                let task = tokio::spawn(app.serve(std::future::pending()));
                tokio::task::yield_now().await;
                task.abort();
                let _ = task.await;
            } else {
                drop(app.serve(std::future::pending()));
            }
            assert!(chat.is_closed());
            chat.shutdown().await.unwrap();
            drop(chat);
            std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
        }
    }

    #[tokio::test]
    async fn abort_during_chat_drain_keeps_cancellation_and_allows_retry() {
        use crate::{
            routes::chat::PreparedChat, security::http_auth::AuthUser,
            services::sessions::SessionRecord,
        };
        struct UnusedFactory;
        impl ChatFactory for UnusedFactory {
            fn prepare(
                &self,
                _: AuthUser,
                _: SessionRecord,
                _: crate::routes::chat::TurnSelection,
            ) -> futures_util::future::BoxFuture<
                '_,
                Result<PreparedChat, crate::routes::chat::PrepareError>,
            > {
                Box::pin(async { Err(crate::routes::chat::PrepareError::Unavailable) })
            }
        }
        let path = fixture();
        let app = Application::bind_with_chat(
            GatewayConfig {
                address: "127.0.0.1:0".parse().unwrap(),
                allow_non_loopback: false,
            },
            ApplicationConfig {
                database_path: path.clone(),
                project_root: path.parent().unwrap().to_path_buf(),
                jwt_secret: "fixture-secret".into(),
                cors_origin: String::new(),
                auth_origin: None,
                auth_oidc: None,
                web_root: None,
                health: None,
            },
            Some(Arc::new(UnusedFactory)),
        )
        .await
        .unwrap();
        let chat = app.chat.as_ref().unwrap().0.clone();
        let (lease, cancellation) = chat.test_admit();
        let (signal, shutdown) = tokio::sync::oneshot::channel::<()>();
        let task = tokio::spawn(app.serve(async {
            let _ = shutdown.await;
        }));
        signal.send(()).unwrap();
        tokio::time::timeout(Duration::from_secs(2), async {
            while !cancellation.is_cancelled() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert!(
            !task.is_finished(),
            "active turn should hold the chat drain"
        );
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        assert!(chat.is_closed());
        drop(lease);
        tokio::time::timeout(Duration::from_secs(2), chat.shutdown())
            .await
            .unwrap()
            .unwrap();
        drop(chat);
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn application_store_auth_authority_and_shutdown() {
        use crate::{
            execution::process_runner::ProcessCancellation,
            integrations::{
                clawhub::{ClawHubClient, store_adapter::RequestAuthority},
                skills::{SkillRegistry, install::SkillStore},
            },
            routes::store::StoreContext,
            security::http_auth::{self, AuthUser},
        };
        use std::time::Duration;
        let path = fixture();
        let root = path.parent().unwrap().canonicalize().unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
        let mut app = Application::bind(
            GatewayConfig {
                address: "127.0.0.1:0".parse().unwrap(),
                allow_non_loopback: false,
            },
            ApplicationConfig {
                database_path: path,
                project_root: root.clone(),
                jwt_secret: "fixture-secret".into(),
                cors_origin: String::new(),
                auth_origin: None,
                auth_oidc: None,
                web_root: None,
                health: None,
            },
        )
        .await
        .unwrap();
        app.auth.with_database(|db| {
            db.execute_batch("INSERT INTO users(id,username,password_hash,created_at,updated_at) VALUES('user','user','fixture','old','old')")?;
            Ok(())
        }).await.unwrap();
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let observed = calls.clone();
        let authority: RequestAuthority = Arc::new(move |_, _| {
            observed.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Box::pin(async { Err("denied by host".into()) })
        });
        let supervisor = app
            .with_store(
                ClawHubClient::new(None).unwrap(),
                SkillRegistry::default(),
                SkillStore::open(root.clone()).unwrap(),
                NonZeroU16::new(1).unwrap(),
                authority,
                Arc::new(|| 0),
            )
            .unwrap();
        let address = app.local_addr().unwrap();
        let (stop, stopped) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(app.serve(async move {
            let _ = stopped.await;
        }));
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        let url = format!("http://{address}/api/store/skills");
        assert_eq!(
            client.get(&url).send().await.unwrap().status(),
            reqwest::StatusCode::UNAUTHORIZED
        );
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 0);
        let user = AuthUser {
            id: "user".into(),
            username: "user".into(),
        };
        let token = http_auth::sign_auth_token(&user, "fixture-secret").unwrap();
        let response = client.get(&url).bearer_auth(token).send().await.unwrap();
        assert_eq!(
            response.status(),
            reqwest::StatusCode::INTERNAL_SERVER_ERROR
        );
        assert_eq!(
            response.json::<serde_json::Value>().await.unwrap()["message"],
            "denied by host"
        );
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        stop.send(()).unwrap();
        tokio::time::timeout(Duration::from_secs(10), task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let context = StoreContext {
            user,
            cancellation: ProcessCancellation::default(),
        };
        let result = supervisor
            .discovery_snapshot(context, |_| Box::pin(async { Ok(()) }))
            .await;
        assert_eq!(
            result.err().map(|error| error.to_string()).as_deref(),
            Some("store is closed")
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn application_mounts_project_routes_into_production_router() {
        use crate::security::http_auth::{self, AuthUser};

        let path = fixture();
        let root = path.parent().unwrap().canonicalize().unwrap();
        let app = Application::bind(
            GatewayConfig {
                address: "127.0.0.1:0".parse().unwrap(),
                allow_non_loopback: false,
            },
            ApplicationConfig {
                database_path: path,
                project_root: root.clone(),
                jwt_secret: "fixture-secret".into(),
                cors_origin: String::new(),
                auth_origin: None,
                auth_oidc: None,
                web_root: None,
                health: None,
            },
        )
        .await
        .unwrap();
        app.auth
            .with_database(|db| {
                db.execute_batch("INSERT INTO users(id,username,password_hash,created_at,updated_at) VALUES('user','user','fixture','old','old')")?;
                Ok(())
            })
            .await
            .unwrap();
        let address = app.local_addr().unwrap();
        let (stop, stopped) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(app.serve(async move {
            let _ = stopped.await;
        }));
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        let info = format!("http://{address}/api/project/info");
        // A router that was never merged answers 404; the project router enforces
        // authority before it dispatches.
        assert_eq!(
            client.get(&info).send().await.unwrap().status(),
            reqwest::StatusCode::UNAUTHORIZED
        );
        let user = AuthUser {
            id: "user".into(),
            username: "user".into(),
        };
        let token = http_auth::sign_auth_token(&user, "fixture-secret").unwrap();
        // Authorized traffic reaches the `info` branch: no project record is open.
        let response = client.get(&info).bearer_auth(&token).send().await.unwrap();
        assert_eq!(response.status(), reqwest::StatusCode::NOT_FOUND);
        let body: serde_json::Value = response.json().await.unwrap();
        assert_eq!(body["error"], "NO_PROJECT");
        // Discovery and remote browsing require authentication independently of local browse.
        for endpoint in ["nodes", "roots?nodeId=missing", "browse?nodeId=missing"] {
            let response = client
                .get(format!("http://{address}/api/filesystem/{endpoint}"))
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), reqwest::StatusCode::UNAUTHORIZED);
        }
        // The gateway is discoverable and unavailable remote nodes never fall back to local I/O.
        let nodes = client
            .get(format!("http://{address}/api/filesystem/nodes"))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap();
        let nodes: serde_json::Value = nodes.json().await.unwrap();
        assert_eq!(nodes["nodes"][0]["id"], "gateway");
        assert_eq!(nodes["nodes"][0]["isGateway"], true);
        assert!(
            nodes["nodes"][0]["registeredAt"]
                .as_str()
                .unwrap()
                .ends_with('Z')
        );
        for endpoint in ["roots", "browse"] {
            let remote = client
                .get(format!(
                    "http://{address}/api/filesystem/{endpoint}?nodeId=missing"
                ))
                .bearer_auth(&token)
                .send()
                .await
                .unwrap();
            assert_eq!(remote.status(), reqwest::StatusCode::BAD_GATEWAY);
            let body: serde_json::Value = remote.json().await.unwrap();
            assert_eq!(body["error"], "NODE_BROWSE_FAILED");
        }
        // Exercise local filesystem browsing through the composed HTTP server.
        let browse = format!("http://{address}/api/filesystem/browse");
        assert_eq!(
            client.get(&browse).send().await.unwrap().status(),
            reqwest::StatusCode::UNAUTHORIZED
        );
        std::fs::write(root.join("visible.txt"), "fixture").unwrap();
        std::fs::write(root.join(".hidden.txt"), "fixture").unwrap();
        let mut browse_url = url::Url::parse(&browse).unwrap();
        browse_url
            .query_pairs_mut()
            .append_pair("path", root.to_str().unwrap());
        let response = client
            .get(browse_url)
            .bearer_auth(&token)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), reqwest::StatusCode::OK);
        let body: serde_json::Value = response.json().await.unwrap();
        let entries = body["entries"].as_array().unwrap();
        assert!(entries.iter().any(|entry| entry["name"] == "visible.txt"));
        assert!(!entries.iter().any(|entry| entry["name"] == ".hidden.txt"));
        // Unmapped subpaths still reach the project dispatcher rather than a bare 404,
        // so the merge covers the whole surface instead of one hand-picked path.
        let unknown = format!("http://{address}/api/project/surface-not-registered");
        // An unmerged router answers 404 without consulting authority at all.
        assert_eq!(
            client.get(&unknown).send().await.unwrap().status(),
            reqwest::StatusCode::UNAUTHORIZED
        );
        // Axum's own "no such route" reply carries no body; this envelope proves the
        // native dispatcher ran for a path it does not implement.
        let response = client
            .get(&unknown)
            .bearer_auth(&token)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), reqwest::StatusCode::NOT_FOUND);
        let body: serde_json::Value = response.json().await.unwrap();
        assert_eq!(body["error"], "NOT_FOUND");
        assert_eq!(body["message"], "Not found");
        stop.send(()).unwrap();
        tokio::time::timeout(Duration::from_secs(10), task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }

    /// One representative path per merged router. An unmerged path is answered by
    /// axum's own fallback: a 404 with an empty body. Every mounted router instead
    /// answers (usually 401 before authority is established) or returns its own envelope.
    #[tokio::test]
    async fn every_mounted_router_is_reachable_through_production_router() {
        // Consent routes mount only with chat settings and the store only through
        // `mount_store`, so both are conditional and covered by their own tests.
        const ROUTES: &[&str] = &[
            "/api/agent-control",
            "/api/assistants/profiles",
            "/api/auth/me",
            "/api/browser/screenshot",
            "/api/calendar/accounts",
            "/api/channels",
            "/api/code-graph",
            "/api/email/accounts",
            "/api/environment/snapshot",
            "/api/filesystem/browse",
            "/api/github-apps",
            "/api/jobs",
            "/api/maintenance/runs",
            "/api/mobile-update/check",
            "/api/mobile/consent/pending",
            "/api/network/devices",
            "/api/persona-agents",
            "/api/plugins",
            "/api/project/backup",
            "/api/projects",
            "/api/provider-accounts",
            "/api/reminders",
            "/api/repos",
            "/api/screen-share/devices",
            "/api/secrets",
            "/api/security/assessments",
            "/api/security/engines",
            "/api/sessions",
            "/api/sessions/streaming",
            "/api/skills",
            "/api/surfaces",
            "/api/team-rooms",
            "/api/tools",
            "/api/trust/levels",
            "/api/user-questions/requests",
        ];
        let path = fixture();
        let root = path.parent().unwrap().canonicalize().unwrap();
        let app = Application::bind(
            GatewayConfig {
                address: "127.0.0.1:0".parse().unwrap(),
                allow_non_loopback: false,
            },
            ApplicationConfig {
                database_path: path,
                project_root: root.clone(),
                jwt_secret: "fixture-secret".into(),
                cors_origin: String::new(),
                auth_origin: None,
                auth_oidc: None,
                web_root: None,
                health: None,
            },
        )
        .await
        .unwrap();
        let address = app.local_addr().unwrap();
        let (stop, stopped) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(app.serve(async move {
            let _ = stopped.await;
        }));
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        let mut unmounted = Vec::new();
        for route in ROUTES {
            let response = client
                .get(format!("http://{address}{route}"))
                .send()
                .await
                .unwrap();
            let status = response.status();
            let body = response.bytes().await.unwrap();
            if status == reqwest::StatusCode::NOT_FOUND && body.is_empty() {
                unmounted.push(*route);
            }
        }
        assert!(
            unmounted.is_empty(),
            "routes answered by the bare fallback (router not merged): {unmounted:?}"
        );
        stop.send(()).unwrap();
        tokio::time::timeout(Duration::from_secs(10), task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Consent routes mount only with settings-backed chat; they must be present
    /// there and must still fail closed without authority.
    #[tokio::test]
    async fn settings_chat_application_mounts_consent_routes_fail_closed() {
        let path = fixture();
        let root = path.parent().unwrap().canonicalize().unwrap();
        let app = Application::bind_with_settings_chat(
            GatewayConfig {
                address: "127.0.0.1:0".parse().unwrap(),
                allow_non_loopback: false,
            },
            ApplicationConfig {
                database_path: path,
                project_root: root.clone(),
                jwt_secret: "fixture-secret".into(),
                cors_origin: String::new(),
                auth_origin: None,
                auth_oidc: None,
                web_root: None,
                health: None,
            },
        )
        .await
        .unwrap();
        let address = app.local_addr().unwrap();
        let (stop, stopped) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(app.serve(async move {
            let _ = stopped.await;
        }));
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        let response = client
            .get(format!("http://{address}/api/consent/count"))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), reqwest::StatusCode::UNAUTHORIZED);
        stop.send(()).unwrap();
        tokio::time::timeout(Duration::from_secs(10), task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Black-box WS through the composed binary: handshake, fail-closed control
    /// before authentication, JWT authentication and an owned-session subscribe.
    #[tokio::test]
    async fn application_websocket_authenticates_and_subscribes_owned_session() {
        use crate::ws::{OpCode, read_frame, write_client_frame};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        async fn next(stream: &mut tokio::net::TcpStream) -> serde_json::Value {
            let frame = tokio::time::timeout(Duration::from_secs(5), read_frame(stream, 1 << 20))
                .await
                .unwrap()
                .unwrap()
                .unwrap();
            serde_json::from_slice(&frame.payload).unwrap()
        }
        async fn send(stream: &mut tokio::net::TcpStream, text: &str) {
            write_client_frame(stream, OpCode::Text, text.as_bytes(), [1, 2, 3, 4])
                .await
                .unwrap();
        }

        let path = fixture();
        let root = path.parent().unwrap().canonicalize().unwrap();
        let mut app = Application::bind(
            GatewayConfig {
                address: "127.0.0.1:0".parse().unwrap(),
                allow_non_loopback: false,
            },
            ApplicationConfig {
                database_path: path,
                project_root: root.clone(),
                jwt_secret: "fixture-secret".into(),
                cors_origin: String::new(),
                auth_origin: None,
                auth_oidc: None,
                web_root: None,
                health: None,
            },
        )
        .await
        .unwrap();
        app.mount_websocket(
            crate::ws::WsHubConfig::default(),
            std::num::NonZeroUsize::new(4).unwrap(),
            Duration::from_secs(2),
        )
        .unwrap();
        let address = app.local_addr().unwrap();
        let (stop, stopped) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(app.serve(async move {
            let _ = stopped.await;
        }));
        // Registration performs password hashing, which can take longer under suite load.
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .unwrap();
        let base = format!("http://{address}");
        let registration: serde_json::Value = client
            .post(format!("{base}/api/auth/register"))
            .json(&serde_json::json!({"username":"ws-user","password":"fixture password"}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let token = registration["access_token"].as_str().unwrap().to_owned();
        let session: serde_json::Value = client
            .post(format!("{base}/api/sessions"))
            .bearer_auth(&token)
            .json(&serde_json::json!({"name":"ws session"}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let session_id = session["id"].as_str().unwrap().to_owned();

        let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
        stream
            .write_all(b"GET /ws HTTP/1.1\r\nHost: localhost\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n")
            .await
            .unwrap();
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            head.push(
                tokio::time::timeout(Duration::from_secs(5), stream.read_u8())
                    .await
                    .unwrap()
                    .unwrap(),
            );
        }
        assert!(String::from_utf8(head).unwrap().starts_with("HTTP/1.1 101"));
        assert_eq!(next(&mut stream).await["type"], "session.created");

        send(
            &mut stream,
            &format!(r#"{{"type":"subscribe","sessionId":"{session_id}"}}"#),
        )
        .await;
        let denied = next(&mut stream).await;
        assert_eq!(denied["type"], "error");
        assert_eq!(denied["payload"]["code"], "UNAUTHORIZED");

        send(
            &mut stream,
            &serde_json::json!({"type":"authenticate","token":token}).to_string(),
        )
        .await;
        let admitted = next(&mut stream).await;
        assert_eq!(admitted["type"], "session.created");
        assert_eq!(admitted["payload"]["authenticated"], true);

        send(
            &mut stream,
            &format!(r#"{{"type":"subscribe","sessionId":"{session_id}"}}"#),
        )
        .await;
        let subscribed = next(&mut stream).await;
        assert_eq!(subscribed["type"], "session.created");
        assert_eq!(subscribed["payload"]["subscribed"], true);

        drop(stream);
        stop.send(()).unwrap();
        tokio::time::timeout(Duration::from_secs(10), task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Consent queue transitions reach only the owning, authenticated, subscribed
    /// socket through the composed settings-chat application.
    #[tokio::test]
    async fn application_websocket_delivers_consent_transitions_to_owner() {
        use crate::{
            security::{
                consent_manager::{ConsentRequestPolicy, RequestConsent},
                contracts::Risk,
                tool_permissions::{ConsentLevel, PolicySource},
            },
            ws::{OpCode, read_frame, write_client_frame},
        };
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        async fn next(stream: &mut tokio::net::TcpStream) -> serde_json::Value {
            let frame = tokio::time::timeout(Duration::from_secs(5), read_frame(stream, 1 << 20))
                .await
                .unwrap()
                .unwrap()
                .unwrap();
            serde_json::from_slice(&frame.payload).unwrap()
        }
        // The consent queue publishes independently of the attention and wait bridge.
        async fn next_transition<const N: usize>(
            stream: &mut tokio::net::TcpStream,
            expected: [&str; N],
        ) -> [serde_json::Value; N] {
            let mut frames = Vec::with_capacity(N);
            for _ in 0..N {
                frames.push(next(stream).await);
            }
            frames.sort_by_key(|frame| expected.iter().position(|kind| frame["type"] == *kind));
            let frames: [serde_json::Value; N] = frames.try_into().unwrap();
            assert_eq!(
                frames.each_ref().map(|frame| frame["type"].as_str()),
                expected.map(Some)
            );
            frames
        }

        async fn send(stream: &mut tokio::net::TcpStream, text: &str) {
            write_client_frame(stream, OpCode::Text, text.as_bytes(), [1, 2, 3, 4])
                .await
                .unwrap();
        }

        let path = fixture();
        let root = path.parent().unwrap().canonicalize().unwrap();
        let mut app = Application::bind_with_settings_chat(
            GatewayConfig {
                address: "127.0.0.1:0".parse().unwrap(),
                allow_non_loopback: false,
            },
            ApplicationConfig {
                database_path: path,
                project_root: root.clone(),
                jwt_secret: "fixture-secret".into(),
                cors_origin: String::new(),
                auth_origin: None,
                auth_oidc: None,
                web_root: None,
                health: None,
            },
        )
        .await
        .unwrap();
        let consent = app.consent.clone().expect("settings chat mounts consent");
        app.mount_websocket(
            crate::ws::WsHubConfig::default(),
            std::num::NonZeroUsize::new(4).unwrap(),
            Duration::from_secs(2),
        )
        .unwrap();
        let address = app.local_addr().unwrap();
        let (stop, stopped) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(app.serve(async move {
            let _ = stopped.await;
        }));
        // Registration performs password hashing, which can take longer under suite load.
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .unwrap();
        let base = format!("http://{address}");
        let registration: serde_json::Value = client
            .post(format!("{base}/api/auth/register"))
            .json(&serde_json::json!({"username":"consent-user","password":"fixture password"}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let token = registration["access_token"].as_str().unwrap().to_owned();
        let session: serde_json::Value = client
            .post(format!("{base}/api/sessions"))
            .bearer_auth(&token)
            .json(&serde_json::json!({"name":"consent session"}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let session_id = session["id"].as_str().unwrap().to_owned();

        let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
        stream
            .write_all(b"GET /ws HTTP/1.1\r\nHost: localhost\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n")
            .await
            .unwrap();
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            head.push(
                tokio::time::timeout(Duration::from_secs(5), stream.read_u8())
                    .await
                    .unwrap()
                    .unwrap(),
            );
        }
        assert_eq!(next(&mut stream).await["type"], "session.created");
        send(
            &mut stream,
            &serde_json::json!({"type":"authenticate","token":token}).to_string(),
        )
        .await;
        assert_eq!(next(&mut stream).await["payload"]["authenticated"], true);
        send(
            &mut stream,
            &format!(r#"{{"type":"subscribe","sessionId":"{session_id}"}}"#),
        )
        .await;
        assert_eq!(next(&mut stream).await["payload"]["subscribed"], true);
        let ui_state = next(&mut stream).await;
        assert_eq!(ui_state["type"], "ui.full-state");
        assert_eq!(ui_state["sessionId"], session_id);

        let handle = consent
            .request_consent(RequestConsent {
                action_id: "action".into(),
                tool_name: "terminal.run".into(),
                summary: "run a command".into(),
                preview: serde_json::Map::new(),
                risk: Risk::High,
                policy: ConsentRequestPolicy {
                    consent_level: ConsentLevel::Always,
                    description: "test".into(),
                    known_tool: true,
                    source: PolicySource::Profile,
                },
                session_id: session_id.clone(),
                timeout_ms: None,
            })
            .unwrap();
        let [required, raised, wait] = next_transition(
            &mut stream,
            [
                "consent.required",
                "attention.raised",
                "session-wait.updated",
            ],
        )
        .await;
        let request_id = required["payload"]["id"].as_str().unwrap().to_owned();
        assert_eq!(required["payload"]["toolName"], "terminal.run");
        assert_eq!(raised["payload"]["requestId"], request_id);
        assert_eq!(raised["sessionId"], session_id);
        assert_eq!(wait["sessionId"], session_id);
        assert_eq!(
            wait["payload"],
            serde_json::json!({"sessionId": session_id, "waits": [{
                "key": format!("consent:{request_id}"), "kind": "consent", "sessionId": session_id,
                "label": "Waiting for approval", "detail": "terminal.run", "blocking": true,
            }]}),
        );
        send(
            &mut stream,
            r#"{"type":"resource.subscribe","payload":{"resource":"root:/pending-consents"}}"#,
        )
        .await;
        let snapshot = next(&mut stream).await;
        assert_eq!(snapshot["type"], "consent.pending-snapshot");
        assert_eq!(snapshot["payload"]["requests"][0]["id"], request_id);
        assert_eq!(
            snapshot["payload"]["requests"][0]["toolName"],
            "terminal.run"
        );

        assert!(consent.approve(&request_id, None, None).unwrap());
        let [_, receipt, cleared, wait] = next_transition(
            &mut stream,
            [
                "consent.resolved",
                "notification.cleared",
                "attention.cleared",
                "session-wait.updated",
            ],
        )
        .await;
        assert_eq!(receipt["payload"]["id"], format!("consent:{request_id}"));
        assert_eq!(receipt["payload"]["read"], true);
        assert_eq!(cleared["payload"]["requestId"], request_id);
        assert_eq!(cleared["payload"]["reason"], "answered");
        assert_eq!(wait["sessionId"], session_id);
        assert_eq!(
            wait["payload"],
            serde_json::json!({"sessionId": session_id, "waits": []})
        );
        send(
            &mut stream,
            r#"{"type":"resource.subscribe","payload":{"resource":"root:/pending-consents"}}"#,
        )
        .await;
        let snapshot = next(&mut stream).await;
        assert_eq!(snapshot["type"], "consent.pending-snapshot");
        assert_eq!(snapshot["payload"]["requests"].as_array().unwrap().len(), 0);
        drop(handle);

        drop(stream);
        stop.send(()).unwrap();
        tokio::time::timeout(Duration::from_secs(10), task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn application_serves_owned_project_search_through_production_router() {
        use crate::{
            security::http_auth::{self, AuthUser},
            services::projects::{CreateProject, ProjectService},
        };

        let path = fixture();
        let root = path.parent().unwrap().canonicalize().unwrap();
        let project_dir = root.join("searchable");
        std::fs::create_dir_all(&project_dir).unwrap();
        std::fs::write(
            project_dir.join("needle-file.txt"),
            "hay\nfind the needle here\n",
        )
        .unwrap();
        std::fs::write(project_dir.join("other.txt"), "nothing relevant\n").unwrap();
        let app = Application::bind(
            GatewayConfig {
                address: "127.0.0.1:0".parse().unwrap(),
                allow_non_loopback: false,
            },
            ApplicationConfig {
                database_path: path,
                project_root: root.clone(),
                jwt_secret: "fixture-secret".into(),
                cors_origin: String::new(),
                auth_origin: None,
                auth_oidc: None,
                web_root: None,
                health: None,
            },
        )
        .await
        .unwrap();
        let dir = project_dir.to_string_lossy().into_owned();
        app.auth
            .with_database(move |db| {
                db.execute_batch("INSERT INTO users(id,username,password_hash,created_at,updated_at) VALUES('owner','owner','fixture','old','old'),('other','other','fixture','old','old')")?;
                ProjectService::new(db)
                    .create(CreateProject {
                        user_id: Some("owner".into()),
                        root_path: Some(dir),
                        ..Default::default()
                    })
                    .unwrap();
                Ok(())
            })
            .await
            .unwrap();
        let address = app.local_addr().unwrap();
        let (stop, stopped) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(app.serve(async move {
            let _ = stopped.await;
        }));
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        let token = |id: &str| {
            http_auth::sign_auth_token(
                &AuthUser {
                    id: id.into(),
                    username: id.into(),
                },
                "fixture-secret",
            )
            .unwrap()
        };
        let search = |query: &str| format!("http://{address}/api/project/search?{query}");

        assert_eq!(
            client
                .get(search("query=needle"))
                .send()
                .await
                .unwrap()
                .status(),
            reqwest::StatusCode::UNAUTHORIZED
        );

        let files: serde_json::Value = client
            .get(search("query=needle&mode=files"))
            .bearer_auth(token("owner"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(files["files"][0]["path"], "needle-file.txt");

        let content: serde_json::Value = client
            .get(search("query=needle&mode=content"))
            .bearer_auth(token("owner"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(content["matches"][0]["file"], "needle-file.txt");
        assert_eq!(content["matches"][0]["line"], 2);

        // A user who owns no project must not reach another user's root.
        let foreign = client
            .get(search("query=needle&mode=files"))
            .bearer_auth(token("other"))
            .send()
            .await
            .unwrap();
        assert_eq!(foreign.status(), reqwest::StatusCode::NOT_FOUND);

        // An unregistered surface must fail closed, not fall back to the project root.
        let surface = client
            .get(search("query=needle&surfaceId=anything"))
            .bearer_auth(token("owner"))
            .send()
            .await
            .unwrap();
        assert_eq!(surface.status(), reqwest::StatusCode::NOT_FOUND);

        stop.send(()).unwrap();
        tokio::time::timeout(Duration::from_secs(10), task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn application_store_rejects_duplicate_mount() {
        use crate::integrations::{
            clawhub::{ClawHubClient, store_adapter::RequestAuthority},
            skills::{SkillRegistry, install::SkillStore},
        };
        let path = fixture();
        let root = path.parent().unwrap().canonicalize().unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
        let mut app = Application::bind(
            GatewayConfig {
                address: "127.0.0.1:0".parse().unwrap(),
                allow_non_loopback: false,
            },
            ApplicationConfig {
                database_path: path,
                project_root: root.clone(),
                jwt_secret: "fixture-secret".into(),
                cors_origin: String::new(),
                auth_origin: None,
                auth_oidc: None,
                web_root: None,
                health: None,
            },
        )
        .await
        .unwrap();
        let authority: RequestAuthority = Arc::new(|_, _| Box::pin(async { Err("denied".into()) }));
        let supervisor = app
            .with_store(
                ClawHubClient::new(None).unwrap(),
                SkillRegistry::default(),
                SkillStore::open(root.clone()).unwrap(),
                NonZeroU16::new(1).unwrap(),
                authority.clone(),
                Arc::new(|| 0),
            )
            .unwrap();
        let result = app.with_store(
            ClawHubClient::new(None).unwrap(),
            SkillRegistry::default(),
            SkillStore::open(root.clone()).unwrap(),
            NonZeroU16::new(1).unwrap(),
            authority,
            Arc::new(|| 0),
        );
        assert!(matches!(result, Err(error) if error.to_string() == "store already mounted"));
        assert!(app.local_addr().is_ok());
        app.serve(async {}).await.unwrap();
        supervisor.shutdown().await;
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn unpolled_application_store_future_closes_admission() {
        use crate::integrations::{
            clawhub::{ClawHubClient, store_adapter::RequestAuthority},
            skills::{SkillRegistry, install::SkillStore},
        };
        use crate::{
            execution::process_runner::ProcessCancellation, routes::store::StoreContext,
            security::http_auth::AuthUser,
        };
        use std::os::unix::fs::PermissionsExt;
        let path = fixture();
        let root = path.parent().unwrap().canonicalize().unwrap();
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
        let mut app = Application::bind(
            GatewayConfig {
                address: "127.0.0.1:0".parse().unwrap(),
                allow_non_loopback: false,
            },
            ApplicationConfig {
                database_path: path,
                project_root: root.clone(),
                jwt_secret: "fixture-secret".into(),
                cors_origin: String::new(),
                auth_origin: None,
                auth_oidc: None,
                web_root: None,
                health: None,
            },
        )
        .await
        .unwrap();
        let authority: RequestAuthority = Arc::new(|_, _| Box::pin(async { Err("denied".into()) }));
        let supervisor = app
            .with_store(
                ClawHubClient::new(None).unwrap(),
                SkillRegistry::default(),
                SkillStore::open(root.clone()).unwrap(),
                NonZeroU16::new(1).unwrap(),
                authority,
                Arc::new(|| 0),
            )
            .unwrap();
        drop(app.serve(std::future::pending()));
        let context = StoreContext {
            user: AuthUser {
                id: "user".into(),
                username: "user".into(),
            },
            cancellation: ProcessCancellation::default(),
        };
        let result = supervisor
            .discovery_snapshot(context, |_| Box::pin(async { Ok(()) }))
            .await;
        assert_eq!(
            result.err().map(|error| error.to_string()).as_deref(),
            Some("store is closed")
        );
        supervisor.shutdown().await;
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn cancelled_application_keeps_database_lock_until_job_finishes() {
        let path = fixture();
        let app = Application::bind(
            GatewayConfig {
                address: "127.0.0.1:0".parse().unwrap(),
                allow_non_loopback: false,
            },
            ApplicationConfig {
                database_path: path.clone(),
                project_root: path.parent().unwrap().to_path_buf(),
                jwt_secret: "fixture-secret".into(),
                cors_origin: String::new(),
                auth_origin: None,
                auth_oidc: None,
                web_root: None,
                health: None,
            },
        )
        .await
        .unwrap();
        let retained_worker = app.auth.worker();
        let auth = app.auth.clone();
        let (started, ready) = tokio::sync::oneshot::channel();
        let (release, wait) = std::sync::mpsc::channel::<()>();
        let job = tokio::spawn(async move {
            auth.with_database(move |_| {
                let _ = started.send(());
                let _ = wait.recv_timeout(Duration::from_secs(15));
                Ok(())
            })
            .await
        });
        ready.await.unwrap();
        let server = tokio::spawn(app.serve(std::future::pending()));
        tokio::task::yield_now().await;
        server.abort();
        let stopped = tokio::time::timeout(Duration::from_secs(5), server)
            .await
            .expect("serve could not be aborted while the database worker was busy");
        assert!(stopped.unwrap_err().is_cancelled());
        assert!(acquire_database_owner(&path).is_err());
        release.send(()).unwrap();
        let _ = job.await;
        assert!(matches!(
            retained_worker.run(|_| Ok(())).await,
            Err(db::worker::DatabaseError::Closed)
        ));
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let Ok(owner) = acquire_database_owner(&path) {
                    drop(owner);
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("database lock was not released after the worker drained");
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[tokio::test]
    async fn application_does_not_recover_runs_under_a_live_node_lease() {
        let path = fixture();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            path.with_file_name("orchestration.lease.json"),
            serde_json::json!({"pid": std::process::id(), "token": "fixture-node-lease"})
                .to_string(),
        )
        .unwrap();
        let result = Application::bind(
            GatewayConfig {
                address: "127.0.0.1:0".parse().unwrap(),
                allow_non_loopback: false,
            },
            ApplicationConfig {
                database_path: path.clone(),
                project_root: path.parent().unwrap().into(),
                jwt_secret: "fixture-secret".into(),
                cors_origin: String::new(),
                auth_origin: None,
                auth_oidc: None,
                web_root: None,
                health: None,
            },
        )
        .await;
        assert_eq!(
            result.err().unwrap().to_string(),
            "The Node plan orchestration lease belongs to a live process"
        );
        assert_eq!(std::fs::metadata(&path).unwrap().len(), 0);
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    // Invoked in a separate test process by the parent test.
    #[test]
    fn ownership_child() {
        let Some(path) = std::env::var_os("JAIT_TEST_OWNERSHIP_CHILD") else {
            return;
        };
        let path = PathBuf::from(path);
        let _owner = acquire_database_owner(&path).unwrap();
        std::fs::write(path.with_extension("ready"), b"ready").unwrap();
        std::thread::sleep(Duration::from_secs(15));
    }

    #[tokio::test]
    async fn second_application_cannot_reconcile_a_live_turn() {
        use crate::runtime::{
            chat_store::SqliteTurnStore,
            chat_turn::{TurnEvent, TurnPersistence},
        };
        let path = fixture();
        let config = || ApplicationConfig {
            database_path: path.clone(),
            project_root: path.parent().unwrap().to_path_buf(),
            jwt_secret: "fixture-secret".into(),
            cors_origin: String::new(),
            auth_origin: None,
            auth_oidc: None,
            web_root: None,
            health: None,
        };
        let listener = GatewayConfig {
            address: "127.0.0.1:0".parse().unwrap(),
            allow_non_loopback: false,
        };
        let first = Application::bind(listener.clone(), config()).await.unwrap();
        first.auth.with_database(|db| {
            db.execute("INSERT INTO sessions(id,user_id,created_at,last_active_at,status) VALUES('session','owner','2026-10-21T00:00:00Z','2026-10-21T00:00:00Z','active')", [])?;
            Ok(())
        }).await.unwrap();
        let turn = SqliteTurnStore::new(first.auth.clone(), "owner".into(), "session".into())
            .unwrap()
            .with_turn();
        turn.append(TurnEvent::User {
            content: "live".into(),
        })
        .await
        .unwrap();
        let conflict = Application::bind(listener.clone(), config())
            .await
            .err()
            .expect("a second application must not open the live database");
        assert_eq!(
            conflict.to_string(),
            "Gateway database is already owned or cannot be locked"
        );
        let state: String = first
            .auth
            .with_database(|db| {
                Ok(db.query_row("SELECT state FROM rust_chat_turns", [], |row| row.get(0))?)
            })
            .await
            .unwrap();
        assert_eq!(state, "started");
        drop(turn);
        first.auth.shutdown().await.unwrap();
        drop(first);
        // Parallel tests can fork while the lock descriptor is open. An inherited
        // descriptor can retain the lock briefly, until the child execs.
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if acquire_database_owner(&path).is_ok() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("database lock was not released after shutdown");
        let restarted = Application::bind(listener, config()).await.unwrap();
        let state: String = restarted
            .auth
            .with_database(|db| {
                Ok(db.query_row("SELECT state FROM rust_chat_turns", [], |row| row.get(0))?)
            })
            .await
            .unwrap();
        assert_eq!(state, "interrupted");
        restarted.auth.shutdown().await.unwrap();
    }

    #[test]
    fn last_database_owner_unlocks_even_with_an_inherited_descriptor() {
        let path = fixture();
        let owner = acquire_database_owner(&path).unwrap();
        let worker_owner = Arc::clone(&owner);
        let inherited_descriptor = owner.0.try_clone().unwrap();

        drop(owner);
        assert!(acquire_database_owner(&path).is_err());
        drop(worker_owner);
        assert!(acquire_database_owner(&path).is_ok());

        drop(inherited_descriptor);
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn separate_process_excludes_startup_and_crash_releases_lock() {
        let path = fixture();
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "runtime::application::ownership_tests::ownership_child",
            ])
            .env("JAIT_TEST_OWNERSHIP_CHILD", &path)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !path.with_extension("ready").exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        let ready = path.with_extension("ready").exists();
        let competing = if ready {
            Some(acquire_database_owner(&path))
        } else {
            None
        };
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(ready, "child did not acquire the database lock");
        assert!(competing.unwrap().is_err());
        let owner = acquire_database_owner(&path).unwrap();
        assert!(acquire_database_owner(&path).is_err());
        drop(owner);
        assert!(acquire_database_owner(&path).is_ok());
    }
}

/// Reports whether the realtime voice assistant has an OpenAI key to an authenticated user.
async fn voice_assistant_status(
    State(auth): State<AuthState>,
    headers: axum::http::HeaderMap,
) -> axum::response::Response {
    if let Err(response) = crate::routes::auth::require_user(&auth, &headers).await {
        return *response;
    }
    // The same configuration `/ws/voice-assistant` relays with.
    let config = crate::app_config::load_with(|name| std::env::var(name).ok());
    Json(serde_json::json!({
        "available": !config.openai_api_key.is_empty(),
        "model": config.realtime_model,
        "voice": config.realtime_voice,
    }))
    .into_response()
}

/// Sessions generating a reply right now. The native gateway runs no agent turns yet, so the
/// authenticated answer is always empty rather than a guess.
async fn sessions_streaming(
    State(auth): State<AuthState>,
    headers: axum::http::HeaderMap,
) -> axum::response::Response {
    if !auth.origin_allowed(&headers) {
        return (
            axum::http::StatusCode::FORBIDDEN,
            Json(serde_json::json!({"error": "ORIGIN_FORBIDDEN"})),
        )
            .into_response();
    }
    if auth.resolve_user(&headers).is_none() {
        return crate::routes::auth::denied();
    }
    Json(serde_json::json!({"sessionIds": []})).into_response()
}
