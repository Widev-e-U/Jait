//! Production host for local provider CLI updates.
use super::command::{CommandPool, CommandSpec};
use crate::services::provider_updates::{
    CHECK_INTERVAL_MS, CancelTimer, CommandOutput, CommandRequest, ProviderUpdateService,
    RegistryRequest, RegistryResponse, UpdateError, UpdateHost, resolve_command_path,
};
use futures_util::{FutureExt, future::BoxFuture};
use std::{
    collections::HashMap, net::Ipv4Addr, num::NonZeroU16, path::Path, sync::Arc, time::Duration,
};

const MAX_REGISTRY_RESPONSE: usize = 1024 * 1024;
const REGISTRY: &str = "https://registry.npmjs.org";

pub(super) fn background_checks_enabled() -> bool {
    if std::env::var_os("JAIT_RUST_PROVIDER_REGISTRY_TEST_ORIGIN").is_some() {
        return true;
    }
    if std::env::var("JAIT_DISABLE_PROVIDER_UPDATE_CHECKS")
        .is_ok_and(|value| value == "1" || value.eq_ignore_ascii_case("true"))
    {
        return false;
    }
    if std::env::var("NODE_ENV").is_ok_and(|value| value == "test")
        || std::env::var("VITEST").is_ok_and(|value| value == "true")
    {
        return false;
    }
    true
}

pub(super) fn local_service() -> Result<Option<ProviderUpdateService>, String> {
    if !cfg!(unix) {
        return Ok(None);
    }
    let mut client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .redirect(reqwest::redirect::Policy::none());
    let registry = match std::env::var("JAIT_RUST_PROVIDER_REGISTRY_TEST_ORIGIN") {
        Ok(value) => {
            let url = reqwest::Url::parse(&value).map_err(|error| error.to_string())?;
            if url.scheme() != "http"
                || !url
                    .host_str()
                    .and_then(|host| host.parse::<Ipv4Addr>().ok())
                    .is_some_and(|ip| ip.is_loopback())
                || !url.username().is_empty()
                || url.password().is_some()
                || url.path() != "/"
                || url.query().is_some()
                || url.fragment().is_some()
            {
                return Err("Provider test registry must be a loopback HTTP origin".into());
            }
            client = client.no_proxy();
            url.origin().ascii_serialization()
        }
        Err(_) => REGISTRY.into(),
    };
    let environment: HashMap<String, String> = [
        "PATH",
        "HOME",
        "USER",
        "LOGNAME",
        "LANG",
        "LC_ALL",
        "TMPDIR",
        "NPM_CONFIG_PREFIX",
        "npm_config_prefix",
        "NPM_CONFIG_USERCONFIG",
        "npm_config_userconfig",
    ]
    .into_iter()
    .filter_map(|name| std::env::var(name).ok().map(|value| (name.into(), value)))
    .collect();
    let path = environment.get("PATH").cloned().unwrap_or_default();
    let interval_ms = std::env::var("JAIT_PROVIDER_UPDATE_CHECK_INTERVAL_MS")
        .ok()
        .and_then(|value| value.parse::<f64>().ok())
        .filter(|value| value.is_finite() && *value >= 50.0)
        .unwrap_or(CHECK_INTERVAL_MS);
    Ok(Some(ProviderUpdateService::new(
        Arc::new(LocalUpdateHost {
            client: client.build().map_err(|error| error.to_string())?,
            registry,
            path,
            checks: CommandPool::isolated(NonZeroU16::new(4).unwrap(), environment.clone()),
            installs: CommandPool::isolated(NonZeroU16::MIN, environment),
        }),
        interval_ms,
    )))
}

struct LocalUpdateHost {
    client: reqwest::Client,
    registry: String,
    path: String,
    checks: CommandPool,
    installs: CommandPool,
}

impl UpdateHost for LocalUpdateHost {
    fn exec(
        &self,
        request: CommandRequest,
    ) -> BoxFuture<'static, Result<CommandOutput, UpdateError>> {
        let pool = if request.args == ["--version"] {
            &self.checks
        } else {
            &self.installs
        }
        .clone();
        async move {
            let output = pool
                .run(&CommandSpec {
                    program: request.command,
                    args: request.args,
                    timeout_ms: request.timeout,
                    max_buffer: request.max_buffer,
                })
                .await
                .map_err(|error| UpdateError::new(error.message))?;
            Ok(CommandOutput {
                stdout: output.stdout,
                stderr: output.stderr,
            })
        }
        .boxed()
    }

    fn fetch(
        &self,
        request: RegistryRequest,
    ) -> BoxFuture<'static, Result<RegistryResponse, UpdateError>> {
        let Some(path) = request.url.strip_prefix(REGISTRY) else {
            return async { Err(UpdateError::new("Invalid provider registry URL")) }.boxed();
        };
        let command = match path {
            "/%40openai%2Fcodex/latest" => Some("codex"),
            "/%40anthropic-ai%2Fclaude-code/latest" => Some("claude"),
            _ => None,
        };
        if let Some(command) = command
            && self.resolve_path(command).ok().flatten().is_none()
        {
            return async { Err(UpdateError::new("Provider CLI is not installed")) }.boxed();
        }
        let fetch = self
            .client
            .get(format!("{}{path}", self.registry))
            .timeout(Duration::from_millis(request.timeout));
        let fetch = request
            .headers
            .into_iter()
            .fold(fetch, |builder, (key, val)| builder.header(key, val));
        async move {
            let mut response = fetch.send().await.map_err(registry_error)?;
            Ok(RegistryResponse {
                status: response.status().as_u16(),
                json: async move {
                    let mut bytes = Vec::new();
                    while let Some(chunk) = response.chunk().await.map_err(registry_error)? {
                        if chunk.len() > MAX_REGISTRY_RESPONSE - bytes.len() {
                            return Err(UpdateError::new(
                                "Provider registry response is too large",
                            ));
                        }
                        bytes.extend_from_slice(&chunk);
                    }
                    serde_json::from_slice(&bytes)
                        .map_err(|_| UpdateError::new("Invalid provider registry response"))
                }
                .boxed(),
            })
        }
        .boxed()
    }

    fn resolve_path(&self, command: &str) -> Result<Option<String>, UpdateError> {
        Ok(resolve_command_path(
            command,
            &self.path,
            false,
            |dir, name| Path::new(dir).join(name).to_string_lossy().into_owned(),
            executable_realpath,
        ))
    }

    fn now(&self) -> i64 {
        chrono::Utc::now().timestamp_millis()
    }

    fn spawn(&self, task: BoxFuture<'static, ()>) {
        tokio::spawn(task);
    }

    fn interval(&self, millis: f64, callback: Arc<dyn Fn() + Send + Sync>) -> CancelTimer {
        let task = tokio::spawn(async move {
            let mut timer = tokio::time::interval(Duration::from_millis(millis as u64));
            timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            timer.tick().await;
            loop {
                timer.tick().await;
                callback();
            }
        });
        Box::new(move || task.abort())
    }

    fn windows(&self) -> bool {
        false
    }
}

fn registry_error(error: reqwest::Error) -> UpdateError {
    UpdateError::new(error.without_url().to_string())
}

fn executable_realpath(path: &str) -> Result<String, UpdateError> {
    let path = Path::new(path);
    #[cfg(unix)]
    {
        use std::{ffi::CString, os::unix::ffi::OsStrExt};
        let arg = CString::new(path.as_os_str().as_bytes())
            .map_err(|_| UpdateError::new("Invalid executable path"))?;
        // SAFETY: CString is NUL terminated and remains alive during access().
        if unsafe { libc::access(arg.as_ptr(), libc::X_OK) } != 0 || !path.is_file() {
            return Err(UpdateError::new("Executable is unavailable"));
        }
    }
    path.canonicalize()
        .map(|path| path.to_string_lossy().into_owned())
        .map_err(|error| UpdateError::new(error.to_string()))
}
