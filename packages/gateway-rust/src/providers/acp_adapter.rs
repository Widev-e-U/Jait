//! Registry-facing view of ACP providers: identity, availability probing and the built-in
//! definitions. Session transport and execution stay in `acp_provider`.

use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use futures_util::future::BoxFuture;
use serde_json::{Value, json};
use tokio::process::Command;

use super::{
    acp_provider::{
        AUTH_STATUS_TTL_MS, AcpProvider, AcpProviderConfig, AcpTransport, PROTOCOL_VERSION,
        STRIPPED_ENV_VARS, acp_probe_timeout_ms, build_child_env, probe_timeout_message,
        with_timeout,
    },
    contracts::{ProviderAuthStatus, ProviderFuture},
    provider_auth::{
        AuthCommandOptions, AuthCommandPool, AuthResult, NO_PROVIDER_AUTH,
        ProviderAuthCapabilities, unsupported_login, unsupported_logout,
    },
    registry::{ProviderAdapter, ProviderRegistry},
};

const AVAILABILITY_PROBE_TIMEOUT: Duration = Duration::from_secs(5);

/// Display metadata and probe command that `AcpProviderConfig` does not carry.
#[derive(Clone, Debug)]
pub struct AcpDefinition {
    pub config: AcpProviderConfig,
    pub name: String,
    pub description: String,
    pub availability_command: Option<String>,
    pub auth_enabled: bool,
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

/// `JAIT_ACP_PROVIDERS` is a JSON array like the Node gateway's; malformed input falls back to defaults.
pub fn definitions_from_env(raw: Option<&str>) -> Vec<AcpDefinition> {
    let Some(raw) = raw.map(str::trim).filter(|r| !r.is_empty()) else {
        return default_definitions();
    };
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(raw) else {
        return default_definitions();
    };
    items
        .iter()
        .filter_map(|item| {
            let id = item.get("id")?.as_str()?;
            let command = item.get("command")?.as_str()?;
            let text = |key: &str| item.get(key).and_then(Value::as_str);
            Some(AcpDefinition {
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
            })
        })
        .collect()
}

pub struct AcpAdapter {
    provider: AcpProvider,
    name: String,
    description: String,
    availability_command: Option<String>,
    auth_enabled: bool,
    /// Present only when the composition root supplies auth-process capacity.
    auth_probe: Option<AuthProbe>,
}

/// Probes for ACP-managed auth status; serialized so concurrent callers share one probe.
struct AuthProbe {
    commands: AuthCommandPool,
    cached: tokio::sync::Mutex<Option<(ProviderAuthStatus, Instant)>>,
}

impl AcpAdapter {
    pub fn new(definition: AcpDefinition) -> Self {
        Self {
            provider: AcpProvider::new(definition.config),
            name: definition.name,
            description: definition.description,
            availability_command: definition.availability_command,
            auth_enabled: definition.auth_enabled,
            auth_probe: None,
        }
    }

    /// Enables native auth-status probing (ACP `initialize` plus provider CLI status).
    pub fn with_auth_commands(mut self, commands: AuthCommandPool) -> Self {
        self.auth_probe = Some(AuthProbe {
            commands,
            cached: tokio::sync::Mutex::new(None),
        });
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
        let mut options = AuthCommandOptions::new(self.id(), command);
        options.args = args.iter().map(|arg| arg.to_string()).collect();
        options.unset_env = STRIPPED_ENV_VARS.iter().map(|v| v.to_string()).collect();
        options.timeout = Some(Duration::from_secs(10));
        Some(commands.run_auth_command(options).await.ok)
    }

    /// Spawns the agent, reads its `initialize` response and shuts it down.
    async fn probe_initialize(&self) -> Result<Value, String> {
        self.provider.ensure_local()?;
        let inherited: BTreeMap<String, String> = std::env::vars().collect();
        let env = build_child_env(&inherited, &[], STRIPPED_ENV_VARS);
        let (mut transport, _events, _) =
            AcpTransport::spawn(&self.provider.config, ".", &env).map_err(|e| e.to_string())?;
        let initialized = with_timeout(
            transport.request(
                "initialize",
                json!({
                    "protocolVersion": PROTOCOL_VERSION,
                    "clientInfo": { "name": "Jait", "version": "0.1" },
                    "clientCapabilities": {
                        "auth": { "terminal": true },
                        "fs": { "readTextFile": false, "writeTextFile": false },
                        "terminal": false,
                    },
                }),
            ),
            Duration::from_millis(acp_probe_timeout_ms()),
            &probe_timeout_message(),
        )
        .await;
        transport.shutdown().await;
        match initialized {
            Ok(Ok(value)) => Ok(value),
            Ok(Err(error)) | Err(error) => Err(error.to_string()),
        }
    }

    /// Mirrors the Node `AcpProvider._computeAuthStatus` decision table.
    async fn compute_auth_status(&self, commands: &AuthCommandPool) -> ProviderAuthStatus {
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
        };
        if provider_type == "claude-code" && environment_credential("ANTHROPIC_API_KEY") {
            let logout = self.cli_authenticated(commands).await == Some(true);
            let detail = if logout {
                "Authenticated via ANTHROPIC_API_KEY environment variable and local Claude Code credentials. Logout clears the local Claude Code credentials."
            } else {
                "Authenticated via ANTHROPIC_API_KEY environment variable. Manage the key directly to change access."
            };
            return status(false, logout, Some(true), detail.into());
        }
        let cli = self.cli_authenticated(commands).await;
        let probe = self.probe_initialize().await;
        let (login, acp_logout) = match &probe {
            Ok(initialized) => (
                initialized["authMethods"]
                    .as_array()
                    .is_some_and(|methods| !methods.is_empty()),
                initialized["agentCapabilities"]["auth"]["logout"]
                    .as_bool()
                    .unwrap_or(false),
            ),
            Err(_) => (false, false),
        };
        let codex_file = provider_type == "codex" && codex_auth_file_present();
        let authenticated = match provider_type.as_str() {
            "codex" => Some(cli == Some(true) || codex_file),
            "claude-code" => cli.or(Some(environment_credential("ANTHROPIC_API_KEY"))),
            _ => cli,
        };
        let logout = if provider_type == "codex" {
            cli == Some(true) || codex_file
        } else {
            authenticated == Some(true)
                && (acp_logout || matches!(provider_type.as_str(), "claude-code"))
        };
        let detail = match &probe {
            Err(error) => format!("Unable to start {}: {error}", self.name),
            Ok(_) => acp_auth_detail(&self.name, authenticated),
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
            "modes": ["full-access", "supervised"],
        })
    }
}

const AUTH_DETAIL: &str = "Auth is managed by the ACP agent.";

fn environment_credential(name: &str) -> bool {
    std::env::var(name).is_ok_and(|value| !value.trim().is_empty())
}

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

    fn info(&self) -> Value {
        self.info_with(false, None)
    }

    fn get_auth_status(&self) -> Option<ProviderFuture<'_, ProviderAuthStatus>> {
        if self.auth_enabled {
            let probe = self.auth_probe.as_ref()?;
            return Some(Box::pin(async move {
                let mut cached = probe.cached.lock().await;
                if let Some((status, expires_at)) = cached.as_ref()
                    && *expires_at > Instant::now()
                {
                    return Ok(status.clone());
                }
                let status = self.compute_auth_status(&probe.commands).await;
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
            })
        }))
    }

    fn auth_login(&self) -> Option<ProviderFuture<'_, AuthResult>> {
        if self.auth_enabled {
            return None;
        }
        Some(Box::pin(async {
            Ok(unsupported_login(self.id(), AUTH_DETAIL))
        }))
    }

    fn auth_logout(&self) -> Option<ProviderFuture<'_, AuthResult>> {
        if self.auth_enabled {
            return None;
        }
        Some(Box::pin(async {
            Ok(unsupported_logout(self.id(), AUTH_DETAIL))
        }))
    }

    /// Only a failure to spawn the binary counts as missing; a non-zero `--version` exit or a
    /// timeout still means the command exists (npx may be downloading the adapter).
    fn check_availability(&self) -> BoxFuture<'static, Result<(), String>> {
        let node_error = self.provider.ensure_local().err();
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
                &[],
                STRIPPED_ENV_VARS,
            );
            let mut probe = Command::new(&command);
            probe
                .arg("--version")
                .env_clear()
                .envs(env)
                .kill_on_drop(true);
            match tokio::time::timeout(AVAILABILITY_PROBE_TIMEOUT, probe.output()).await {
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
}
