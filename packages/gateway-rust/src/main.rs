use jait_gateway::runtime::{
    application::{Application, ApplicationConfig},
    primary_link::PrimaryLink,
};
use jait_gateway::ws::WsHubConfig;
use jait_gateway::{Gateway, config::GatewayConfig, health::HealthState};
use std::num::NonZeroUsize;
use std::process::ExitCode;
use std::time::Duration;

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
/// Serve `/api/store/*` on a private skills root. No host consent path exists in
/// this binary yet, so every request's authority denies: the routes authenticate
/// and answer, but registry reads, downloads and installs fail closed.
fn mount_store(
    application: &mut Application,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    use jait_gateway::integrations::{
        clawhub::{ClawHubClient, store_adapter::RequestAuthority},
        skills::{SkillRegistry, install::SkillStore},
    };
    let home = std::env::var_os("HOME").ok_or("HOME is required for the skill store")?;
    let root = std::path::PathBuf::from(home).join(".jait").join("skills");
    std::fs::create_dir_all(&root)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700))?;
    }
    let authority: RequestAuthority = std::sync::Arc::new(|_, _| {
        Box::pin(async { Err("Skill store requests require host consent".into()) })
    });
    application.with_store(
        ClawHubClient::new(None)?,
        SkillRegistry::default(),
        SkillStore::open(root)?,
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
    let chat = jait_gateway::runtime::chat_config::ChatConfiguration::from_lookup(|key| {
        std::env::var(key).ok()
    })?;
    let chat_enabled = chat.is_some();
    if let Some(application) = application {
        let mut application = match chat {
            Some(chat) => {
                Application::bind_with_chat(config, application, Some(chat.factory())).await?
            }
            None => Application::bind_with_settings_chat(config, application).await?,
        };
        mount_store(&mut application)?;
        // The hub is mounted here, not by embedders, so `/ws` identity admission is
        // always the database-backed authority bound to this runtime's signing secret.
        let max_connections =
            NonZeroUsize::new(WS_MAX_CONNECTIONS).ok_or("WS_MAX_CONNECTIONS must be non-zero")?;
        application.mount_websocket(
            WsHubConfig::default(),
            max_connections,
            WS_AUTHORITY_TIMEOUT,
        )?;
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
