use jait_gateway::runtime::{
    application::{Application, ApplicationConfig, ApplicationError},
    chat_config::ChatConfiguration,
    primary_link::PrimaryLink,
};
use jait_gateway::ws::WsHubConfig;
use jait_gateway::{Gateway, config::GatewayConfig, health::HealthState};
use std::num::NonZeroUsize;
use std::process::ExitCode;
use std::time::Duration;

#[cfg(target_os = "linux")]
mod desktop_host;

/// Concurrent websocket upgrades the hub serves before refusing new ones.
const WS_MAX_CONNECTIONS: usize = 512;
/// Deadline for the per-attempt database user check; expiry denies.
const WS_AUTHORITY_TIMEOUT: Duration = Duration::from_secs(2);

#[tokio::main]
async fn main() -> ExitCode {
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            // Config errors contain key names, never supplied values or credentials.
            eprintln!(
                "{}",
                serde_json::json!({"event":"gateway.error", "error":error.to_string()})
            );
            ExitCode::FAILURE
        }
    }
}
/// Request-bound skill store authority: binds every registry read and skill disk
/// mutation to the authenticated caller's requested operation, the configured
/// ClawHub registry origin, the gateway's private skills directory, and live
/// request cancellation.
struct AuthenticatedStoreAuthority {
    registry_base: String,
    skills_root: std::path::PathBuf,
    operation: jait_gateway::routes::store::StoreOperation,
    cancellation: jait_gateway::execution::process_runner::ProcessCancellation,
}

impl jait_gateway::integrations::skills::install::SkillAuthority for AuthenticatedStoreAuthority {
    fn authorize(
        &self,
        effect: jait_gateway::integrations::skills::install::SkillEffect<'_>,
    ) -> jait_gateway::integrations::skills::SkillResult<()> {
        use jait_gateway::integrations::skills::install::SkillEffect;
        use jait_gateway::routes::store::StoreOperation;
        if self.cancellation.is_cancelled() {
            return Err("store request cancelled".into());
        }
        match effect {
            SkillEffect::RegistryRead { url, download } => {
                let raw = url.as_str();
                let allowed_origin = raw == self.registry_base
                    || raw
                        .strip_prefix(&self.registry_base)
                        .is_some_and(|rest| rest.starts_with('/') || rest.starts_with('?'));
                if !allowed_origin {
                    return Err("ClawHub request URL escapes configured registry".into());
                }
                if download && !matches!(self.operation, StoreOperation::Install { .. }) {
                    return Err("Skill download is only permitted during install".into());
                }
                Ok(())
            }
            SkillEffect::Install { root, slug, .. } => match &self.operation {
                StoreOperation::Install { slug: expected, .. }
                    if expected == slug && root == self.skills_root =>
                {
                    Ok(())
                }
                _ => Err("Install effect does not match authorized store operation".into()),
            },
            SkillEffect::Uninstall { root, slug } => match &self.operation {
                StoreOperation::Uninstall(expected)
                    if expected == slug && root == self.skills_root =>
                {
                    Ok(())
                }
                _ => Err("Uninstall effect does not match authorized store operation".into()),
            },
            SkillEffect::Write { .. } | SkillEffect::InstallTool { .. } => {
                Err("Effect is not permitted through the store authority".into())
            }
        }
    }

    fn authorize_resource(
        &self,
        resource: jait_gateway::integrations::skills::install::SkillEffectResource<'_>,
    ) -> jait_gateway::integrations::skills::SkillResult<()> {
        use jait_gateway::integrations::skills::install::SkillEffectResource;
        use jait_gateway::routes::store::StoreOperation;
        if self.cancellation.is_cancelled() {
            return Err("store request cancelled".into());
        }
        match resource {
            SkillEffectResource::Install {
                root,
                slug,
                registry,
                ..
            } => match &self.operation {
                StoreOperation::Install { slug: expected, .. }
                    if expected == slug
                        && root == self.skills_root
                        && registry == self.registry_base =>
                {
                    Ok(())
                }
                _ => Err("Install resource does not match authorized store operation".into()),
            },
            SkillEffectResource::Write { .. } | SkillEffectResource::InstallTool { .. } => {
                Err("Resource effect is not permitted through the store authority".into())
            }
        }
    }
}

/// Serve `/api/store/*` on the user's private skills root (`$JAIT_STATE_DIR/skills`
/// or `$HOME/.jait/skills`) backed by `ClawHubClient`, `SkillRegistry`, and `SkillStore`.
fn mount_store(
    application: &mut Application,
    desktop_state: Option<&str>,
) -> Result<(), ApplicationError> {
    use jait_gateway::execution::process_runner::ProcessCancellation;
    use jait_gateway::integrations::{
        clawhub::{ClawHubClient, store_adapter::RequestAuthority},
        skills::{
            SkillRegistry, SkillSource,
            install::{SkillAuthority, SkillStore},
            user_skills_dir,
        },
    };
    #[cfg(windows)]
    let home = std::env::home_dir()
        .filter(|path| path.is_absolute())
        .ok_or("The Windows user profile must be an absolute path for the skill store")?;
    #[cfg(not(windows))]
    let home = std::env::var_os("HOME").ok_or("HOME is required for the skill store")?;
    let state_dir = std::env::var("JAIT_STATE_DIR")
        .ok()
        .filter(|s| !s.trim().is_empty());
    let root = user_skills_dir(
        std::path::Path::new(&home),
        desktop_state.or(state_dir.as_deref()),
    )?;
    #[cfg(not(windows))]
    let root = {
        std::fs::create_dir_all(&root)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700))?;
        }
        root.canonicalize().unwrap_or(root)
    };
    #[cfg(windows)]
    let store = SkillStore::provision(root.clone())?;
    let registry_env = std::env::var("CLAWHUB_REGISTRY").ok();
    let client = ClawHubClient::from_configured_registry(registry_env.as_deref())?;
    let registry_base = client.registry();
    let mut skills = SkillRegistry::default();
    let _ = skills.discover(
        &[(root.clone(), SkillSource::User)],
        &ProcessCancellation::default(),
    );
    let authority_root = root.clone();
    let authority: RequestAuthority = std::sync::Arc::new(move |context, operation| {
        let registry_base = registry_base.clone();
        let skills_root = authority_root.clone();
        Box::pin(async move {
            if context.user.id.trim().is_empty() {
                return Err("Authenticated user required for skill store".into());
            }
            if context.cancellation.is_cancelled() {
                return Err("store request cancelled".into());
            }
            Ok(std::sync::Arc::new(AuthenticatedStoreAuthority {
                registry_base,
                skills_root,
                operation,
                cancellation: context.cancellation,
            }) as std::sync::Arc<dyn SkillAuthority>)
        })
    });
    #[cfg(not(windows))]
    let store = SkillStore::open(root)?;
    application.with_store(
        client,
        skills,
        store,
        std::num::NonZeroU16::new(2).ok_or("store parallelism")?,
        authority,
        std::sync::Arc::new(|| {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs())
        }),
    )?;
    Ok(())
}

async fn run() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    // Install signals before announcing readiness.
    #[cfg(unix)]
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    #[cfg(unix)]
    let mut interrupt = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())?;
    let shutdown = async move {
        #[cfg(unix)]
        tokio::select! { _ = terminate.recv() => {}, _ = interrupt.recv() => {} }
        #[cfg(not(unix))]
        if tokio::signal::ctrl_c().await.is_err() {
            eprintln!("{}", serde_json::json!({"event":"gateway.signal-error"}));
        }
    };
    let mut args = std::env::args_os().skip(1);
    let command = args.next();
    if command.as_deref().is_some_and(|arg| arg == "node") {
        tokio::select! {
            _ = shutdown => {},
            result = jait_gateway::runtime::primary_link::node(args) => result?,
        }
        return Ok(());
    }
    if let Some(mode @ ("--check-node-history" | "--import-node-history")) =
        command.as_deref().and_then(std::ffi::OsStr::to_str)
    {
        if args.next().is_some() {
            return Err("History commands accept only the explicit JAIT_RUST_DB path".into());
        }
        let path = std::env::var_os("JAIT_RUST_DB")
            .ok_or("JAIT_RUST_DB is required for history import")?;
        let report = jait_gateway::runtime::application::node_history(
            std::path::Path::new(&path),
            mode == "--import-node-history",
        )?;
        println!("{report}");
        return Ok(());
    }
    if command.is_some_and(|arg| arg == "--desktop-host") {
        #[cfg(target_os = "linux")]
        return desktop_host::run(args, shutdown).await;
        #[cfg(not(target_os = "linux"))]
        return Err("The native desktop gateway host currently requires Linux".into());
    }
    let config = jait_gateway::app_config::load();
    let node_only = config.node_only;
    let link = PrimaryLink::from_config(config)?;
    if node_only {
        let link = link.expect("node-only config requires a primary link");
        tokio::select! { _ = shutdown => {}, _ = link.run() => {} }
    } else {
        let gateway = serve_gateway(shutdown);
        if let Some(link) = link {
            tokio::select! { result = gateway => result?, _ = link.run() => {} }
        } else {
            gateway.await?;
        }
    }
    println!("{}", serde_json::json!({"event":"gateway.stopped"}));
    Ok(())
}

async fn serve_gateway(
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let config = GatewayConfig::from_lookup(|key| std::env::var(key).ok())?;
    let application = ApplicationConfig::from_lookup(|key| std::env::var(key).ok())?;
    let chat = ChatConfiguration::from_lookup(|key| std::env::var(key).ok())?;
    let chat_enabled = chat.is_some();
    if let Some(application) = application {
        let mut application = match chat {
            Some(chat) => {
                Application::bind_with_chat(config, application, Some(chat.factory())).await?
            }
            None => Application::bind_with_settings_chat(config, application).await?,
        };
        mount_gateway_services(&mut application, None)?;
        println!(
            "{}",
            serde_json::json!({
                "event":"gateway.ready", "address":application.local_addr()?.to_string(),
                "runtime":"rust", "migration":true, "websocket":"/ws",
                "application":if chat_enabled {"accounts-sessions-chat"}else{"accounts-sessions-settings-chat"}
            })
        );
        application.serve(shutdown).await?;
    } else {
        let gateway = Gateway::bind(config, HealthState::default()).await?;
        println!(
            "{}",
            serde_json::json!({"event":"gateway.ready", "address":gateway.local_addr()?.to_string(), "runtime":"rust", "migration":true})
        );
        gateway.serve(shutdown).await?;
    }
    Ok(())
}

fn mount_gateway_services(
    application: &mut Application,
    desktop_state: Option<&str>,
) -> Result<(), ApplicationError> {
    mount_store(application, desktop_state)?;
    // WebSocket admission always uses the same database and signing secret as HTTP.
    let max_connections =
        NonZeroUsize::new(WS_MAX_CONNECTIONS).ok_or("WS_MAX_CONNECTIONS must be non-zero")?;
    application.mount_websocket(
        WsHubConfig::default(),
        max_connections,
        WS_AUTHORITY_TIMEOUT,
    )?;
    Ok(())
}
