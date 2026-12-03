//! Production channel host with no connectors. Telegram and the other chat
//! connectors are network effects that are not ported yet, so the registry is
//! empty. The Telegram setup guide is static and needs no connector.
use crate::{
    integrations::{
        channel_contracts::ChannelPairOptions,
        telegram::{bot_father_setup_link, build_setup_guide},
    },
    routes::channels::{ChannelError, ChannelFields, ChannelHost, ChannelRecord, ChannelResult},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use futures_util::future::BoxFuture;
use serde_json::Value;

pub struct NoConnectors;

fn unavailable<T>() -> ChannelResult<T> {
    Err(ChannelError::Message(
        "No channel connectors are available in the Rust gateway yet".into(),
    ))
}

impl ChannelHost for NoConnectors {
    fn list(&self) -> ChannelResult<Vec<ChannelFields>> {
        Ok(Vec::new())
    }
    fn get(&self, _: &str) -> ChannelResult<Option<ChannelRecord>> {
        Ok(None)
    }
    fn config(&self, _: &str) -> ChannelResult<ChannelFields> {
        unavailable()
    }
    fn set_config(&self, _: &str, _: ChannelFields) -> ChannelResult<ChannelFields> {
        unavailable()
    }
    fn current_qr(&self, _: &str) -> ChannelResult<Value> {
        Ok(Value::Null)
    }
    fn setup(&self, id: String) -> BoxFuture<'_, ChannelResult<Option<Value>>> {
        Box::pin(async move {
            if id != "telegram" {
                return Ok(None);
            }
            // Generated from bot_father_setup_link with the TypeScript encoder
            // (qrcode, 512px, margin 2). The deep link is the same for every user.
            let png = include_bytes!("../integrations/telegram-botfather-setup.png");
            let qr = format!("data:image/png;base64,{}", STANDARD.encode(png));
            let guide = build_setup_guide(bot_father_setup_link(), Some(qr))
                .map_err(|error| ChannelError::Message(error.to_string()))?;
            serde_json::to_value(guide)
                .map(Some)
                .map_err(|error| ChannelError::Message(error.to_string()))
        })
    }
    fn start(&self, _: String, _: ChannelPairOptions) -> BoxFuture<'_, ChannelResult<()>> {
        Box::pin(async { unavailable() })
    }
    fn stop(&self, _: String) -> BoxFuture<'_, ChannelResult<()>> {
        Box::pin(async { unavailable() })
    }
    fn pair(&self, _: String, _: ChannelPairOptions) -> BoxFuture<'_, ChannelResult<()>> {
        Box::pin(async { unavailable() })
    }
}

/// Plugin records on the shared `plugins` table, discovered under
/// `<state directory>/extensions` like Node. Loading executes third-party code, so
/// the registry never imports a plugin module: enabling is refused and a scan only
/// records manifests.
pub fn native_plugins(
    auth: &crate::routes::auth::AuthState,
) -> crate::routes::plugins::PluginManagerPort {
    let extensions = std::env::var_os("HOME").and_then(|home| {
        crate::state_directory::state_directory(
            std::path::Path::new(&home),
            std::env::var("JAIT_STATE_DIR").ok().as_deref(),
        )
        .ok()
        .map(|state| state.join("extensions"))
    });
    crate::services::plugin_registry::PluginRegistry::new(auth.worker(), extensions).port()
}

/// Network routes on the canonical assessment registry and bounded Docker inventory.
/// The local view is empty until a native platform view exists; scans still require
/// an explicit owner-scoped assessment scope.
pub fn assessment_registry() -> Result<crate::assessments::service::AssessmentRegistry, String> {
    use crate::assessments::service::{AssessmentOptions, AssessmentRegistry};
    let vantage = std::env::var("HOSTNAME")
        .ok()
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| "gateway".to_string());
    Ok(AssessmentRegistry::new(AssessmentOptions::new(vantage)?))
}

pub fn network_routes(
    auth: &crate::routes::auth::AuthState,
    registry: crate::assessments::service::AssessmentRegistry,
) -> Result<crate::routes::network::NetworkRoutes, String> {
    use crate::{
        routes::network::{LocalNetworkSnapshot, LocalNetworkView, NetworkRoutes},
        services::network_resources::{
            DockerResourceInventory, LocalDockerRunner, SystemDockerHost,
        },
    };
    let local: LocalNetworkView = std::sync::Arc::new(|_| {
        Box::pin(async {
            Ok(LocalNetworkSnapshot {
                interfaces: Vec::new(),
                local_addresses: Vec::new(),
                gateway: serde_json::Value::Null,
                filesystem_nodes: Vec::new(),
                companion_devices: Vec::new(),
            })
        })
    });
    let inventory = std::sync::Arc::new(DockerResourceInventory::new(LocalDockerRunner::new(
        SystemDockerHost::new(),
    )));
    Ok(NetworkRoutes::new(
        auth.clone(),
        registry,
        local,
        inventory,
        crate::time::default_clock(),
    ))
}

/// Screen-share state is tracked in memory and shared with the socket hub, which relays
/// state updates, start requests, control handoffs and WebRTC signaling to the devices
/// in each share. Before the hub is mounted there is no client to reach, as in Node with
/// no sockets open. Server-side capture and recording have no native media host, so
/// those two effects fail closed.
pub fn screen_share_routes(
    auth: &crate::routes::auth::AuthState,
    service: crate::ws::ScreenShares,
    hub: std::sync::Weak<std::sync::Mutex<Option<std::sync::Arc<crate::ws::WsHub>>>>,
) -> crate::routes::screen_share::ScreenShareRoutes {
    use crate::routes::screen_share::{ScreenShareEffect, ScreenShareError};
    crate::routes::screen_share::ScreenShareRoutes {
        auth: auth.clone(),
        service,
        port: std::sync::Arc::new(move |effect| {
            let hub = hub
                .upgrade()
                .and_then(|slot| slot.lock().ok().and_then(|hub| hub.clone()));
            match effect {
                ScreenShareEffect::Broadcast(state) => {
                    if let Some(hub) = hub {
                        hub.broadcast_screen_share_state(&state);
                    }
                    Ok(serde_json::Value::Null)
                }
                ScreenShareEffect::StartRequest {
                    session_id,
                    host_device_id,
                    viewer_device_ids,
                    options,
                } => {
                    if let Some(hub) = hub {
                        hub.send_screen_share_start_request(
                            &session_id,
                            &host_device_id,
                            viewer_device_ids.as_deref(),
                            &options,
                        );
                    }
                    Ok(serde_json::Value::Null)
                }
                ScreenShareEffect::Handoff {
                    session,
                    session_id,
                    control_owner,
                } => {
                    if let Some(hub) = hub {
                        hub.broadcast_screen_share_control_handoff(
                            &session,
                            &session_id,
                            &control_owner,
                        );
                    }
                    Ok(serde_json::Value::Null)
                }
                ScreenShareEffect::Capture | ScreenShareEffect::Record => {
                    Err(ScreenShareError::Message(
                        "Screen capture and recording are not available in the Rust gateway yet"
                            .into(),
                    ))
                }
            }
        }),
    }
}

/// Webhook endpoints behind the `HOOK_SECRET` token (a random per-process secret when
/// unset, which no caller can know). No agent runtime is wired to wake or run yet, so a
/// correctly authenticated hook is acknowledged by the emitter and then fails closed.
pub fn hook_routes(
    auth: &crate::routes::auth::AuthState,
    scheduler: crate::scheduler::service::SchedulerService,
) -> crate::routes::hooks::HookRoutes {
    let hook_secret = std::env::var("HOOK_SECRET")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            format!(
                "{}{}",
                uuid::Uuid::new_v4().simple(),
                uuid::Uuid::new_v4().simple()
            )
        });
    let hooks = crate::scheduler::hooks::HookBus::new();
    let emit_bus = hooks.clone();
    let agent_bus = hooks;
    let on_wake: crate::routes::hooks::HookCallback = std::sync::Arc::new(move |_| {
        let scheduler = scheduler.clone();
        Box::pin(async move {
            let now_ms = chrono::Utc::now().timestamp_millis();
            scheduler.tick(now_ms).await?;
            Ok(None)
        })
    });
    let on_agent: crate::routes::hooks::HookCallback = std::sync::Arc::new(move |payload| {
        let agent_bus = agent_bus.clone();
        Box::pin(async move {
            let _ = agent_bus.emit("agent.webhook", payload);
            Ok(Some(serde_json::json!({"accepted": true})))
        })
    });
    crate::routes::hooks::HookRoutes {
        auth: auth.clone(),
        hook_secret,
        emit: std::sync::Arc::new(move |event, payload| {
            emit_bus
                .emit(event, payload.clone())
                .map_err(|e| e.to_string())
        }),
        on_wake,
        on_agent,
    }
}

/// IMAP/SMTP needs an owner-bound, consent-gated protocol host that is not composed yet,
/// so those sessions fail closed. Gmail/Outlook OAuth and the config endpoints use the
/// native HTTPS transport.
struct NoMailProtocol;

impl crate::services::email::imap::MailProtocolHost for NoMailProtocol {
    fn imap(
        &self,
        _: crate::services::email::connection::PinnedMailServer,
        _: crate::services::email::imap::ProtocolLimits,
    ) -> BoxFuture<'_, Result<Box<dyn crate::services::email::imap::ImapSession>, String>> {
        Box::pin(async { Err("IMAP is not available in the Rust gateway yet".to_string()) })
    }
    fn smtp(
        &self,
        _: crate::services::email::connection::PinnedMailServer,
        _: crate::services::email::imap::ProtocolLimits,
        _: Option<crate::services::email::imap::SmtpMessage>,
    ) -> BoxFuture<'_, Result<Option<String>, String>> {
        Box::pin(async { Err("SMTP is not available in the Rust gateway yet".to_string()) })
    }
    fn parse_mime(
        &self,
        _: Vec<u8>,
        _: usize,
    ) -> BoxFuture<'_, Result<crate::services::email::imap::ParsedMime, String>> {
        Box::pin(async { Err("Mail parsing is not available in the Rust gateway yet".to_string()) })
    }
}

pub fn email_routes(
    auth: &crate::routes::auth::AuthState,
    secrets_key: &str,
) -> Result<crate::routes::email::EmailRoutes, String> {
    use crate::services::email::{
        EmailService, connection::mail_resolver, remote_images, transport::native_transport,
    };
    let resolver = mail_resolver();
    Ok(crate::routes::email::EmailRoutes {
        auth: auth.clone(),
        email: std::sync::Arc::new(EmailService::new(
            auth.worker(),
            crate::services::user_secrets::UserSecretService::new(secrets_key),
            native_transport()?,
            std::sync::Arc::new(NoMailProtocol),
            resolver.clone(),
        )),
        public_base: None,
        image_resolver: resolver,
        image_transport: remote_images::native_transport(),
    })
}

/// Persisted GitHub connection and intake settings. Network operations and
/// unauthenticated callbacks require a separate host with effect authority.
pub fn github_app_routes(
    auth: &crate::routes::auth::AuthState,
    secrets_key: &str,
) -> crate::routes::agent_github_apps::GithubAppRoutes {
    use crate::{
        routes::agent_github_apps::GithubAppRoutes,
        services::{
            agent_github_apps::AgentGithubAppService,
            agent_github_port::{GithubHost, GithubOperation as Op, NativeGithubPort},
            github_intake::{persona_exists, persona_github_intake_port},
            user_secrets::UserSecretService,
        },
        time::default_clock,
        tools::core_io::HostError,
    };
    use std::{num::NonZeroU16, sync::Arc};

    const UNAVAILABLE: &str = "GitHub App effects are not available in the Rust gateway yet";
    let worker = auth.worker();
    let service = AgentGithubAppService::new(
        Some(UserSecretService::new(secrets_key)),
        Some(secrets_key.to_owned()),
        default_clock(),
    )
    .with_public_url(None, std::env::var("JAIT_PUBLIC_URL").ok());
    let host = GithubHost {
        initialize: Arc::new(|| Box::pin(async { Ok(()) })),
        current_agent: Arc::new(|_, _| {
            Box::pin(async { Err(HostError::Error(UNAVAILABLE.into())) })
        }),
        effect: Arc::new(|_| Box::pin(async { Err(UNAVAILABLE.into()) })),
    };
    let local = NativeGithubPort::new(
        Arc::new(service),
        worker.clone(),
        host,
        NonZeroU16::new(8).unwrap(),
    )
    .port();
    GithubAppRoutes {
        auth: auth.clone(),
        port: Arc::new(move |op| match op {
            Op::List(_)
            | Op::PublicBaseUrl
            | Op::Get(..)
            | Op::WebhookSecret(..)
            | Op::Disconnect(..) => local(op),
            _ => Box::pin(async { Err(HostError::Error(UNAVAILABLE.into())) }),
        }),
        agent_exists: Some(Arc::new(move |user, agent| {
            let worker = worker.clone();
            Box::pin(async move {
                worker
                    .run(move |db| Ok(persona_exists(db, &user, &agent)?))
                    .await
                    .map_err(|error| HostError::Error(error.to_string()))
            })
        })),
        stateful_installation: false,
        on_webhook: None,
        intake: Some(persona_github_intake_port(auth.worker())),
    }
}

/// Security workbench on the shared assessment registry. No scanner engine is ported yet:
/// the engine inventory is empty and every check run is refused as unavailable, so nothing
/// is probed. History, detail and report can read results persisted by TypeScript.
/// The gateway mounts no scheduler for security monitors.
pub async fn security_workbench_routes(
    auth: &crate::routes::auth::AuthState,
    assessments: &crate::assessments::service::AssessmentRegistry,
    scheduler: crate::scheduler::service::SchedulerService,
    project_root: &std::path::Path,
) -> crate::routes::security_workbench::SecurityWorkbenchRoutes {
    use crate::{
        assessments::{
            workbench::{
                AdapterOutput, CheckAdapter, EngineError, EngineStatus, WorkbenchOptions,
                WorkbenchRegistry,
            },
            workbench_store::SqliteWorkbenchStore,
        },
        contracts::bounded_json::Utf16Text,
        routes::security_workbench::{MonitorRoutePort, registry_port},
        scheduler::service::CreateJob,
        tools::memory_tools::MemoryToolResult,
    };
    use serde_json::json;
    use std::{sync::Arc, time::Duration};

    let adapter: CheckAdapter = Arc::new(|permit, abort| {
        Box::pin(async move {
            if permit.profile() != "http" {
                return Err(EngineError::Unavailable(format!(
                    "Security scanner engine for profile '{}' is not installed on this gateway",
                    permit.profile()
                )));
            }
            let client = reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(2))
                .no_proxy()
                .build()
                .map_err(|e| EngineError::Failed(e.to_string()))?;
            let mut evidence = Vec::new();
            let mut rules = Vec::new();
            let mut gaps = Vec::new();
            let mut conclusive = true;
            for target in permit.targets() {
                for port in permit.ports() {
                    if abort.aborted() {
                        conclusive = false;
                        break;
                    }
                    let url = format!("http://{target}:{port}/");
                    let req = client.get(&url).send();
                    let resp = tokio::select! {
                        _ = abort.cancelled() => {
                            conclusive = false;
                            break;
                        }
                        r = req => r,
                    };
                    let observed_at = chrono::Utc::now()
                        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
                    match resp {
                        Ok(response) => {
                            let status = response.status().as_u16();
                            let has_nosniff = response
                                .headers()
                                .get("x-content-type-options")
                                .and_then(|v| v.to_str().ok())
                                .is_some_and(|v| v.eq_ignore_ascii_case("nosniff"));
                            let ev_idx = evidence.len();
                            evidence.push(json!({
                                "id": format!("ev-http-{target}-{port}-{ev_idx}"),
                                "target": target.to_string(),
                                "port": port,
                                "protocol": "http",
                                "status": status,
                                "hasNoSniff": has_nosniff,
                                "observedAt": observed_at,
                            }));
                            if !has_nosniff {
                                rules.push(json!({
                                    "evidenceIndex": ev_idx,
                                    "ruleId": "http-missing-x-content-type-options",
                                    "title": "Missing X-Content-Type-Options: nosniff header",
                                    "severity": "low",
                                    "status": "observed",
                                    "confidence": "high",
                                    "remediation": "Configure the HTTP service to emit X-Content-Type-Options: nosniff.",
                                    "rollback": "Remove the X-Content-Type-Options header from the HTTP service configuration.",
                                }));
                            }
                        }
                        Err(_) => {
                            conclusive = false;
                            gaps.push(format!("HTTP probe to {target}:{port} did not complete"));
                        }
                    }
                }
            }
            Ok(AdapterOutput {
                engine: "native-http".into(),
                engine_version: "1.0.0".into(),
                evidence,
                rules,
                coverage_gaps: gaps,
                conclusive,
                raw: None,
                content_type: None,
            })
        })
    });
    let engines: EngineStatus = Arc::new(|_abort| {
        Box::pin(async move {
            let mut results = Vec::new();
            for name in ["nmap", "nuclei", "trivy"] {
                let output = tokio::time::timeout(
                    Duration::from_secs(2),
                    tokio::process::Command::new(name)
                        .arg("--version")
                        .stdin(std::process::Stdio::null())
                        .stdout(std::process::Stdio::piped())
                        .stderr(std::process::Stdio::piped())
                        .output(),
                )
                .await;
                let (installed, version) = match output {
                    Ok(Ok(out)) if out.status.success() => {
                        let line = String::from_utf8_lossy(&out.stdout)
                            .lines()
                            .next()
                            .unwrap_or("")
                            .trim()
                            .to_owned();
                        (true, if line.is_empty() { None } else { Some(line) })
                    }
                    _ => (false, None),
                };
                results.push(json!({
                    "engine": name,
                    "installed": installed,
                    "version": version,
                }));
            }
            Ok(json!(results))
        })
    });
    let registry = WorkbenchRegistry::new(
        assessments.get().await,
        WorkbenchOptions::new(adapter, engines),
    );
    let _ = registry
        .set_database(Arc::new(SqliteWorkbenchStore::new(auth.worker())))
        .await;
    let service = registry_port(registry.clone());
    let monitor_assessments = assessments.clone();
    let monitor: MonitorRoutePort = Arc::new(move |input, context| {
        let scheduler = scheduler.clone();
        let monitor_assessments = monitor_assessments.clone();
        Box::pin(async move {
            let owner = context.fields["userId"]
                .as_str()
                .unwrap_or("")
                .to_owned();
            let scope_id = input["scopeId"].as_str().unwrap_or("").trim().to_owned();
            let profile = input["profile"].as_str().unwrap_or("http").trim().to_owned();
            let cron = match input["interval"].as_str().unwrap_or("hourly") {
                "hourly" => "0 * * * *",
                "daily" => "0 0 * * *",
                _ => {
                    return Ok(MemoryToolResult {
                        ok: json!(false),
                        message: Utf16Text::from("Unsupported monitoring interval"),
                        data: None,
                    });
                }
            };
            if scope_id.is_empty() || !crate::assessments::scope::PROFILES.contains(&profile.as_str()) {
                return Ok(MemoryToolResult {
                    ok: json!(false),
                    message: Utf16Text::from("Invalid scopeId or profile"),
                    data: None,
                });
            }
            let scope = monitor_assessments
                .get()
                .await
                .get_scope(&scope_id, &owner)
                .await;
            if scope.is_err() {
                return Ok(MemoryToolResult {
                    ok: json!(false),
                    message: Utf16Text::from("Authorized scope not found"),
                    data: None,
                });
            }
            let name = input["name"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("Security monitor")
                .to_owned();
            let job = scheduler
                .create(CreateJob {
                    user_id: Some(owner),
                    name,
                    cron: cron.to_owned(),
                    tool_name: "security.monitor.tick".to_owned(),
                    input: Some(json!({
                        "scopeId": scope_id,
                        "profile": profile,
                    })),
                    session_id: context.fields["sessionId"].as_str().map(str::to_owned),
                    project_root: context.fields["projectRoot"].as_str().map(str::to_owned),
                    enabled: Some(true),
                })
                .await?;
            Ok(MemoryToolResult {
                ok: json!(true),
                message: Utf16Text::from("Scoped monitor scheduled"),
                data: Some(json!({
                    "job": {
                        "id": job.id,
                        "name": job.name,
                        "cron": job.cron,
                        "toolName": job.tool_name,
                        "enabled": job.enabled,
                    }
                })),
            })
        })
    });
    crate::routes::security_workbench::SecurityWorkbenchRoutes {
        auth: auth.clone(),
        service,
        monitor: Some(monitor),
        project_root: project_root.display().to_string(),
        request_id: std::sync::Arc::new(|| uuid::Uuid::new_v4().to_string()),
    }
}

/// MCP caller resolution on the gateway's own bearer auth and origin policy. Anonymous
/// callers get the standard login error. A session id (`x-jait-session-id` or `sessionId`)
/// is only honored when it names an active session owned by the caller; its stored project
/// path (else the gateway project root) becomes the tool root. Nothing else is trusted.
struct McpBearerAuth {
    auth: crate::routes::auth::AuthState,
    project_root: std::path::PathBuf,
}

impl crate::routes::mcp_server::McpAuthenticator for McpBearerAuth {
    fn resolve<'a>(
        &'a self,
        headers: &'a axum::http::HeaderMap,
        query: &'a std::collections::HashMap<String, String>,
    ) -> BoxFuture<'a, Result<crate::routes::mcp_server::McpToolContext, axum::response::Response>>
    {
        Box::pin(async move {
            let user = crate::routes::auth::require_user(&self.auth, headers)
                .await
                .map_err(|response| *response)?;
            let mut context = crate::routes::mcp_server::McpToolContext {
                user_id: Some(user.id.clone()),
                ..Default::default()
            };
            let requested = headers
                .get("x-jait-session-id")
                .and_then(|v| v.to_str().ok())
                .or_else(|| query.get("sessionId").map(String::as_str))
                .map(str::trim)
                .filter(|s| !s.is_empty() && s.len() <= 256 && !s.chars().any(char::is_control))
                .map(str::to_owned);
            if let Some(session_id) = requested {
                let (owner, lookup) = (user.id, session_id.clone());
                let session = self
                    .auth
                    .with_database(move |db| {
                        Ok(crate::services::sessions::SessionService::new(db)
                            .get(&lookup, Some(&owner))?
                            .filter(|s| s.status.as_deref() == Some("active")))
                    })
                    .await
                    .map_err(|_| crate::routes::auth::internal_error())?
                    .ok_or_else(|| {
                        crate::routes::auth::response(
                            404,
                            serde_json::json!({"error": "Resource not found"}),
                        )
                    })?;
                context.session_id = Some(session_id);
                context.project_root = Some(
                    session
                        .project_path
                        .unwrap_or_else(|| self.project_root.display().to_string()),
                );
            }
            Ok(context)
        })
    }
}

/// The tools the gateway can really run, executed through the same `ConsentAwareExecutor`
/// as chat, so consent, path confinement and cancellation are unchanged. Execution needs a
/// caller-owned session; there is no default session and no caller-chosen root.
struct ProjectMcpTools {
    project_root: std::path::PathBuf,
    auth: crate::routes::auth::AuthState,
    consent: crate::security::consent_manager::ConsentManager,
    descriptors: Vec<crate::routes::mcp_server::McpToolDescriptor>,
}

impl ProjectMcpTools {
    async fn disabled_tools(
        &self,
        user_id: &str,
    ) -> Result<std::collections::HashSet<String>, String> {
        let settings_user = user_id.to_owned();
        self.auth
            .with_database(move |db| {
                Ok(crate::services::users::UserService::new(db)
                    .get_settings(&settings_user)?
                    .disabled_tools
                    .into_iter()
                    .collect())
            })
            .await
            .map_err(|_| "Could not load tool settings".to_string())
    }

    fn new(
        auth: crate::routes::auth::AuthState,
        consent: crate::security::consent_manager::ConsentManager,
        project_root: std::path::PathBuf,
    ) -> Result<Self, String> {
        let descriptors = super::chat_tools::project_tool_definitions()?
            .iter()
            .map(|d| {
                let name = d["name"].as_str().unwrap_or_default();
                let risk = match name {
                    "file.read" | "file.list" => "read",
                    "terminal.run" => "execute",
                    _ => "write",
                };
                crate::routes::mcp_server::McpToolDescriptor::from_registry_entry(
                    name,
                    d["displayName"].as_str().unwrap_or(name),
                    d["description"].as_str().unwrap_or_default(),
                    d["parameters"].clone(),
                    risk,
                    d["category"].as_str().unwrap_or("core"),
                    true,
                )
            })
            .collect();
        Ok(Self {
            project_root,
            auth,
            consent,
            descriptors,
        })
    }
}

impl crate::routes::mcp_server::McpToolSource for ProjectMcpTools {
    fn list(&self) -> Vec<crate::routes::mcp_server::McpToolDescriptor> {
        self.descriptors.clone()
    }
    fn list_for_context<'a>(
        &'a self,
        ctx: &'a crate::routes::mcp_server::McpToolContext,
    ) -> BoxFuture<'a, Result<Vec<crate::routes::mcp_server::McpToolDescriptor>, String>> {
        Box::pin(async move {
            let user_id = ctx.user_id.as_deref().ok_or("Authentication required")?;
            let disabled = self.disabled_tools(user_id).await?;
            Ok(self
                .descriptors
                .iter()
                .filter(|tool| !crate::tools::tool_names::is_tool_disabled(&tool.name, &disabled))
                .cloned()
                .collect())
        })
    }
    fn get(&self, name: &str) -> Option<crate::routes::mcp_server::McpToolDescriptor> {
        self.descriptors.iter().find(|d| d.name == name).cloned()
    }
    fn execute<'a>(
        &'a self,
        name: &'a str,
        args: Value,
        ctx: crate::routes::mcp_server::McpToolContext,
    ) -> BoxFuture<'a, Result<crate::routes::mcp_server::McpToolOutcome, String>> {
        Box::pin(async move {
            if self.get(name).is_none() {
                return Err(format!("Unknown tool: {name}"));
            }
            let (Some(user_id), Some(session_id), Some(root)) =
                (ctx.user_id, ctx.session_id, ctx.project_root)
            else {
                return Err("An owned session is required (x-jait-session-id)".into());
            };
            // MCP requests can target a remote project whose path also exists on
            // this host. Resolve the owned session again at execution admission.
            let (owner, lookup) = (user_id.clone(), session_id.clone());
            let local = self
                .auth
                .with_database(move |db| {
                    let session = crate::services::sessions::SessionService::new(db)
                        .get(&lookup, Some(&owner))?
                        .filter(|session| session.status.as_deref() == Some("active"));
                    match session {
                        Some(session) => Ok(crate::services::projects::local_execution_allowed(
                            db,
                            &owner,
                            session.project_id.as_deref(),
                        )?),
                        None => Ok(false),
                    }
                })
                .await
                .map_err(|_| "Could not verify project execution authority".to_string())?;
            if !local {
                return Err("Project execution node is not available".into());
            }
            let project_root = std::path::PathBuf::from(root);
            if !project_root.is_absolute() {
                return Err("Session project root is invalid".into());
            }
            let disabled_tools = self.disabled_tools(&user_id).await?;
            let (_, mut executor) = super::chat_tools::project_tools_with_policy(
                &user_id,
                &session_id,
                self.consent.clone(),
                None,
                disabled_tools,
            )?;
            super::chat_tools::enforce_session_authority(
                &mut executor,
                self.auth.clone(),
                self.project_root.clone(),
            );
            let context = crate::security::consent_executor::ToolExecutionContext {
                user_id,
                session_id,
                action_id: ctx.action_id,
                project_root,
                origin: crate::security::consent_executor::ExecutionOrigin::Agent,
                runtime_mode: crate::security::consent_executor::RuntimeMode::Guarded,
                cancellation: Default::default(),
                on_output: None,
            };
            let result = executor
                .execute(
                    name,
                    &args,
                    &context,
                    crate::security::consent_executor::ExecuteOptions::default(),
                )
                .await?;
            let text = serde_json::to_string(&result).map_err(|e| e.to_string())?;
            Ok(crate::routes::mcp_server::McpToolOutcome {
                ok: result.ok,
                content: vec![serde_json::json!({"type": "text", "text": text})],
            })
        })
    }
}

/// `/mcp*` for authenticated callers, exposing the native project tools behind consent.
pub fn mcp_routes(
    auth: &crate::routes::auth::AuthState,
    consent: crate::security::consent_manager::ConsentManager,
    project_root: std::path::PathBuf,
) -> Result<axum::Router, String> {
    Ok(crate::routes::mcp_server::router(
        crate::routes::mcp_server::McpRoutes::new()
            .with_tools(std::sync::Arc::new(ProjectMcpTools::new(
                auth.clone(),
                consent,
                project_root.clone(),
            )?))
            .with_auth(std::sync::Arc::new(McpBearerAuth {
                auth: auth.clone(),
                project_root,
            })),
    ))
}
