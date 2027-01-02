//! Provider quota parsing and read-only requests. Process and HTTP dependencies are explicit.
use super::ollama_device_auth::{
    OllamaAuthError, OllamaAuthRequest, OllamaAuthTransport, OllamaCloudAccount, OllamaDeviceAuth,
};
use super::subscription_usage_fetchers::js_date_parse;
use crate::{
    providers::{
        account_process::{AccountChild, AccountScope, Guard, Prepared},
        provider_isolation::AgentIsolationKind,
    },
    text::js_trim,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    borrow::Cow,
    process::{ExitStatus, Stdio},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, Command},
};

fn object(value: &Value) -> bool {
    value.is_object() || value.is_array()
}
fn nullish(value: Option<&Value>) -> bool {
    value.is_none_or(Value::is_null)
}
fn optional(value: &Value, key: &str, check: impl Fn(&Value) -> bool) -> bool {
    nullish(value.get(key)) || check(&value[key])
}
fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(v) => *v,
        Value::String(v) => !v.is_empty(),
        Value::Number(v) => v.as_f64().is_some_and(|v| v != 0.0),
        _ => true,
    }
}
fn values(value: &Value) -> Vec<&Value> {
    match value {
        Value::Array(values) => values.iter().collect(),
        Value::Object(values) => {
            let mut keys: Vec<_> = values.keys().collect();
            let index = |key: &&String| {
                key.parse::<u32>()
                    .ok()
                    .filter(|n| *n != u32::MAX && n.to_string() == **key)
            };
            keys.sort_by_key(|key| index(key).map_or((1, 0), |n| (0, n)));
            keys.into_iter().map(|key| &values[key]).collect()
        }
        _ => vec![],
    }
}
fn window(value: &Value) -> bool {
    object(value)
        && value["usedPercent"].is_number()
        && optional(value, "windowDurationMins", Value::is_number)
        && optional(value, "resetsAt", Value::is_number)
}
fn snapshot(value: &Value) -> bool {
    object(value) && optional(value, "primary", window) && optional(value, "secondary", window)
}
fn credit(value: &Value) -> bool {
    object(value)
        && optional(value, "grantedAt", Value::is_number)
        && optional(value, "expiresAt", Value::is_number)
}
fn credits(value: &Value) -> bool {
    object(value)
        && optional(value, "availableCount", Value::is_number)
        && optional(value, "credits", |v| {
            v.as_array().is_some_and(|values| values.iter().all(credit))
        })
}
pub fn is_codex_rate_limits_response(value: &Value) -> bool {
    object(value)
        && snapshot(&value["rateLimits"])
        && optional(value, "ordinaryUsageAllowed", Value::is_boolean)
        && optional(value, "rateLimitResetCredits", credits)
        && optional(value, "rateLimitsByLimitId", |v| {
            object(v) && values(v).into_iter().all(snapshot)
        })
}
fn spread(value: &Value) -> serde_json::Map<String, Value> {
    match value {
        Value::Object(v) => v.clone(),
        Value::Array(v) => v
            .iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), v.clone()))
            .collect(),
        _ => serde_json::Map::new(),
    }
}
/// Borrowed means the original response identity is retained, as in the reference.
pub fn normalize_codex_rate_limits(response: &Value) -> Result<Cow<'_, Value>, String> {
    if !is_codex_rate_limits_response(response) {
        return Err("Codex returned an unexpected usage response".into());
    }
    let root = &response["rateLimits"];
    if truthy(&root["primary"]) || truthy(&root["secondary"]) {
        return Ok(Cow::Borrowed(response));
    }
    let by_id = &response["rateLimitsByLimitId"];
    let candidate = std::iter::once(&by_id["codex"])
        .chain(values(by_id))
        .find(|v| truthy(&v["primary"]) || truthy(&v["secondary"]));
    let Some(candidate) = candidate else {
        return Ok(Cow::Borrowed(response));
    };
    let mut promoted = spread(root);
    promoted.extend(spread(candidate));
    for key in [
        "planType",
        "credits",
        "rateLimitReachedType",
        "spendControlReached",
    ] {
        match root
            .get(key)
            .filter(|v| !v.is_null())
            .or_else(|| candidate.get(key))
        {
            Some(value) => {
                promoted.insert(key.into(), value.clone());
            }
            None => {
                promoted.remove(key);
            }
        }
    }
    let mut result = spread(response);
    result.insert("rateLimits".into(), Value::Object(promoted));
    Ok(Cow::Owned(Value::Object(result)))
}
fn usage_limit(value: &Value) -> bool {
    object(value) && value["usage"].is_number() && value["models"].is_array()
}
pub fn is_ollama_quota_usage_response(value: &Value) -> bool {
    if !object(value) || !value["limits"].is_object() {
        return false;
    }
    let limits = &value["limits"];
    let names = ["session", "weekly", "monthly"];
    names.iter().any(|name| usage_limit(&limits[*name]))
        && names
            .iter()
            .all(|name| limits.get(*name).is_none_or(usage_limit))
}
fn count(value: &Value) -> bool {
    value
        .as_f64()
        .is_some_and(|n| (0.0..=9_007_199_254_740_991.0).contains(&n) && n.fract() == 0.0)
}
fn date_range(value: &Value) -> bool {
    match (
        value["from"].as_str().and_then(js_date_parse),
        value["until"].as_str().and_then(js_date_parse),
    ) {
        (Some(from), Some(until)) => from <= until,
        _ => false,
    }
}
pub fn is_ollama_usage_response(value: &Value) -> bool {
    if !object(value) {
        return false;
    }
    if is_ollama_quota_usage_response(value) {
        return true;
    }
    value.get("totals").is_some()
        && ["range", "scope", "granularity"]
            .iter()
            .all(|key| value[*key].is_string())
        && date_range(value)
        && count(&value["totals"]["request_count"])
        && value["buckets"].as_array().is_some_and(|buckets| {
            buckets.iter().all(|bucket| {
                date_range(bucket)
                    && count(&bucket["request_count"])
                    && bucket.get("partial").is_none_or(Value::is_boolean)
            })
        })
}
fn base_url(base: &str) -> &str {
    let base = js_trim(base);
    if base.is_empty() {
        "https://ollama.com"
    } else {
        base
    }
    .trim_end_matches('/')
}
pub async fn fetch_ollama_usage_from(
    transport: &dyn OllamaAuthTransport,
    base: &str,
    api_key: Option<&str>,
    timeout_ms: u64,
) -> Result<Value, OllamaAuthError> {
    request_ollama_usage(transport, base, api_key, timeout_ms, false).await
}

async fn request_ollama_usage(
    transport: &dyn OllamaAuthTransport,
    base: &str,
    api_key: Option<&str>,
    timeout_ms: u64,
    reject_redirects: bool,
) -> Result<Value, OllamaAuthError> {
    let response = transport
        .send(OllamaAuthRequest {
            url: format!("{}/api/usage", base_url(base)),
            method: "GET",
            authorization: api_key
                .filter(|v| !v.is_empty())
                .map(|v| format!("Bearer {v}")),
            accept: None,
            reject_redirects,
            timeout_ms,
        })
        .await?;
    if response.status == 429 {
        return Err(OllamaAuthError::rate_limited(
            response.retry_after.as_deref(),
        ));
    }
    if !(200..300).contains(&response.status) {
        return Err(OllamaAuthError::usage(
            format!("Ollama usage request failed ({})", response.status),
            response.status,
        ));
    }
    let body = response.body?;
    if !is_ollama_usage_response(&body) {
        return Err(OllamaAuthError::plain(
            "Ollama returned an unexpected usage response",
        ));
    }
    Ok(body)
}
pub async fn fetch_ollama_usage(
    transport: &dyn OllamaAuthTransport,
    api_key: &str,
    timeout_ms: u64,
) -> Result<Value, OllamaAuthError> {
    let result = request_ollama_usage(
        transport,
        "https://ollama.com",
        Some(api_key),
        timeout_ms,
        true,
    )
    .await;
    match result {
        Err(error) if matches!(error.status, Some(404 | 405)) => {
            // Some connections expose subscription limits only through the
            // balance endpoint. Never send a key to a configured daemon URL.
            fetch_ollama_balance(transport, Some(api_key), None, timeout_ms).await
        }
        other => other,
    }
}

pub(crate) async fn fetch_ollama_balance(
    transport: &dyn OllamaAuthTransport,
    key: Option<&str>,
    daemon: Option<&str>,
    timeout_ms: u64,
) -> Result<Value, OllamaAuthError> {
    let (base, authorization) = match (key, daemon) {
        (Some(key), None) => ("https://ollama.com", Some(format!("Bearer {key}"))),
        (None, Some(url)) => (base_url(url), None),
        _ => return Err(OllamaAuthError::plain("Invalid Ollama connection")),
    };
    let response = transport
        .send(OllamaAuthRequest {
            url: format!("{base}/api/balance"),
            method: "GET",
            authorization,
            accept: Some("application/json"),
            reject_redirects: true,
            timeout_ms,
        })
        .await?;
    if response.status == 429 {
        return Err(OllamaAuthError::rate_limited(
            response.retry_after.as_deref(),
        ));
    }
    if !(200..300).contains(&response.status) {
        return Err(OllamaAuthError::usage(
            format!("Ollama balance request failed ({})", response.status),
            response.status,
        ));
    }
    OllamaDeviceAuth::parse_balance(&response.body?)
}

/// Validate a draft key at the fixed Ollama Cloud origin before it may be stored.
pub async fn verify_ollama_usage_key(
    transport: &dyn OllamaAuthTransport,
    api_key: &str,
) -> Result<(), OllamaAuthError> {
    fetch_ollama_usage(transport, api_key, 10_000)
        .await
        .map(|_| ())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OllamaAccountProbe {
    pub reachable: bool,
    pub account: Option<OllamaCloudAccount>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate_limit_retry_after: Option<String>,
}
pub async fn probe_ollama_account(
    transport: &dyn OllamaAuthTransport,
    base: &str,
    api_key: Option<&str>,
    timeout_ms: u64,
) -> OllamaAccountProbe {
    let result = async {
        let response = transport
            .send(OllamaAuthRequest {
                url: format!("{}/api/me", base_url(base)),
                method: "POST",
                authorization: api_key
                    .filter(|v| !v.is_empty())
                    .map(|v| format!("Bearer {v}")),
                accept: None,
                reject_redirects: api_key.is_some(),
                timeout_ms,
            })
            .await?;
        if response.status == 429 {
            return Ok::<_, OllamaAuthError>((
                None,
                Some(response.retry_after.unwrap_or_default()),
            ));
        }
        if !(200..300).contains(&response.status) {
            return Ok((None, None));
        }
        let body = response.body?;
        if !object(&body) {
            return Ok((None, None));
        }
        let field = |a, b| {
            body.get(a)
                .filter(|v| !v.is_null())
                .or_else(|| body.get(b))
                .and_then(Value::as_str)
                .map(str::to_owned)
        };
        Ok((
            Some(OllamaCloudAccount {
                email: field("email", "Email"),
                name: field("name", "Name"),
                plan: field("plan", "Plan"),
            }),
            None,
        ))
    }
    .await;
    match result {
        Ok((account, rate_limit_retry_after)) => OllamaAccountProbe {
            reachable: true,
            account,
            rate_limit_retry_after,
        },
        Err(_) => OllamaAccountProbe {
            reachable: false,
            account: None,
            rate_limit_retry_after: None,
        },
    }
}
pub fn describe_ollama_usage_gap(base: &str, cloud: bool, probe: &OllamaAccountProbe) -> String {
    if !probe.reachable {
        return format!(
            "Ollama at {base} did not respond. Subscription usage needs a running server."
        );
    }
    if cloud {
        return "Add an Ollama Cloud API key to this Jait backend to load subscription usage."
            .into();
    }
    if let Some(account) = &probe.account
        && let Some(name) = account
            .email
            .as_ref()
            .or(account.name.as_ref())
            .filter(|v| !v.is_empty())
    {
        let plan = account
            .plan
            .as_ref()
            .filter(|v| !v.is_empty())
            .map_or(String::new(), |v| format!(" ({v})"));
        return format!(
            "Signed in to Ollama Cloud as {name}{plan}, but this Ollama server does not report subscription usage. Add an Ollama Cloud API key to see quota."
        );
    }
    "This Ollama instance is not signed in to Ollama Cloud, so there is no subscription usage to report.".into()
}

#[derive(Clone, Debug)]
pub struct CodexRateLimitOptions {
    /// Operator-selected executable. Passed as a literal executable, never through a shell.
    pub command: std::path::PathBuf,
    pub timeout_ms: u64,
}
impl Default for CodexRateLimitOptions {
    fn default() -> Self {
        Self {
            command: "codex".into(),
            timeout_ms: 12_000,
        }
    }
}
/// Read account usage without starting a model turn. The child is owned and reaped on settlement.
/// Malformed JSON lines are ignored; protocol line memory is bounded at 256 KiB.
pub async fn fetch_codex_rate_limits(
    account_home: &std::path::Path,
    options: &CodexRateLimitOptions,
) -> Result<Value, String> {
    let mut command = Command::new(&options.command);
    command
        .args(["app-server", "--stdio"])
        .env("HOME", account_home)
        .env("CODEX_HOME", account_home)
        .env("OPENAI_API_KEY", "");
    run_codex_rate_limits(command, None, options.timeout_ms).await
}

/// The saved-account path uses the same protocol through the account's tracked
/// launcher. The private home is bound inside the namespace by its descriptor.
pub(crate) async fn fetch_private_codex_rate_limits(
    account: &AccountScope,
    executable: &str,
) -> Result<Value, String> {
    let Prepared { command, guard, .. } = account.prepare(
        executable,
        &["app-server".into(), "--stdio".into()],
        &[
            // AccountScope maps CODEX_HOME to the descriptor-bound home.
            ("CODEX_HOME".into(), String::new()),
            ("OPENAI_API_KEY".into(), String::new()),
        ],
        AgentIsolationKind::Probe,
    )?;
    let result = run_codex_rate_limits(
        command,
        Some(guard),
        CodexRateLimitOptions::default().timeout_ms,
    )
    .await?;
    account.verify()?;
    Ok(result)
}

/// Ask the installed CLI to check its own session. Never parse its output,
/// prompt for login or pass a refresh token through the process environment.
pub(crate) async fn check_private_claude_session(
    account: &AccountScope,
    executable: &std::path::Path,
) -> Result<(), String> {
    const FAILED: &str = "Could not check the Claude Code session.";
    let Prepared {
        mut command, guard, ..
    } = account.prepare(
        executable.to_str().ok_or(FAILED)?,
        &["auth".into(), "status".into()],
        &[
            ("CLAUDE_CONFIG_DIR".into(), String::new()),
            ("ANTHROPIC_API_KEY".into(), String::new()),
            (
                "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC".into(),
                "1".into(),
            ),
        ],
        AgentIsolationKind::Probe,
    )?;
    let child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| FAILED)?;
    drop(command);
    let mut child = guard.supervise(child);
    tokio::time::timeout(Duration::from_secs(8), child.wait())
        .await
        .map_err(|_| FAILED)?
        .map_err(|_| FAILED)?;
    account.verify()
}

pub(crate) async fn fetch_private_cli_usage(
    account: &AccountScope,
    executable: &std::path::Path,
    mut args: Vec<String>,
) -> Result<Value, String> {
    const FAILED: &str = "Usage probe failed";
    const LIMIT: u64 = 512_000;
    args.extend(["usage".into(), "--json".into()]);
    let Prepared {
        mut command, guard, ..
    } = account.prepare(
        executable.to_str().ok_or(FAILED)?,
        &args,
        &[],
        AgentIsolationKind::Probe,
    )?;
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| FAILED)?;
    drop(command);
    let output = child.stdout.take().ok_or(FAILED)?;
    let mut child = guard.supervise(child);
    let mut bytes = Vec::new();
    output
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .await
        .map_err(|_| FAILED)?;
    if bytes.len() as u64 > LIMIT || !child.wait().await.map_err(|_| FAILED)?.success() {
        return Err(FAILED.into());
    }
    // Muse can print a startup notice before its JSON document. Retain the
    // byte limit and require one complete object with no trailing output.
    let start = bytes.iter().position(|byte| *byte == b'{').ok_or(FAILED)?;
    serde_json::from_slice(&bytes[start..]).map_err(|_| FAILED.into())
}

enum CodexUsageChild {
    Direct(Child),
    Account(AccountChild),
}

impl CodexUsageChild {
    async fn wait(&mut self) -> std::io::Result<ExitStatus> {
        match self {
            Self::Direct(child) => child.wait().await,
            Self::Account(child) => child.wait().await,
        }
    }

    async fn finish(&mut self) {
        match self {
            Self::Account(child) => {
                child.stop();
                // The account reaper retains admission until the namespace exits,
                // including when this caller times out or is cancelled.
                let _ = tokio::time::timeout(Duration::from_secs(1), child.wait()).await;
            }
            Self::Direct(child) => {
                #[cfg(unix)]
                if let Some(pid) = child.id() {
                    // SAFETY: the unreaped child owns this PID.
                    unsafe {
                        libc::kill(pid as libc::pid_t, libc::SIGTERM);
                    }
                }
                #[cfg(not(unix))]
                let _ = child.start_kill();
                if tokio::time::timeout(Duration::from_millis(250), child.wait())
                    .await
                    .is_err()
                {
                    let _ = child.kill().await;
                }
            }
        }
    }
}

async fn run_codex_rate_limits(
    mut command: Command,
    guard: Option<Guard>,
    timeout_ms: u64,
) -> Result<Value, String> {
    let account = guard.is_some();
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(if account {
            Stdio::null()
        } else {
            Stdio::piped()
        })
        .kill_on_drop(true)
        .spawn()
        .map_err(|error| error.to_string())?;
    // Release the launcher's copy of the namespace lifetime descriptor.
    drop(command);
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let mut stderr = child.stderr.take().map(|mut stderr| {
        AbortReader(tokio::spawn(async move {
            let mut diagnostic = String::new();
            let mut bytes = [0; 4096];
            while let Ok(size) = stderr.read(&mut bytes).await {
                if size == 0 {
                    break;
                }
                if diagnostic.encode_utf16().count() < 2000 {
                    diagnostic.push_str(&String::from_utf8_lossy(&bytes[..size]));
                }
            }
            diagnostic
        }))
    });
    let mut child = match guard {
        Some(guard) => CodexUsageChild::Account(guard.supervise(child)),
        None => CodexUsageChild::Direct(child),
    };
    let result = tokio::time::timeout(Duration::from_millis(timeout_ms), async {
        if let Some(response) = read_codex_rate_limits(&mut input, &mut output, account).await? {
            return Ok(response);
        }
        let status = child.wait().await.map_err(|error| error.to_string())?;
        if let Some(reader) = &mut stderr
            && let Ok(Ok(diagnostic)) =
                tokio::time::timeout(Duration::from_millis(100), &mut reader.0).await
        {
            let diagnostic = js_trim(&diagnostic);
            if !diagnostic.is_empty() {
                return Err(diagnostic.to_owned());
            }
        }
        Err(if account {
            "Codex app server stopped before reporting usage".to_owned()
        } else {
            format!(
                "Codex app server exited with code {}",
                status
                    .code()
                    .map_or_else(|| "unknown".into(), |code| code.to_string())
            )
        })
    })
    .await;
    child.finish().await;
    result.unwrap_or_else(|_| Err("Codex usage request timed out".into()))
}

struct AbortReader(tokio::task::JoinHandle<String>);

impl Drop for AbortReader {
    fn drop(&mut self) {
        self.0.abort();
    }
}

async fn read_codex_rate_limits(
    input: &mut ChildStdin,
    output: &mut (impl tokio::io::AsyncBufRead + Unpin),
    private: bool,
) -> Result<Option<Value>, String> {
    let initialize = json!({
        "id": 1,
        "method": "initialize",
        "params": {
            "clientInfo": { "name": "jait", "version": "1.0.0" },
            "capabilities": { "experimentalApi": true },
        },
    });
    input
        .write_all(format!("{initialize}\n").as_bytes())
        .await
        .map_err(|error| error.to_string())?;
    let mut line = Vec::new();
    let mut reading = false;
    let mut read_id = 2;
    loop {
        line.clear();
        // Bound memory before appending each fragment of the protocol line.
        loop {
            let bytes = output.fill_buf().await.map_err(|error| error.to_string())?;
            if bytes.is_empty() {
                break;
            }
            let length = bytes
                .iter()
                .position(|byte| *byte == b'\n')
                .map_or(bytes.len(), |index| index + 1);
            if line.len() + length > 262_144 {
                return Err("Codex usage response line exceeds 256 KiB".into());
            }
            let complete = bytes[length - 1] == b'\n';
            line.extend_from_slice(&bytes[..length]);
            output.consume(length);
            if complete {
                break;
            }
        }
        if line.is_empty() {
            return Ok(None);
        }
        let Ok(message) = serde_json::from_slice::<Value>(&line) else {
            continue;
        };
        let error = message.get("error").filter(|error| truthy(error));
        match message["id"].as_u64() {
            Some(1) if !reading => {
                if let Some(error) = error {
                    return Err(codex_usage_error(
                        error,
                        "Codex usage initialization failed",
                        private,
                    ));
                }
                input.write_all(b"{\"method\":\"initialized\",\"params\":{}}\n{\"id\":2,\"method\":\"account/rateLimits/read\",\"params\":{}}\n")
                    .await.map_err(|error| error.to_string())?;
                reading = true;
            }
            Some(id) if reading && id == read_id => {
                if let Some(error) = error {
                    if read_id == 2 && is_codex_usage_connection_error(&error["message"]) {
                        read_id = 3;
                        tokio::time::sleep(Duration::from_millis(500)).await;
                        input.write_all(b"{\"id\":3,\"method\":\"account/rateLimits/read\",\"params\":{}}\n")
                            .await.map_err(|error| error.to_string())?;
                        continue;
                    }
                    return Err(codex_usage_error(
                        error,
                        "Codex usage request failed",
                        private,
                    ));
                }
                return normalize_codex_rate_limits(&message["result"])
                    .map(|value| Some(value.into_owned()));
            }
            _ => {}
        }
    }
}

const CODEX_USAGE_CONNECTION_ERROR: &str =
    "failed to fetch codex rate limits: error sending request for url";

fn is_codex_usage_connection_error(message: &Value) -> bool {
    message.as_str().is_some_and(|message| {
        let message = message.to_ascii_lowercase();
        message
            .strip_prefix(CODEX_USAGE_CONNECTION_ERROR)
            .is_some_and(|tail| {
                tail.starts_with(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                    || tail.is_empty()
            })
    })
}

fn codex_usage_error(error: &Value, fallback: &str, private: bool) -> String {
    if private {
        // The private provider's arbitrary diagnostics may include credential
        // or host data. Return only recognized errors with fixed text.
        let message = &error["message"];
        if is_codex_usage_connection_error(message) {
            return CODEX_USAGE_CONNECTION_ERROR.to_owned();
        }
        if message.as_str().is_some_and(|text| {
            text.eq_ignore_ascii_case("codex account authentication required to read rate limits")
        }) {
            return "Sign in to this Codex profile to refresh its usage.".into();
        }
        return fallback.to_owned();
    }
    error["message"]
        .as_str()
        .filter(|message| !message.is_empty())
        .unwrap_or(fallback)
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::super::ollama_device_auth::OllamaAuthResponse;
    use super::*;
    use futures_util::future::BoxFuture;

    struct StubTransport {
        status: u16,
        retry_after: Option<String>,
        body: Value,
    }

    impl OllamaAuthTransport for StubTransport {
        fn send<'a>(
            &'a self,
            _request: OllamaAuthRequest,
        ) -> BoxFuture<'a, Result<OllamaAuthResponse, OllamaAuthError>> {
            let status = self.status;
            let retry_after = self.retry_after.clone();
            let body = self.body.clone();
            Box::pin(async move {
                Ok(OllamaAuthResponse {
                    status,
                    body: Ok(body),
                    retry_after,
                })
            })
        }
    }

    #[tokio::test]
    async fn usage_refresh_ollama_key_can_read_balance_when_usage_is_unavailable() {
        struct BalancePeer(u16);
        impl OllamaAuthTransport for BalancePeer {
            fn send<'a>(
                &'a self,
                request: OllamaAuthRequest,
            ) -> BoxFuture<'a, Result<OllamaAuthResponse, OllamaAuthError>> {
                Box::pin(async move {
                    assert_eq!(request.method, "GET");
                    assert_eq!(request.authorization.as_deref(), Some("Bearer fixture"));
                    let (status, body) = match request.url.as_str() {
                        "https://ollama.com/api/usage" => (self.0, Value::Null),
                        "https://ollama.com/api/balance" if self.0 == 404 => {
                            assert!(request.reject_redirects);
                            (
                                200,
                                json!({"included":{"session":{"remaining_percent":75,
                                "resets_at":"2099-01-01T00:00:00Z"}}}),
                            )
                        }
                        _ => panic!("unexpected destination or retry"),
                    };
                    Ok(OllamaAuthResponse {
                        status,
                        body: Ok(body),
                        retry_after: None,
                    })
                })
            }
        }
        for status in [401, 403, 429] {
            let error = fetch_ollama_usage(&BalancePeer(status), "fixture", 1000)
                .await
                .unwrap_err();
            assert_eq!(error.status, Some(status));
        }
        let usage = fetch_ollama_usage(&BalancePeer(404), "fixture", 1000)
            .await
            .unwrap();
        assert_eq!(usage["source"], "balance");
        assert_eq!(usage["limits"]["session"]["usage"], 0.25);
        verify_ollama_usage_key(&BalancePeer(404), "fixture")
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn usage_refresh_ollama_remote_balance_never_uses_gateway_credentials() {
        use super::super::{
            ollama_device_auth::SystemDeviceKeyReader, ollama_usage_setup::UsageHost,
        };
        use std::sync::Arc;
        struct Remote(u16);
        impl OllamaAuthTransport for Remote {
            fn send<'a>(
                &'a self,
                request: OllamaAuthRequest,
            ) -> BoxFuture<'a, Result<OllamaAuthResponse, OllamaAuthError>> {
                Box::pin(async move {
                    assert!(request.authorization.is_none());
                    let (status, body) = match request.url.as_str() {
                        "http://office.test/api/usage" => (self.0, Value::Null),
                        "http://office.test/api/balance" if self.0 == 405 => {
                            assert!(request.reject_redirects);
                            (
                                200,
                                json!({"included":{"weekly":{"remaining_percent":50,
                                "resets_at":"2099-01-01T00:00:00Z"}}}),
                            )
                        }
                        _ => panic!("unexpected destination or retry"),
                    };
                    Ok(OllamaAuthResponse {
                        status,
                        body: Ok(body),
                        retry_after: Some("45".into()),
                    })
                })
            }
        }
        let account = OllamaCloudAccount {
            name: Some("office".into()),
            email: None,
            plan: None,
        };
        for status in [405, 429] {
            let auth = OllamaDeviceAuth::standard(
                Arc::new(Remote(status)),
                Arc::new(SystemDeviceKeyReader),
                UsageHost {
                    host: "fixture".into(),
                    platform: "linux".into(),
                    gateway_user: "fixture".into(),
                    uid: 1000,
                    home_dir: "/nonexistent".into(),
                    configured_key_path: None,
                },
            );
            let result = auth
                .fetch_signed_in_ollama_usage("http://office.test/", &account)
                .await;
            if status == 429 {
                let error = result.unwrap_err();
                assert_eq!(error.status, Some(429));
                assert!(error.retry_at_ms.unwrap() > chrono::Utc::now().timestamp_millis());
            } else {
                assert_eq!(result.unwrap()["limits"]["weekly"]["usage"], 0.5);
            }
        }
    }

    #[tokio::test]
    async fn probe_reports_rate_limit_retry_after() {
        let transport = StubTransport {
            status: 429,
            retry_after: Some("120".to_owned()),
            body: json!({ "error": "rate limited" }),
        };
        let probe = probe_ollama_account(&transport, "https://ollama.com", Some("key"), 1000).await;
        assert!(probe.reachable);
        assert!(probe.account.is_none());
        assert_eq!(probe.rate_limit_retry_after.as_deref(), Some("120"));
    }

    #[tokio::test]
    async fn probe_reads_account_fields() {
        let transport = StubTransport {
            status: 200,
            retry_after: None,
            body: json!({ "email": "user@example.com", "name": "User", "plan": "pro" }),
        };
        let probe = probe_ollama_account(&transport, "https://ollama.com", None, 1000).await;
        assert!(probe.reachable);
        assert!(probe.rate_limit_retry_after.is_none());
        let account = probe.account.expect("account");
        assert_eq!(account.email.as_deref(), Some("user@example.com"));
        assert_eq!(account.name.as_deref(), Some("User"));
        assert_eq!(account.plan.as_deref(), Some("pro"));
    }
}
