//! Registry-facing view of ACP providers: identity, availability probing and the built-in
//! definitions. Session transport and execution stay in `acp_provider`.

mod models;
mod vibe_login;

use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use agent_client_protocol::{schema::ProtocolVersion, v1::schema as acp};
use futures_util::future::BoxFuture;
use serde_json::{Value, json};
use tokio::{process::Command, sync::watch};

use super::{
    acp_provider::{
        AUTH_STATUS_TTL_MS, AcpProvider, AcpProviderConfig, AcpTransport,
        AcpTransportEventReceiver, STRIPPED_ENV_VARS, acp_probe_timeout_ms, build_child_env,
        probe_timeout_message, with_timeout,
    },
    contracts::{ProviderAuthStatus, ProviderFuture},
    login_terminal::{LoginSpec, LoginTerminals},
    provider_auth::{
        AuthChild, AuthCommandOptions, AuthCommandPool, AuthResult, DeviceAuthDetails,
        NO_PROVIDER_AUTH, ProviderAuthCapabilities, unsupported_login, unsupported_logout,
    },
    registry::{ProviderAdapter, ProviderRegistry},
};

const AVAILABILITY_PROBE_TIMEOUT: Duration = Duration::from_secs(5);

/// Display metadata and probe command that `AcpProviderConfig` does not carry.
#[derive(Clone)]
pub struct AcpDefinition {
    pub(crate) modes: Vec<String>,
    // Operator-supplied variables can contain credentials. Never serialize or log them.
    pub(crate) env: Vec<(String, String)>,
    pub config: AcpProviderConfig,
    pub name: String,
    pub description: String,
    pub availability_command: Option<String>,
    pub auth_enabled: bool,
    pub registry: Value,
}

fn definition(
    id: &str,
    name: &str,
    description: &str,
    package: &str,
    availability_command: Option<&str>,
    auth_enabled: bool,
) -> AcpDefinition {
    AcpDefinition {
        modes: vec!["full-access".into(), "supervised".into()],
        env: Vec::new(),
        config: AcpProviderConfig {
            id: id.into(),
            command: "npx".into(),
            args: vec!["-y".into(), package.into()],
            provider_type: id.into(),
            execution_node_id: None,
        },
        name: name.into(),
        description: description.into(),
        availability_command: availability_command.map(str::to_string),
        auth_enabled,
        registry: Value::Null,
    }
}

/// Built-in definitions, matching `loadAcpProviderConfigs` defaults.
pub fn default_definitions() -> Vec<AcpDefinition> {
    vec![
        definition(
            "codex",
            "Codex",
            "OpenAI Codex via Agent Client Protocol",
            "@agentclientprotocol/codex-acp",
            None,
            true,
        ),
        definition(
            "claude-code",
            "Claude Code",
            "Claude Code via Agent Client Protocol",
            "@agentclientprotocol/claude-agent-acp",
            None,
            true,
        ),
        definition(
            "pi",
            "Pi",
            "Pi coding agent via Agent Client Protocol",
            "pi-acp",
            Some("pi"),
            false,
        ),
        definition(
            "muse",
            "Muse Code",
            "Meta Muse Code via Agent Client Protocol",
            "@bex-co/muse-code-acp",
            Some("muse"),
            true,
        ),
    ]
}

fn parse_definitions_json(raw: Option<&str>) -> Option<Vec<AcpDefinition>> {
    let raw = raw.map(str::trim).filter(|r| !r.is_empty())?;
    let Value::Array(items) = serde_json::from_str::<Value>(raw).ok()? else {
        return None;
    };
    Some(
        items
            .iter()
            .filter_map(|item| {
                let id = item.get("id")?.as_str()?;
                let command = item.get("command")?.as_str()?;
                if id.trim().is_empty()
                    || id.chars().any(char::is_control)
                    || command.trim().is_empty()
                    || command.contains('\0')
                {
                    return None;
                }
                let text = |key: &str| item.get(key).and_then(Value::as_str);
                let env = string_record(&item["env"]);
                if env.iter().any(|(key, value)| {
                    key.is_empty() || key.contains(['=', '\0']) || value.contains('\0')
                }) {
                    return None;
                }
                let modes = match item.get("modes") {
                    None => vec!["full-access".into(), "supervised".into()],
                    Some(Value::Array(entries))
                        if !entries.is_empty()
                            && entries.iter().all(|v| {
                                matches!(v.as_str(), Some("supervised" | "full-access"))
                            }) =>
                    {
                        entries
                            .iter()
                            .filter_map(|v| v.as_str().map(str::to_owned))
                            .collect()
                    }
                    _ => return None,
                };
                let registry = item
                    .get("registry")
                    .filter(|v| v.is_object())
                    .cloned()
                    .unwrap_or(Value::Null);
                Some(AcpDefinition {
                    modes,
                    env,
                    config: AcpProviderConfig {
                        id: id.into(),
                        command: command.into(),
                        args: item
                            .get("args")
                            .and_then(Value::as_array)
                            .map(|a| {
                                a.iter()
                                    .filter_map(|v| v.as_str().map(str::to_string))
                                    .collect()
                            })
                            .unwrap_or_default(),
                        provider_type: text("providerType").unwrap_or(id).into(),
                        execution_node_id: text("executionNodeId").map(str::to_string),
                    },
                    name: text("name").unwrap_or(id).into(),
                    description: text("description").unwrap_or_default().into(),
                    availability_command: text("availabilityCommand").map(str::to_string),
                    auth_enabled: item.get("auth").and_then(Value::as_bool) != Some(false),
                    registry,
                })
            })
            .collect(),
    )
}

/// `JAIT_ACP_PROVIDERS` is a JSON array like the Node gateway's; malformed input falls back to defaults.
pub fn definitions_from_env(raw: Option<&str>) -> Vec<AcpDefinition> {
    parse_definitions_json(raw).unwrap_or_else(default_definitions)
}

/// Parse preloaded ACP registry account type definitions (e.g. `JAIT_ACP_ACCOUNT_DEFINITIONS`)
/// and merge missing fallback definitions without globally registering auth-required agents.
pub fn account_definitions_from_env(
    raw: Option<&str>,
    fallback: &[AcpDefinition],
) -> Vec<AcpDefinition> {
    let mut merged = parse_definitions_json(raw).unwrap_or_default();
    for item in fallback {
        if !merged
            .iter()
            .any(|existing| existing.config.id == item.config.id)
        {
            merged.push(item.clone());
        }
    }
    merged
}

/// Only a registered, owner-visible adapter can supply a launch command. The
/// command and its environment travel together and never come from the chat request.
pub struct AcpLaunch {
    pub(crate) account: Option<super::account_process::AccountScope>,
    pub(crate) config: AcpProviderConfig,
    pub(crate) env: Vec<(String, String)>,
}

#[derive(Clone)]
pub struct AcpAdapter {
    modes: Vec<String>,
    account: Option<super::account_process::AccountScope>,
    provider: Arc<AcpProvider>,
    models: Arc<models::Catalogue>,
    env: Vec<(String, String)>,
    name: String,
    description: String,
    availability_command: Option<String>,
    auth_enabled: bool,
    /// Present only when the composition root supplies auth-process capacity.
    auth_probe: Option<Arc<AuthProbe>>,
}

/// Probes for ACP-managed auth status; serialized so concurrent callers share one probe.
/// Also owns the single in-flight login, like the Node adapter's `authLoginProcess`.
struct AuthProbe {
    commands: AuthCommandPool,
    cached: tokio::sync::Mutex<Option<(ProviderAuthStatus, Instant)>>,
    login: std::sync::Mutex<Option<(u64, LoginProcess)>>,
    next_login: AtomicU64,
    /// Node `authenticatedHint`: the outcome of the last ACP login/logout.
    hint: std::sync::Mutex<Option<bool>>,
}

enum LoginProcess {
    Cli {
        owner: String,
        child: AuthChild,
    },
    /// Cancels a background ACP `authenticate` request; its task shuts the agent down.
    Acp(watch::Sender<bool>),
    Vibe(watch::Sender<bool>),
    VibeFailed,
}

impl LoginProcess {
    fn kill(&self) {
        match self {
            Self::Cli { child, .. } => child.kill(),
            Self::VibeFailed => {}
            Self::Acp(cancel) | Self::Vibe(cancel) => {
                cancel.send_replace(true);
            }
        }
    }
}

impl AuthProbe {
    fn new(commands: AuthCommandPool) -> Self {
        Self {
            commands,
            cached: tokio::sync::Mutex::new(None),
            login: std::sync::Mutex::new(None),
            next_login: AtomicU64::new(0),
            hint: std::sync::Mutex::new(None),
        }
    }

    fn kill_login(&self) {
        if let Some((_, process)) = self.login.lock().unwrap().take() {
            process.kill();
        }
    }

    fn set_login(&self, process: LoginProcess) -> u64 {
        let generation = self.next_login.fetch_add(1, Ordering::Relaxed) + 1;
        if let Some((_, previous)) = self.login.lock().unwrap().replace((generation, process)) {
            previous.kill();
        }
        generation
    }

    fn set_hint(&self, value: bool) {
        *self.hint.lock().unwrap() = Some(value);
    }

    async fn invalidate(&self) {
        *self.cached.lock().await = None;
    }

    /// Clears the login slot if it still belongs to `generation`, then drops cached status.
    async fn finish_login(&self, generation: u64, authenticated: bool) {
        {
            let mut login = self.login.lock().unwrap();
            if login.as_ref().is_some_and(|(id, _)| *id == generation) {
                if authenticated {
                    self.set_hint(true);
                }
                *login = None;
            }
        }
        self.invalidate().await;
    }

    /// Tracks a still-running CLI login until it exits; `hint_on_success` mirrors Node.
    fn track_cli(self: &Arc<Self>, owner: String, child: AuthChild, hint_on_success: bool) {
        let generation = self.set_login(LoginProcess::Cli {
            owner,
            child: child.clone(),
        });
        let probe = self.clone();
        tokio::spawn(async move {
            let code = child.wait_for_exit().await;
            probe
                .finish_login(generation, hint_on_success && code == Some(0))
                .await;
        });
    }
}

/// Node `TerminalAuthSpec`: an interactive CLI login advertised by the agent.
struct TerminalAuthSpec {
    label: String,
    command: Option<String>,
    args: Vec<String>,
    env: Vec<(String, String)>,
}

fn string_array(value: &Value) -> Vec<String> {
    value
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn string_record(value: &Value) -> Vec<(String, String)> {
    value
        .as_object()
        .map(|map| {
            map.iter()
                .filter_map(|(key, value)| Some((key.clone(), value.as_str()?.to_string())))
                .collect()
        })
        .unwrap_or_default()
}

/// Node `resolveTerminalAuthSpec`: a `terminal` method or the `_meta["terminal-auth"]` extension.
fn terminal_auth_spec(method: &Value) -> Option<TerminalAuthSpec> {
    let name = method["name"].as_str().unwrap_or_default().to_string();
    if method["type"] == "terminal" {
        return Some(TerminalAuthSpec {
            label: name,
            command: None,
            args: string_array(&method["args"]),
            env: string_record(&method["env"]),
        });
    }
    let raw = &method["_meta"]["terminal-auth"];
    raw.as_object()?;
    let trimmed = |key: &str| {
        raw[key]
            .as_str()
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
    };
    let command = trimmed("command");
    let args = string_array(&raw["args"]);
    let env = string_record(&raw["env"]);
    if command.is_none() && args.is_empty() && env.is_empty() {
        return None;
    }
    Some(TerminalAuthSpec {
        label: trimmed("label").unwrap_or(name),
        command,
        args,
        env,
    })
}

/// Node `chooseAcpAuthMethod`: terminal login first, then ChatGPT, then the first method.
fn choose_auth_method(methods: &[Value]) -> Option<&Value> {
    methods
        .iter()
        .find(|method| terminal_auth_spec(method).is_some())
        .or_else(|| methods.iter().find(|method| method["id"] == "chat-gpt"))
        .or_else(|| methods.first())
}

fn auth_result(provider: &str, ok: bool, status: &str, message: String) -> AuthResult {
    AuthResult {
        ok,
        status: status.into(),
        provider_id: provider.into(),
        message,
        details: DeviceAuthDetails::default(),
        raw_output: None,
    }
}

fn stripped_env() -> Vec<String> {
    STRIPPED_ENV_VARS.iter().map(|v| v.to_string()).collect()
}

impl AcpAdapter {
    pub fn new(definition: AcpDefinition) -> Self {
        Self {
            account: None,
            provider: Arc::new(AcpProvider::new(definition.config)),
            modes: definition.modes,
            models: Arc::default(),
            env: definition.env,
            name: definition.name,
            description: definition.description,
            availability_command: definition.availability_command,
            auth_enabled: definition.auth_enabled,
            auth_probe: None,
        }
    }

    /// Enables native auth-status probing (ACP `initialize` plus provider CLI status).
    pub fn with_auth_commands(mut self, commands: AuthCommandPool) -> Self {
        self.auth_probe = Some(Arc::new(AuthProbe::new(commands)));
        self
    }

    pub(super) fn with_account(mut self, account: super::account_process::AccountScope) -> Self {
        self.account = Some(account);
        self
    }

    fn provider_type(&self) -> &str {
        &self.provider.config.provider_type
    }

    /// `codex login status` / `claude auth status`; `None` for other provider types.
    async fn cli_authenticated(&self, commands: &AuthCommandPool) -> Option<bool> {
        let (command, args) = match self.provider_type() {
            "codex" => ("codex", ["login", "status"]),
            "claude-code" => ("claude", ["auth", "status"]),
            _ => return None,
        };
        let result = self.run_cli(commands, command, &args, 10).await;
        if self.account.is_none() {
            return Some(result.ok);
        }
        // npm may supply the CLI only to the ACP child. A failed standalone
        // status command in the private namespace does not establish sign-out.
        let output = result
            .raw_output
            .as_ref()
            .map(|text| String::from_utf16_lossy(&text.0));
        match (command, output.as_deref()) {
            ("codex", Some(output))
                if output.lines().any(|line| line.trim() == "Not logged in") =>
            {
                Some(false)
            }
            ("claude", Some(output)) => serde_json::from_str::<Value>(output)
                .ok()?
                .get("loggedIn")?
                .as_bool(),
            _ => result.ok.then_some(true),
        }
    }

    /// Spawns the agent and completes `initialize`, keeping the transport for further requests.
    async fn spawn_initialized(
        &self,
    ) -> Result<(AcpTransport, AcpTransportEventReceiver, Value), String> {
        self.provider.ensure_local()?;
        let (mut transport, events, _) = AcpTransport::spawn_configured(
            &self.provider.config,
            ".",
            &self.env,
            self.account.as_ref(),
            None,
            false,
            false,
        )
        .map_err(|e| e.to_string())?;
        let startup_timeout = self
            .provider
            .config
            .startup_timeout(Duration::from_millis(acp_probe_timeout_ms()));
        let timeout_message = format!(
            "ACP agent did not initialize within {}s",
            startup_timeout.as_secs()
        );
        let mut capabilities = acp::ClientCapabilities::default()
            .auth(acp::AuthCapabilities::default().terminal(true))
            .terminal(false);
        if self.provider_type() == "mistral-vibe" {
            capabilities.meta = Some(serde_json::Map::from_iter([(
                vibe_login::METHOD.to_owned(),
                Value::Bool(true),
            )]));
        }
        let initialized = with_timeout(
            transport.request_typed(
                acp::InitializeRequest::new(ProtocolVersion::V1)
                    .client_info(acp::Implementation::new("Jait", "0.1"))
                    .client_capabilities(capabilities),
            ),
            startup_timeout,
            &timeout_message,
        )
        .await;
        match initialized {
            Ok(Ok(value)) => Ok((transport, events, value)),
            Ok(Err(error)) | Err(error) => {
                transport.shutdown().await;
                Err(error.to_string())
            }
        }
    }

    fn auth_environment(
        &self,
        extra: &[(String, String)],
    ) -> super::provider_auth::AuthEnvironment {
        self.env
            .iter()
            .chain(extra)
            .filter(|(key, _)| {
                !key.eq_ignore_ascii_case("JAIT_ACP_PROVIDERS")
                    && !key.eq_ignore_ascii_case("JAIT_ACP_ACCOUNT_DEFINITIONS")
            })
            .map(|(key, value)| (key.clone(), Some(value.clone())))
            .collect()
    }

    fn has_custom_home(&self) -> bool {
        self.account.is_some()
            || self.env.iter().any(|(key, _)| {
                ["HOME", "USERPROFILE", "CODEX_HOME"]
                    .iter()
                    .any(|name| key.eq_ignore_ascii_case(name))
            })
    }

    fn credential_present(&self, name: &str) -> bool {
        self.env.iter().find(|(key, _)| key == name).map_or_else(
            || {
                self.account.is_none()
                    && std::env::var(name).is_ok_and(|value| !value.trim().is_empty())
            },
            |(_, value)| !value.trim().is_empty(),
        )
    }

    /// Node `AcpProvider.startLogin`.
    async fn start_login(&self, probe: Arc<AuthProbe>, user: String) -> Result<AuthResult, String> {
        self.models.reset();
        if self.provider_type() == "mistral-vibe" {
            return Ok(self.start_vibe_login(probe).await);
        }
        probe.kill_login();
        probe.invalidate().await;
        if self.provider_type() == "codex" {
            let command = std::env::var("JAIT_CODEX_LOGIN_COMMAND")
                .ok()
                .filter(|command| !command.trim().is_empty())
                .unwrap_or_else(|| "codex".into());
            let mut options = AuthCommandOptions::new(self.id(), command);
            options.args = vec!["login".into(), "--device-auth".into()];
            options.env = self.auth_environment(&[]);
            options.unset_env = stripped_env();
            let login = probe
                .commands
                .start_device_login_command(options, "ChatGPT")
                .await;
            match login.child {
                Some(child) => probe.track_cli(user, child, false),
                None => probe.invalidate().await,
            }
            return Ok(login.result);
        }

        let (mut transport, events, initialized) = self.spawn_initialized().await?;
        let methods = initialized["authMethods"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let Some(method) = choose_auth_method(&methods).cloned() else {
            transport.shutdown().await;
            return Ok(unsupported_login(
                self.id(),
                "ACP agent did not advertise a login method.",
            ));
        };

        if let Some(spec) = terminal_auth_spec(&method) {
            transport.shutdown().await;
            let config = &self.provider.config;
            let (command, args) = match spec.command {
                Some(command) => (command, spec.args),
                None => (
                    config.command.clone(),
                    config.args.iter().cloned().chain(spec.args).collect(),
                ),
            };
            let mut options = AuthCommandOptions::new(self.id(), command);
            options.args = args;
            // `opencode auth login` is a full-screen TUI: a piped capture would hang
            // waiting for a device code that never comes. Run it in a pty the web UI
            // polls and drives, exactly like the Node provider does.
            if self.provider_type() == "opencode" {
                let mut env: Vec<_> = stripped_env().into_iter().map(|key| (key, None)).collect();
                env.extend(self.auth_environment(&spec.env));
                let login_spec = LoginSpec {
                    label: spec.label.clone(),
                    command: options.command_line.clone(),
                    args: options.args.clone(),
                    env,
                    cwd: None,
                    cols: 100,
                    rows: 30,
                };
                return match LoginTerminals::global().start_scoped(
                    self.id(),
                    &user,
                    login_spec,
                    self.account.as_ref(),
                ) {
                    Ok(terminal_id) => {
                        let mut result = auth_result(
                            self.id(),
                            true,
                            "started",
                            format!("{} login started.", spec.label),
                        );
                        result.details.terminal_id = Some(terminal_id);
                        Ok(result)
                    }
                    Err(error) => Ok(auth_result(self.id(), false, "error", error)),
                };
            }
            options.env = self.auth_environment(&spec.env);
            options.unset_env = stripped_env();
            let login = probe
                .commands
                .start_device_login_command(options, &spec.label)
                .await;
            match login.child {
                Some(child) => probe.track_cli(user, child, true),
                None => {
                    if login.result.ok && login.result.status == "completed" {
                        probe.set_hint(true);
                    }
                    probe.invalidate().await;
                }
            }
            return Ok(login.result);
        }

        let method_id = method["id"]
            .as_str()
            .ok_or("Missing ACP login method id")?
            .to_owned();
        let method_name = method["name"].as_str().unwrap_or_default().to_string();
        let (cancel, mut cancelled) = watch::channel(false);
        let generation = probe.set_login(LoginProcess::Acp(cancel));
        let task_probe = probe.clone();
        tokio::spawn(async move {
            // Held so agent notifications during the browser login are drained, not refused.
            let _events = events;
            let authenticated = tokio::select! {
                result = transport.request_typed(acp::AuthenticateRequest::new(method_id)) => {
                    result.is_ok()
                }
                _ = cancelled.wait_for(|cancelled| *cancelled) => false,
            };
            transport.shutdown().await;
            task_probe.finish_login(generation, authenticated).await;
        });
        Ok(auth_result(
            self.id(),
            true,
            "started",
            format!("{method_name} login started through ACP."),
        ))
    }

    /// Node `AcpProvider.logout`.
    async fn logout(&self, probe: Arc<AuthProbe>) -> AuthResult {
        self.models.reset();
        probe.kill_login();
        let mut transport = None;
        let mut acp_logout = false;
        if let Ok((mut connected, _events, initialized)) = self.spawn_initialized().await {
            acp_logout = initialized["agentCapabilities"]["auth"]["logout"]
                .as_bool()
                .unwrap_or(false);
            if acp_logout {
                let _ = with_timeout(
                    connected.request_typed(acp::LogoutRequest::new()),
                    Duration::from_millis(acp_probe_timeout_ms()),
                    &probe_timeout_message(),
                )
                .await;
            }
            transport = Some(connected);
        }
        let connected = transport.is_some();
        let completed = || {
            auth_result(
                self.id(),
                true,
                "completed",
                format!("{} logout completed.", self.name),
            )
        };
        let provider_type = self.provider_type().to_owned();
        let result = if provider_type == "codex" {
            // The auth file is the source of truth for status, whatever the RPC did.
            let logout = self
                .run_cli(&probe.commands, "codex", &["logout"], 20)
                .await;
            // A custom home belongs to the configured agent. Never read or remove
            // gateway credentials on that agent's behalf, or unlink custom paths.
            if self.has_custom_home() {
                if logout.ok { completed() } else { logout }
            } else {
                for path in codex_auth_paths() {
                    let _ = std::fs::remove_file(path);
                }
                completed()
            }
        } else if !acp_logout && provider_type == "claude-code" {
            let result = self
                .run_cli(&probe.commands, "claude", &["auth", "logout"], 20)
                .await;
            if result.ok {
                AuthResult {
                    raw_output: result.raw_output,
                    ..completed()
                }
            } else {
                result
            }
        } else if !connected {
            unsupported_logout(self.id(), "Could not connect to ACP agent.")
        } else if !acp_logout {
            unsupported_logout(self.id(), "ACP agent did not advertise logout support.")
        } else {
            if provider_type == "antigravity-acp" && !self.has_custom_home() {
                for path in antigravity_auth_paths() {
                    let _ = std::fs::remove_file(path);
                }
            }
            probe.set_hint(false);
            completed()
        };
        if let Some(mut transport) = transport {
            transport.shutdown().await;
        }
        probe.invalidate().await;
        result
    }

    async fn run_cli(
        &self,
        commands: &AuthCommandPool,
        command: &str,
        args: &[&str],
        timeout_secs: u64,
    ) -> AuthResult {
        let mut options = AuthCommandOptions::new(self.id(), command);
        options.args = args.iter().map(|arg| arg.to_string()).collect();
        options.env = self.auth_environment(&[]);
        options.unset_env = stripped_env();
        options.timeout = Some(Duration::from_secs(timeout_secs));
        commands.run_auth_command(options).await
    }

    /// Mirrors the Node `AcpProvider._computeAuthStatus` decision table.
    async fn compute_auth_status(&self, probe: &AuthProbe) -> ProviderAuthStatus {
        let commands = &probe.commands;
        let hint = *probe.hint.lock().unwrap();
        let provider_type = self.provider_type().to_owned();
        let status = |login, logout, authenticated, detail: String| ProviderAuthStatus {
            capabilities: ProviderAuthCapabilities {
                login,
                logout,
                device_code: false,
            },
            authenticated,
            detail: Some(detail),
            username: None,
            login_error: None,
        };
        if provider_type == "claude-code" && self.credential_present("ANTHROPIC_API_KEY") {
            let logout = self.cli_authenticated(commands).await == Some(true);
            let detail = if logout {
                "Authenticated via ANTHROPIC_API_KEY environment variable and local Claude Code credentials. Logout clears the local Claude Code credentials."
            } else {
                "Authenticated via ANTHROPIC_API_KEY environment variable. Manage the key directly to change access."
            };
            return status(false, logout, Some(true), detail.into());
        }
        let (cli, probe) = tokio::join!(self.cli_authenticated(commands), self.spawn_initialized());
        let (login, acp_logout) = match &probe {
            Ok((_, _, initialized)) => (
                initialized["authMethods"]
                    .as_array()
                    .is_some_and(|methods| !methods.is_empty()),
                initialized["agentCapabilities"]["auth"]["logout"]
                    .as_bool()
                    .unwrap_or(false),
            ),
            Err(_) => (false, false),
        };
        let codex_file =
            provider_type == "codex" && !self.has_custom_home() && codex_auth_file_present();
        let mut authenticated = match provider_type.as_str() {
            "codex" if self.account.is_some() => cli.or(hint),
            "codex" => Some(cli == Some(true) || codex_file),
            "claude-code" if self.account.is_some() => cli.or(hint),
            "claude-code" => cli.or(Some(self.credential_present("ANTHROPIC_API_KEY"))),
            _ => cli.or(hint),
        };
        let detail = match probe {
            Err(error) => format!("Unable to start {}: {error}", self.name),
            Ok((mut transport, _events, initialized)) => {
                if authenticated.is_none() {
                    authenticated = models::probe_session_auth(
                        &mut transport,
                        &initialized,
                        self.account.is_some(),
                    )
                    .await;
                }
                transport.shutdown().await;
                acp_auth_detail(&self.name, authenticated)
            }
        };
        let logout = if provider_type == "codex" {
            cli == Some(true) || codex_file
        } else {
            authenticated == Some(true)
                && (acp_logout || matches!(provider_type.as_str(), "claude-code"))
        };
        status(login, logout, authenticated, detail)
    }

    pub fn provider(&self) -> &AcpProvider {
        &self.provider
    }

    fn info_with(&self, available: bool, reason: Option<String>) -> Value {
        let config = &self.provider.config;
        json!({
            "id": config.id,
            "providerType": config.provider_type,
            "name": self.name,
            "description": self.description,
            "available": available,
            "unavailableReason": reason,
            "modes": self.modes,
        })
    }
}

const AUTH_DETAIL: &str = "Auth is managed by the ACP agent.";

fn acp_auth_detail(name: &str, authenticated: Option<bool>) -> String {
    match authenticated {
        Some(true) => {
            format!("{name} credentials are configured. Login and logout are managed through ACP.")
        }
        Some(false) => format!(
            "{name} credentials are not configured. Login and logout are managed through ACP."
        ),
        None => format!("{name} authentication is managed through ACP."),
    }
}

/// `CODEX_HOME/auth.json`, else `~/.codex/auth.json`, as in the Node `getCodexAuthPaths`.
fn codex_auth_paths() -> Vec<PathBuf> {
    if let Some(home) = std::env::var_os("CODEX_HOME").filter(|h| !h.is_empty()) {
        return vec![PathBuf::from(home).join("auth.json")];
    }
    let mut paths: Vec<PathBuf> = Vec::new();
    for home in ["HOME", "USERPROFILE"]
        .into_iter()
        .filter_map(std::env::var_os)
        .filter(|h| !h.is_empty())
    {
        let path = PathBuf::from(home).join(".codex").join("auth.json");
        if !paths.contains(&path) {
            paths.push(path);
        }
    }
    paths
}

/// Node `getAntigravityAuthPaths` without a configured env.
fn antigravity_auth_paths() -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = Vec::new();
    for home in ["HOME", "USERPROFILE"]
        .into_iter()
        .filter_map(std::env::var_os)
        .filter(|h| !h.is_empty())
    {
        let path = PathBuf::from(home)
            .join(".gemini")
            .join("antigravity-cli")
            .join("antigravity-oauth-token");
        if !paths.contains(&path) {
            paths.push(path);
        }
    }
    paths
}

/// The first readable, parseable auth file decides, like the Node `checkCodexAuthFile`.
fn codex_auth_file_present() -> bool {
    let Some(auth) = codex_auth_paths()
        .into_iter()
        .find_map(|path| serde_json::from_slice::<Value>(&std::fs::read(path).ok()?).ok())
    else {
        return false;
    };
    let truthy = |value: &Value| match value {
        Value::String(text) => !text.is_empty(),
        Value::Null | Value::Bool(false) => false,
        Value::Number(number) => number.as_f64() != Some(0.0),
        _ => true,
    };
    truthy(&auth["OPENAI_API_KEY"]) || truthy(&auth["tokens"]["access_token"])
}

impl ProviderAdapter for AcpAdapter {
    fn id(&self) -> &str {
        &self.provider.config.id
    }

    fn execution_node_id(&self) -> Option<&str> {
        self.provider.config.execution_node_id.as_deref()
    }
    fn info(&self) -> Value {
        self.info_with(false, None)
    }

    fn get_auth_status(&self) -> Option<ProviderFuture<'_, ProviderAuthStatus>> {
        if self.auth_enabled {
            let probe = self.auth_probe.as_ref()?;
            return Some(Box::pin(async move {
                let mut cached = probe.cached.lock().await;
                if let Some(status) = probe.vibe_status() {
                    return Ok(status);
                }
                if let Some((status, expires_at)) = cached.as_ref()
                    && *expires_at > Instant::now()
                {
                    return Ok(status.clone());
                }
                let status = self.compute_auth_status(probe).await;
                *cached = Some((
                    status.clone(),
                    Instant::now() + Duration::from_millis(AUTH_STATUS_TTL_MS),
                ));
                Ok(status)
            }));
        }
        Some(Box::pin(async {
            Ok(ProviderAuthStatus {
                capabilities: NO_PROVIDER_AUTH,
                authenticated: None,
                detail: Some(AUTH_DETAIL.into()),
                username: None,
                login_error: None,
            })
        }))
    }

    fn picker_auth_status(&self) -> Option<ProviderFuture<'_, ProviderAuthStatus>> {
        if !self.auth_enabled {
            return self.get_auth_status();
        }
        let probe = self.auth_probe.as_ref()?;
        if let Some(status) = probe.vibe_status() {
            return Some(Box::pin(async move { Ok(status) }));
        }
        let cached = probe.cached.try_lock().ok()?;
        if let Some((status, expires_at)) = cached.as_ref()
            && *expires_at > Instant::now()
        {
            let status = status.clone();
            return Some(Box::pin(async move { Ok(status) }));
        }
        drop(cached);
        let adapter = self.clone();
        let probe = probe.clone();
        tokio::spawn(async move {
            let Ok(mut cached) = probe.cached.try_lock() else {
                return;
            };
            if cached
                .as_ref()
                .is_some_and(|(_, expires_at)| *expires_at > Instant::now())
            {
                return;
            }
            let status = adapter.compute_auth_status(&probe).await;
            *cached = Some((
                status,
                Instant::now() + Duration::from_millis(AUTH_STATUS_TTL_MS),
            ));
        });
        None
    }

    fn auth_login(&self, user: &str) -> Option<ProviderFuture<'_, AuthResult>> {
        if self.auth_enabled {
            let probe = self.auth_probe.clone()?;
            let owner = user.to_string();
            return Some(Box::pin(self.start_login(probe, owner)));
        }
        Some(Box::pin(async {
            Ok(unsupported_login(self.id(), AUTH_DETAIL))
        }))
    }

    fn auth_logout(&self) -> Option<ProviderFuture<'_, AuthResult>> {
        if self.auth_enabled {
            let probe = self.auth_probe.clone()?;
            return Some(Box::pin(async move { Ok(self.logout(probe).await) }));
        }
        Some(Box::pin(async {
            Ok(unsupported_logout(self.id(), AUTH_DETAIL))
        }))
    }

    /// Node `sendLoginInput`: only a running CLI login reads a submitted code.
    fn forward_login_input(&self, user: &str, input: &str) -> bool {
        let Some(probe) = &self.auth_probe else {
            return false;
        };
        let login = probe.login.lock().unwrap();
        match login.as_ref() {
            Some((_, LoginProcess::Cli { owner, child }))
                if owner == user && child.is_running() =>
            {
                child
                    .try_write_input(format!("{}\n", input.trim()).as_bytes())
                    .is_ok()
            }
            _ => false,
        }
    }

    fn catalogue_models(&self) -> BoxFuture<'static, Result<Vec<Value>, String>> {
        let adapter = self.clone();
        Box::pin(async move { adapter.discover_models().await })
    }

    fn dispose(&self) -> BoxFuture<'static, Result<(), String>> {
        self.models.reset();
        if let Some(probe) = &self.auth_probe {
            probe.kill_login();
        }
        let scope = self.account.clone();
        Box::pin(async move {
            if let Some(scope) = scope {
                scope.quiesce().await?;
            }
            Ok(())
        })
    }

    fn invalidate_catalogue(&self) {
        self.models.reset();
    }

    fn acp_launch(&self) -> Option<AcpLaunch> {
        self.provider.ensure_local().ok()?;
        Some(AcpLaunch {
            account: self.account.clone(),
            config: self.provider.config.clone(),
            env: self.env.clone(),
        })
    }

    /// Only a failure to spawn the binary counts as missing; a non-zero `--version` exit or a
    /// timeout still means the command exists (npx may be downloading the adapter).
    fn check_availability(&self) -> BoxFuture<'static, Result<(), String>> {
        if let Some(scope) = self.account.clone() {
            let executable = self.provider.config.command.clone();
            return Box::pin(async move { scope.available(&executable).await });
        }
        let node_error = self.provider.ensure_local().err();
        let overrides = self.env.clone();
        let command = self
            .availability_command
            .clone()
            .unwrap_or_else(|| self.provider.config.command.clone());
        Box::pin(async move {
            if let Some(error) = node_error {
                return Err(error);
            }
            let env = build_child_env(
                &std::env::vars().collect::<BTreeMap<_, _>>(),
                &overrides,
                STRIPPED_ENV_VARS,
            );
            let mut probe = Command::new(&command);
            probe
                .arg("--version")
                .env_clear()
                .envs(env)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .kill_on_drop(true);
            match tokio::time::timeout(AVAILABILITY_PROBE_TIMEOUT, probe.status()).await {
                Ok(Err(error))
                    if error.kind() == std::io::ErrorKind::NotFound && command != "npx" =>
                {
                    Err(format!("ACP provider command not found: {command}"))
                }
                _ => Ok(()),
            }
        })
    }
}

/// Registers every definition whose id is not already taken.
pub fn register_all(
    registry: &ProviderRegistry,
    definitions: Vec<AcpDefinition>,
    auth_commands: Option<&AuthCommandPool>,
) {
    for definition in definitions {
        if registry.get(&definition.config.id).is_none() {
            let adapter = AcpAdapter::new(definition);
            let adapter = match auth_commands {
                Some(commands) => adapter.with_auth_commands(commands.clone()),
                None => adapter,
            };
            registry.register(Arc::new(adapter));
        }
    }
}

/// Registers only auth-disabled definitions (`auth: false`), matching the
/// TypeScript gateway (`if (acpProvider.auth === false)`). Auth-required
/// providers are exposed only once a user connects their own account.
pub fn register_authless(
    registry: &ProviderRegistry,
    definitions: Vec<AcpDefinition>,
    auth_commands: Option<&AuthCommandPool>,
) {
    register_all(
        registry,
        definitions
            .into_iter()
            .filter(|definition| !definition.auth_enabled)
            .collect(),
        auth_commands,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_cover_the_four_builtin_agents() {
        let ids: Vec<_> = default_definitions()
            .into_iter()
            .map(|d| d.config.id)
            .collect();
        assert_eq!(ids, ["codex", "claude-code", "pi", "muse"]);
    }

    #[test]
    fn env_definitions_filter_invalid_and_fall_back_on_garbage() {
        let parsed = definitions_from_env(Some(
            r#"[{"id":"x","command":"x-bin","args":["a"]},{"id":"bad"},7]"#,
        ));
        assert!(definitions_from_env(Some(r#"[{"id":"  ","command":"x"},{"id":"m","command":""},{"id":"m","command":"x","env":{"bad=key":"x"}}]"#)).is_empty());
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].config.args, ["a"]);
        assert_eq!(parsed[0].config.provider_type, "x");
        assert_eq!(definitions_from_env(Some("{nope")).len(), 4);
        assert_eq!(definitions_from_env(Some("  ")).len(), 4);
    }

    #[tokio::test]
    async fn missing_binary_is_unavailable_but_npx_is_not_probed_strictly() {
        let mut def = default_definitions().remove(0);
        def.config.command = "definitely-not-installed-jait".into();
        let missing = AcpAdapter::new(def);
        assert!(
            missing
                .check_availability()
                .await
                .unwrap_err()
                .contains("definitely-not-installed-jait")
        );
        let mut remote = default_definitions().remove(0);
        remote.config.execution_node_id = Some("laptop".into());
        assert!(AcpAdapter::new(remote).check_availability().await.is_err());
    }

    #[test]
    fn register_all_keeps_existing_ids() {
        let registry = ProviderRegistry::default();
        register_all(&registry, default_definitions(), None);
        register_all(&registry, default_definitions(), None);
        assert_eq!(registry.list().len(), 4);
    }

    #[test]
    fn register_authless_omits_auth_required_providers() {
        let registry = ProviderRegistry::default();
        register_authless(&registry, default_definitions(), None);
        let ids: Vec<_> = registry
            .list()
            .into_iter()
            .map(|p| p.id().to_owned())
            .collect();
        assert_eq!(ids, ["pi"]);
    }

    #[test]
    fn account_definitions_merge_registry_and_fallbacks() {
        let merged = account_definitions_from_env(
            Some(
                r#"[{"id":"antigravity-acp","name":"Antigravity","command":"npx","registry":{"id":"antigravity","icon":"https://example.test/icon.svg"}}]"#,
            ),
            &default_definitions(),
        );
        let ids: Vec<_> = merged.iter().map(|d| d.config.id.as_str()).collect();
        assert_eq!(
            ids,
            ["antigravity-acp", "codex", "claude-code", "pi", "muse"]
        );
        assert_eq!(merged[0].registry["icon"], "https://example.test/icon.svg");
    }
}
