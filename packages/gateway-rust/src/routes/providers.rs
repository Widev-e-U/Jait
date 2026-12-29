//! Native port of `packages/gateway/src/routes/providers.ts`.
//!
//! The TypeScript file registers three families of Fastify routes on one app;
//! they are reproduced here verbatim, in the same order, with the same auth
//! requirement (`requireAuth` -> [`auth::require_user`]) and the same error
//! envelopes (`{ "error": ... }`). Route table (TS `app.<verb>("path", ...)`)
//! and the handler that serves it:
//!
//! | method | path                                   | handler            |
//! |--------|----------------------------------------|--------------------|
//! | GET    | `/api/provider-accounts`               | [`list_accounts`]  |
//! | POST   | `/api/provider-accounts`               | [`create_account`] |
//! | PATCH  | `/api/provider-accounts/{id}`          | [`rename_account`] |
//! | DELETE | `/api/provider-accounts/{id}`          | [`delete_account`] |
//! | POST   | `/api/provider-accounts/{id}/opencode-go` | [`connect_opencode_go`] |
//! | GET    | `/api/provider-usage`                  | [`list_usage`]     |
//! | GET    | `/api/provider-usage/summary`          | [`usage_summary`]  |
//! | POST   | `/api/provider-usage/ollama/session`   | [`ollama_session`] |
//! | POST   | `/api/provider-usage/ollama/api-key`   | [`ollama_api_key`] |
//! | GET    | `/api/providers`                       | [`list_providers`] |
//! | POST   | `/api/providers/{id}/update`           | [`update_provider`]|
//! | GET    | `/api/providers/{id}/auth/status`      | [`auth_status`]    |
//! | POST   | `/api/providers/{id}/auth/login`       | [`auth_login`]     |
//! | POST   | `/api/providers/{id}/auth/login/input` | [`auth_login_input`]|
//! | POST   | `/api/providers/{id}/auth/logout`      | [`auth_logout`]    |
//! | POST   | `/api/providers/omniroute/test`        | [`omniroute_test`] |
//! | POST   | `/api/providers/backend/test`          | [`backend_test`]   |
//! | POST   | `/api/providers/models/reset`          | [`models_reset`]   |
//! | GET    | `/api/providers/{id}/models`           | [`list_models`]    |
//!
//! Services reach the handlers through the traits below instead of a concrete
//! struct-per-service, so this module never reaches into another worker's
//! files and the coordinator can wire whichever concrete service it has:
//!
//! * [`ProviderDirectory`]  <- TS `deps.providerAccountService`
//! * [`ProviderRuntime`]    <- TS `resolveProvider()` / `providerRegistry`
//! * [`UsageStore`]         <- TS `deps.providerUsageService` + `readUsageSummary`
//! * [`SettingsStore`]      <- TS `deps.userService.getSettings/updateSettings`
//! * [`ProviderProbes`]     <- TS `fetchOllamaUsage` / `fetchOllamaSettingsUsage`
//!   and the `omniroute/test` + `backend/test` probes
//!
//! Every outbound value passes through [`redact_value`]; every log line must go
//! through [`redact_text`]. Tokens, API keys, cookies and OAuth codes never
//! appear in a response or a log record.
use crate::execution::process_runner::ProcessCancellation;
use crate::providers::{
    contracts::ProviderAuthStatus, login_terminal::LoginTerminals, provider_auth::AuthResult,
};
use crate::routes::auth::{self, AuthState};
use crate::services::jait_models::{JaitBackend, normalize_jait_backend_base_url};
use crate::services::provider_updates::{ProviderUpdateService, supports_provider_update};
use crate::services::subscription_usage_fetchers::normalize_ollama_session;
use crate::ws::{FilesystemRequestError, WsHub};
use axum::{
    Router,
    body::Body,
    extract::{Path, State},
    http::{
        HeaderMap, HeaderValue, StatusCode,
        header::{self},
    },
    response::{IntoResponse, Response},
    routing::{get, patch, post},
};
pub(crate) mod remote;

use futures_util::future::BoxFuture;
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::time::Instant;

/// TS `GATEWAY_NODE_NAME`; stamped on every locally-owned provider row.
pub const GATEWAY_NODE_NAME: &str = "gateway";

/// Upper bound for any free-form code / key accepted from a client.
pub const MAX_CREDENTIAL_INPUT: usize = 4096;

/// Maximum number of accounts included in a usage listing.
const MAX_USAGE_ACCOUNTS: usize = 256;

// ---------------------------------------------------------------------------
// Shared state
// ---------------------------------------------------------------------------

#[derive(Clone)]
pub struct ProviderRoutes {
    pub(crate) nodes: Arc<crate::runtime::node_ws::ComposedNodes>,
    pub auth: AuthState,
    /// TS `deps.providerAccountService` (may be absent in minimal builds).
    pub directory: Option<Arc<dyn ProviderDirectory>>,
    /// TS `providerRegistry` + `resolveProvider()`.
    pub providers: Option<Arc<dyn ProviderRuntime>>,
    /// TS `deps.providerUsageService` + `readUsageSummary`.
    pub usage: Option<Arc<dyn UsageStore>>,
    /// TS `deps.userService`.
    pub settings: Option<Arc<dyn SettingsStore>>,
    /// TS direct `fetch` calls used by the Ollama / OmniRoute / backend probes.
    pub probes: Option<Arc<dyn ProviderProbes>>,
    pub ws_hub: Arc<Mutex<Option<Arc<WsHub>>>>,
    pub updates: Option<ProviderUpdateService>,
    pub(crate) update_checks_enabled: bool,
    pub(crate) remote_updates: remote::RemoteUpdates,
    pub(crate) login_watches: ProviderLoginWatches,
}

type ProviderLoginKey = (String, String);

#[derive(Clone, Default)]
pub(crate) struct ProviderLoginWatches(Arc<Mutex<ProviderLoginState>>);

#[derive(Default)]
struct ProviderLoginState {
    stopped: bool,
    active: HashMap<ProviderLoginKey, ProcessCancellation>,
}

impl ProviderLoginWatches {
    fn cancel(&self, key: &ProviderLoginKey) {
        let mut state = self.0.lock().unwrap();
        if let Some(previous) = state.active.remove(key) {
            previous.cancel();
        }
    }

    pub(crate) fn stop(&self) {
        let mut state = self.0.lock().unwrap();
        state.stopped = true;
        for (_, watch) in state.active.drain() {
            watch.cancel();
        }
    }

    fn watch(
        &self,
        key: ProviderLoginKey,
        runtime: Arc<dyn ProviderRuntime>,
        hub: Arc<WsHub>,
        remote: Option<(ProviderRoutes, Value)>,
    ) {
        let watch = ProcessCancellation::default();
        {
            let mut state = self.0.lock().unwrap();
            if state.stopped {
                return;
            }
            if let Some(previous) = state.active.insert(key.clone(), watch.clone()) {
                previous.cancel();
            }
        }
        let state = self.0.clone();
        tokio::spawn(async move {
            let (user, provider) = &key;
            let deadline = Instant::now() + Duration::from_secs(10 * 60);
            let mut finished = false;
            while Instant::now() < deadline && !watch.is_cancelled() {
                // Let an in-flight status probe finish. Dropping a child-command future
                // can close the shared provider command pool while it cleans up.
                let result = if let Some((routes, account)) = &remote {
                    match remote::auth_status(routes, user, account).await {
                        Ok(status) => Ok(Some(status)),
                        Err(
                            FilesystemRequestError::Permission
                            | FilesystemRequestError::Unavailable
                            | FilesystemRequestError::Disconnected,
                        ) => break,
                        Err(_) => Err("Remote authentication status unavailable".to_owned()),
                    }
                } else {
                    runtime.auth_status(provider, user).await
                };
                match result {
                    Ok(Some(status)) if status.login_finished() => {
                        finished = true;
                        break;
                    }
                    Ok(None) => break,
                    Ok(Some(_)) | Err(_) => {}
                }
                tokio::select! {
                    _ = watch.wait_cancelled() => break,
                    _ = tokio::time::sleep_until(deadline.min(Instant::now() + Duration::from_secs(2))) => {}
                }
            }
            let mut state = state.lock().unwrap();
            // Cancellation and replacement are serialized with delivery. A superseded
            // watch must neither emit an event nor remove the new watch.
            if !watch.is_cancelled() {
                state.active.remove(&key);
                if finished && Instant::now() < deadline {
                    runtime.reset_models(user);
                    hub.broadcast_user_event(
                        user,
                        json!({
                            "type": "provider.auth.changed",
                            "sessionId": "",
                            "timestamp": crate::security::protocols::now_iso8601(),
                            "payload": {"providerId": provider},
                        }),
                    );
                }
            }
        });
    }
}

impl ProviderRoutes {
    fn directory(&self) -> Result<&Arc<dyn ProviderDirectory>, Response> {
        self.directory
            .as_ref()
            .ok_or_else(|| fail(503, "Provider accounts are unavailable"))
    }

    fn runtime(&self) -> Result<&Arc<dyn ProviderRuntime>, Response> {
        self.providers
            .as_ref()
            .ok_or_else(|| fail(503, "Provider registry is unavailable"))
    }

    fn settings(&self) -> Result<&Arc<dyn SettingsStore>, Response> {
        self.settings
            .as_ref()
            .ok_or_else(|| fail(503, "Settings are unavailable"))
    }
}

// ---------------------------------------------------------------------------
// Service traits (each maps 1:1 onto a TS collaborator)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreError {
    /// TS `reply.status(400).send({ error })` from the service layer.
    Invalid(String),
    /// TS `reply.status(404).send({ error })`.
    NotFound(String),
    /// TS `reply.status(409).send({ error })`.
    Conflict(String),
    /// TS `reply.status(500).send({ error })`.
    Failed(String),
    /// TS `reply.status(502).send({ error })`.
    Upstream(String),
    /// The deployment has no such capability.
    Unavailable(String),
}

impl StoreError {
    pub fn into_response(self) -> Response {
        match self {
            StoreError::Invalid(message) => fail(400, message),
            StoreError::NotFound(message) => fail(404, message),
            StoreError::Conflict(message) => fail(409, message),
            StoreError::Failed(message) => fail(500, message),
            StoreError::Upstream(message) => fail(502, message),
            StoreError::Unavailable(message) => fail(503, message),
        }
    }
}

/// TS `deps.providerAccountService`.
///
/// Records are exchanged as JSON objects because that is exactly what crosses
/// the wire in the TypeScript implementation (`ProviderAccountRecord`).
pub trait ProviderDirectory: Send + Sync {
    /// TS `refreshTypes()`.
    fn refresh_types(&self) -> Vec<Value> {
        Vec::new()
    }
    /// TS `getType(id)` -> display icon.
    fn icon(&self, _provider_type: &str) -> Option<String> {
        None
    }
    /// TS `getType(id)` -> display name.
    fn type_name(&self, _provider_type: &str) -> Option<String> {
        None
    }
    /// TS `list(userId)`; already redacted by the implementation.
    fn list_accounts(&self, _user: &str) -> BoxFuture<'static, Result<Vec<Value>, StoreError>> {
        Box::pin(async { Ok(Vec::new()) })
    }
    /// TS `get(accountId, userId)`.
    fn get_account(&self, _id: &str, _user: &str) -> BoxFuture<'static, Option<Value>> {
        Box::pin(async { None })
    }
    /// TS `create(userId, body)`.
    fn create_account(
        &self,
        _user: &str,
        _body: &Map<String, Value>,
    ) -> BoxFuture<'static, Result<Value, StoreError>> {
        Box::pin(async {
            Err(StoreError::Unavailable(
                "Provider accounts are unavailable".into(),
            ))
        })
    }
    /// TS `rename(accountId, userId, label)`.
    fn rename_account(
        &self,
        _id: &str,
        _user: &str,
        _label: &str,
    ) -> BoxFuture<'static, Result<Value, StoreError>> {
        Box::pin(async {
            Err(StoreError::Unavailable(
                "Provider accounts are unavailable".into(),
            ))
        })
    }
    /// TS `delete(accountId, userId)`.
    fn delete_account(
        &self,
        _id: &str,
        _user: &str,
    ) -> BoxFuture<'static, Result<bool, StoreError>> {
        Box::pin(async {
            Err(StoreError::Unavailable(
                "Provider accounts are unavailable".into(),
            ))
        })
    }
    /// TS `connectOpencodeGo(...)`.
    fn connect_opencode_go(
        &self,
        _id: &str,
        _user: &str,
        _body: &Map<String, Value>,
    ) -> BoxFuture<'static, Result<Value, StoreError>> {
        Box::pin(async {
            Err(StoreError::Unavailable(
                "Provider accounts are unavailable".into(),
            ))
        })
    }
    /// TS `consumeCodexResetCredit(...)`.
    fn consume_codex_reset_credit(
        &self,
        _id: &str,
        _user: &str,
        _idempotency_key: &str,
        _credit_id: Option<&str>,
    ) -> BoxFuture<'static, Result<String, StoreError>> {
        Box::pin(async {
            Err(StoreError::Unavailable(
                "Provider accounts are unavailable".into(),
            ))
        })
    }
}

/// Collect probed gateway rows after asynchronous discovery and account reads.
pub type GatewayProviderListing = Box<dyn FnOnce() -> Vec<Value> + Send>;

/// TS `providerRegistry` + `resolveProvider(id, userId)` and the optional
/// adapter methods (`getAuthStatus`, `startLogin`, `sendLoginInput`, `logout`,
/// `listModels`, `resetModels`).
pub trait ProviderRuntime: Send + Sync {
    /// TS `providerRegistry.list()`.
    fn list(&self) -> Vec<Value> {
        Vec::new()
    }
    /// Read only the caller's gateway providers. The native registry also
    /// refreshes the command availability cache for `?fresh=1`.
    fn gateway_providers(
        &self,
        _user: &str,
        _force: bool,
    ) -> BoxFuture<'static, GatewayProviderListing> {
        let list = self.list();
        let listing: GatewayProviderListing = Box::new(move || list);
        Box::pin(async move { listing })
    }
    /// TS `providerRegistry.isVisibleTo(id, userId)`.
    fn is_visible_to(&self, _id: &str, _user: &str) -> bool {
        false
    }
    /// TS `resolveProvider(id, userId)`; `Some(info)` means the provider exists
    /// and is visible to this user. `info` is the adapter payload
    /// (`ProviderInfoPayload`).
    fn info(&self, _id: &str, _user: &str) -> Option<Value> {
        None
    }
    /// TS `provider.getAuthStatus()`; `None` -> 501.
    fn auth_status(
        &self,
        _id: &str,
        _user: &str,
    ) -> BoxFuture<'static, Result<Option<ProviderAuthStatus>, String>> {
        Box::pin(async { Ok(None) })
    }
    /// TS `provider.startLogin()`.
    fn start_login(
        &self,
        _id: &str,
        _user: &str,
    ) -> BoxFuture<'static, Result<Option<AuthResult>, String>> {
        Box::pin(async { Ok(None) })
    }
    /// TS `provider.sendLoginInput(code)`.
    fn send_login_input(&self, _id: &str, _user: &str, _code: &str) -> bool {
        false
    }
    /// TS `provider.logout()`.
    fn logout(
        &self,
        _id: &str,
        _user: &str,
    ) -> BoxFuture<'static, Result<Option<AuthResult>, String>> {
        Box::pin(async { Ok(None) })
    }
    /// TS `provider.listModels()`.
    fn list_models(
        &self,
        _id: &str,
        _user: &str,
        _refresh_ollama: bool,
    ) -> BoxFuture<'static, Result<Vec<Value>, String>> {
        Box::pin(async { Ok(Vec::new()) })
    }
    /// TS `provider.resetModels()` / `resetModelFetcherCaches()`.
    fn reset_models(&self, _user: &str) {}
}

/// TS `deps.providerUsageService` and `readUsageSummary(userId, refresh)`.
pub trait UsageStore: Send + Sync {
    /// TS `listForUser(accountIds)`.
    fn list_for_user(
        &self,
        _user: &str,
        _account_ids: &[String],
    ) -> BoxFuture<'static, Vec<Value>> {
        Box::pin(async { Vec::new() })
    }
    /// TS `readUsageSummary(userId, refresh)`; the payload is redacted here.
    fn summary(
        &self,
        _user: &str,
        _mode: RefreshMode,
        _profile: Option<String>,
    ) -> BoxFuture<'static, Result<Value, String>> {
        Box::pin(async { Ok(json!({ "profiles": [] })) })
    }
}

pub struct ModelPreferences {
    pub backend: String,
    pub recent_models: Vec<String>,
}

/// TS `deps.userService` settings access.
pub trait SettingsStore: Send + Sync {
    /// TS `settings.apiKeys`.
    fn api_keys(&self, _user: &str) -> BoxFuture<'static, Map<String, Value>> {
        Box::pin(async { Map::new() })
    }
    fn model_preferences(&self, _user: &str) -> BoxFuture<'static, Option<ModelPreferences>> {
        Box::pin(async { None })
    }
    /// Change one credential while preserving unrelated settings.
    fn update_api_key(
        &self,
        _user: &str,
        _key: &'static str,
        _value: Option<String>,
    ) -> BoxFuture<'static, Result<(), String>> {
        Box::pin(async { Err("Settings are unavailable".into()) })
    }
}

/// A validated `POST /api/providers/backend/test` request.
#[derive(Debug, Clone)]
pub struct BackendProbe {
    pub backend: JaitBackend,
    /// Normalized http(s) base URL without credentials; echoed back as `baseUrl`.
    pub base_url: String,
    /// Trimmed; empty means the probe is keyless.
    pub api_key: String,
    /// Trimmed; empty means the caller named no model.
    pub model: String,
}

/// Network probes the TypeScript routes perform inline.
///
/// A probe resolves to the complete 200 response body: an unreachable or
/// unauthorized endpoint is `Ok({ "ok": false, "error": ... })`, exactly as the
/// settings page reads it. `Err` is reserved for a probe that could not run.
pub trait ProviderProbes: Send + Sync {
    /// TS `fetchOllamaSettingsUsage(cookie)`; resolves to the caller's account.
    fn verify_ollama_session(&self, _session: &str) -> BoxFuture<'static, Result<(), String>> {
        Box::pin(async { Err("Ollama usage is unavailable".into()) })
    }
    /// TS `fetchOllamaUsage(apiKey)`.
    fn verify_ollama_api_key(&self, _api_key: &str) -> BoxFuture<'static, Result<(), String>> {
        Box::pin(async { Err("Ollama usage is unavailable".into()) })
    }
    /// TS `config.omnirouteBaseUrl` and `config.omnirouteApiKey`, used when neither
    /// the request nor the saved settings name an OmniRoute router.
    fn omniroute_defaults(&self) -> (String, String) {
        (
            JaitBackend::OmniRoute.default_base_url().to_owned(),
            String::new(),
        )
    }
    /// TS `POST /api/providers/omniroute/test`. An empty `api_key` is keyless.
    fn probe_omniroute(
        &self,
        _base_url: &str,
        _api_key: &str,
    ) -> BoxFuture<'static, Result<Value, String>> {
        Box::pin(async { Err("Probing is unavailable".into()) })
    }
    /// TS `POST /api/providers/backend/test`.
    fn probe_backend(&self, _probe: BackendProbe) -> BoxFuture<'static, Result<Value, String>> {
        Box::pin(async { Err("Probing is unavailable".into()) })
    }
}

// ---------------------------------------------------------------------------
// Responses and redaction
// ---------------------------------------------------------------------------

/// TS `reply.status(status).send({ error })`.
pub fn fail(status: u16, message: impl Into<String>) -> Response {
    auth::response(status, json!({ "error": message.into() }))
}

/// TS `return { ok: true }` and other small success envelopes.
pub fn ok_json(payload: Value) -> Response {
    auth::response(200, redact_value(&payload))
}

/// Keys whose values must never leave the process. `deviceCode` / `userCode`
/// are user-facing by design (RFC 8628) and stay readable, as is the
/// `requiresCodeInput` boolean the login dialog uses to show its code field.
pub fn is_secret_key(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    if matches!(
        key.as_str(),
        "devicecode" | "usercode" | "verificationuri" | "verification_uri" | "requirescodeinput"
    ) {
        return false;
    }
    const NEEDLES: [&str; 12] = [
        "apikey",
        "api_key",
        "secret",
        "password",
        "passwd",
        "cookie",
        "session",
        "authorization",
        "bearer",
        "token",
        "credential",
        "code",
    ];
    NEEDLES.iter().any(|needle| key.contains(needle))
}

fn is_token_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~' | b'+' | b'/' | b'=')
}

fn token_run_len(input: &str) -> usize {
    input
        .bytes()
        .take_while(|byte| is_token_byte(*byte))
        .count()
}

fn secret_prefix_len(input: &str) -> Option<usize> {
    const PREFIXES: [&str; 5] = ["sk-", "sk_", "ghp_", "xoxb-", "AIza"];
    PREFIXES
        .iter()
        .find(|prefix| input.starts_with(**prefix) && token_run_len(input) > prefix.len())
        .map(|prefix| prefix.len())
}

fn bearer_prefix_len(input: &str) -> Option<usize> {
    let lower = input.as_bytes();
    if lower.len() >= 7 && lower[..7].eq_ignore_ascii_case(b"bearer ") {
        Some(7)
    } else {
        None
    }
}

/// `eyJ...` JWT triples: mask the whole token when it has two dots.
fn jwt_len(input: &str) -> Option<usize> {
    if !input.starts_with("ey") {
        return None;
    }
    let len = token_run_len(input);
    if len < 16 {
        return None;
    }
    let token = &input[..len];
    if token.matches('.').count() == 2 {
        Some(len)
    } else {
        None
    }
}

/// Mask credentials inside free text before it reaches a log sink or an
/// `error` field (TS `redactSecrets`).
pub fn redact_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut index = 0usize;
    while index < input.len() {
        let rest = &input[index..];
        if let Some(prefix) = secret_prefix_len(rest) {
            out.push_str(&rest[..prefix]);
            out.push_str("[redacted]");
            index += prefix + token_run_len(&rest[prefix..]).max(1);
            continue;
        }
        if let Some(prefix) = bearer_prefix_len(rest) {
            let end = token_run_len(&rest[prefix..]);
            out.push_str(&rest[..prefix]);
            if end > 0 {
                out.push_str("[redacted]");
                index += prefix + end;
            } else {
                index += prefix;
            }
            continue;
        }
        if let Some(len) = jwt_len(rest) {
            out.push_str("[redacted]");
            index += len;
            continue;
        }
        let ch = rest.chars().next().expect("non-empty slice");
        out.push(ch);
        index += ch.len_utf8();
    }
    out
}

/// Recursively redact a JSON payload (TS `redactDeep`): secret-named keys are
/// replaced, every remaining string is scrubbed by [`redact_text`].
pub fn redact_value(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut out = Map::with_capacity(map.len());
            for (key, item) in map {
                if is_secret_key(key) && !item.is_null() {
                    out.insert(key.clone(), Value::String("[redacted]".into()));
                } else {
                    out.insert(key.clone(), redact_value(item));
                }
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(redact_value).collect()),
        Value::String(text) => Value::String(redact_text(text)),
        other => other.clone(),
    }
}

// ---------------------------------------------------------------------------
// Input validation
// ---------------------------------------------------------------------------

/// TS `code.trim()` with JavaScript `String.prototype.trim` semantics
/// (Unicode whitespace, including U+00A0 and U+FEFF).
/// Query-string parsing. The crate builds axum without the `query` feature, so
/// handlers take `Uri` and decode `uri.query()` here (same approach as
/// `routes::project::params`). Maps to reading `request.query` in the TS route.
fn query_params(uri: &axum::http::Uri) -> HashMap<String, String> {
    uri.query()
        .map(|raw| {
            url::form_urlencoded::parse(raw.as_bytes())
                .map(|(key, value)| (key.into_owned(), value.into_owned()))
                .collect()
        })
        .unwrap_or_default()
}

fn js_trim(input: &str) -> &str {
    input.trim_matches(|ch: char| ch.is_whitespace() || ch == '\u{feff}')
}

/// TS `if (!code || typeof code !== "string" || !code.trim()) 400`.
pub fn valid_code_input(code: Option<&Value>) -> Result<String, Response> {
    let Some(Value::String(code)) = code else {
        return Err(fail(400, "Missing or empty code"));
    };
    let trimmed = js_trim(code);
    if trimmed.is_empty() {
        return Err(fail(400, "Missing or empty code"));
    }
    if trimmed.len() > MAX_CREDENTIAL_INPUT {
        return Err(fail(400, "Code is too long"));
    }
    Ok(trimmed.to_string())
}

/// TS `typeof body.apiKey !== "string" || !body.apiKey.trim() || body.apiKey.length > 4096`.
pub fn valid_ollama_api_key(api_key: Option<&Value>) -> Result<String, Response> {
    let Some(Value::String(key)) = api_key else {
        return Err(fail(400, "Enter an Ollama Cloud API key."));
    };
    if key.encode_utf16().count() > MAX_CREDENTIAL_INPUT || js_trim(key).is_empty() {
        return Err(fail(400, "Enter an Ollama Cloud API key."));
    }
    Ok(js_trim(key).to_string())
}

/// TS `session !== null && typeof session !== "string"` -> 400.
/// `Ok(None)` clears the stored cookie, `Ok(Some(_))` stores it.
pub fn valid_ollama_session(session: Option<&Value>) -> Result<Option<String>, Response> {
    match session {
        Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => normalize_ollama_session(text)
            .map(Some)
            .map_err(|error| fail(400, error)),
        _ => Err(fail(400, "Enter an Ollama browser session.")),
    }
}

/// TS `POST /api/provider-accounts` requires a provider type.
pub fn valid_account_create(body: &Map<String, Value>) -> Result<(String, String), Response> {
    let provider_type = body
        .get("providerType")
        .and_then(Value::as_str)
        .map(js_trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| fail(400, "Missing provider type"))?;
    let label = match body.get("label") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(label)) => js_trim(label).to_string(),
        Some(_) => return Err(fail(400, "Invalid label")),
    };
    Ok((provider_type.to_string(), label))
}

/// Base URLs must be absolute `http(s)` and must not smuggle credentials.
pub fn validate_base_url(raw: &str) -> Result<String, Response> {
    validate_base_url_text(raw).map_err(|message| fail(400, message))
}

/// [`validate_base_url`] with the refusal as text, for responses that carry `ok: false`.
fn validate_base_url_text(raw: &str) -> Result<String, String> {
    let trimmed = js_trim(raw);
    if trimmed.is_empty() {
        return Err("Missing base URL".into());
    }
    if trimmed.len() > 2048 {
        return Err("Base URL is too long".into());
    }
    let lower = trimmed.to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return Err("Base URL must be an http(s) URL".into());
    }
    let after_scheme = trimmed.split_once("://").map(|x| x.1).unwrap_or_default();
    let authority = after_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default();
    if authority.is_empty() {
        return Err("Base URL must include a host".into());
    }
    if authority.contains('@') {
        return Err("Base URL must not contain credentials".into());
    }
    Ok(trimmed.trim_end_matches('/').to_string())
}

/// TS `new URL(rawBaseUrl)` plus the checks the native gateway adds: only a
/// parseable http(s) URL without credentials is ever fetched.
fn probe_url(raw: &str) -> Result<String, String> {
    let checked = validate_base_url_text(raw)?;
    url::Url::parse(&checked).map_err(|_| format!("Not a valid URL: {checked}"))?;
    Ok(checked)
}

/// The settings page reads `data.error` from a body shaped `{ ok: false, error }`.
fn probe_error(status: u16, message: impl AsRef<str>) -> Response {
    auth::response(
        status,
        json!({ "ok": false, "error": redact_text(message.as_ref()) }),
    )
}

/// TS `typeof body.x === "string" && body.x.trim()`, first non-empty of several spellings.
fn text_field<'a>(body: &'a Map<String, Value>, names: &[&str]) -> Option<&'a str> {
    names
        .iter()
        .filter_map(|name| body.get(*name).and_then(Value::as_str))
        .map(js_trim)
        .find(|value| !value.is_empty())
}

/// TS `const mode = query.refresh; if (mode === "0") return readUsageSummary(id, false)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefreshMode {
    Cached,
    Refresh,
    Force,
}

pub fn parse_refresh_mode(raw: Option<&str>) -> RefreshMode {
    match raw {
        Some("0") => RefreshMode::Cached,
        Some("force") => RefreshMode::Force,
        _ => RefreshMode::Refresh,
    }
}

/// TS `const force = fresh === "1" || fresh === "true"`.
pub fn parse_fresh(raw: Option<&str>) -> bool {
    matches!(raw, Some("1") | Some("true"))
}

/// TS `nodeId: account?.nodeId ?? "gateway"`.
pub fn account_node(account: Option<&Value>) -> String {
    account
        .and_then(|record| record.get("nodeId"))
        .and_then(Value::as_str)
        .filter(|node| !node.is_empty())
        .unwrap_or(GATEWAY_NODE_NAME)
        .to_string()
}

/// TS `{ ...provider, ...(update ? { update } : {}), ...(icon ? { icon } : {}),
/// nodeId: "gateway", nodeName: GATEWAY_NODE_NAME }` then redacted.
pub fn provider_entry(info: &Value, icon: Option<&str>) -> Value {
    let mut map = match info {
        Value::Object(map) => map.clone(),
        other => {
            let mut map = Map::new();
            map.insert("id".into(), other.clone());
            map
        }
    };
    if let Some(icon) = icon.filter(|icon| !icon.is_empty()) {
        map.insert("icon".into(), Value::String(icon.to_string()));
    }
    map.insert("nodeId".into(), Value::String(GATEWAY_NODE_NAME.into()));
    map.insert("nodeName".into(), Value::String(GATEWAY_NODE_NAME.into()));
    redact_value(&Value::Object(map))
}

// ---------------------------------------------------------------------------
// Router
// ---------------------------------------------------------------------------

/// Builds every route in the TS `providers.ts` registration block.
pub fn router(state: ProviderRoutes) -> Router {
    Router::new()
        // account CRUD
        .route(
            "/api/provider-accounts",
            get(list_accounts).post(create_account),
        )
        .route(
            "/api/provider-accounts/{id}",
            patch(rename_account).delete(delete_account),
        )
        .route(
            "/api/provider-accounts/{id}/opencode-go",
            post(connect_opencode_go),
        )
        // usage
        .route("/api/provider-usage", get(list_usage))
        .route("/api/provider-usage/summary", get(usage_summary))
        .route(
            "/api/provider-usage/codex/{account_id}/reset-credit",
            post(codex_reset_credit),
        )
        .route("/api/provider-usage/ollama/session", post(ollama_session))
        .route("/api/provider-usage/ollama/api-key", post(ollama_api_key))
        // providers
        .route("/api/providers", get(list_providers))
        .route("/api/providers/{id}/update", post(update_provider))
        .route("/api/providers/{id}/auth/status", get(auth_status))
        .route("/api/providers/{id}/auth/login", post(auth_login))
        .route(
            "/api/providers/{id}/auth/login/input",
            post(auth_login_input),
        )
        .route(
            "/api/providers/{id}/auth/login/terminal/{terminalId}",
            get(auth_login_terminal_read)
                .post(auth_login_terminal_input)
                .delete(auth_login_terminal_close),
        )
        .route("/api/providers/{id}/auth/logout", post(auth_logout))
        .route("/api/providers/omniroute/test", post(omniroute_test))
        .route("/api/providers/backend/test", post(backend_test))
        .route("/api/providers/models/reset", post(models_reset))
        .route("/api/providers/{id}/models", get(list_models))
        .with_state(state)
}

/// Every `(method, path)` pair registered above; kept as data so the route
/// table can be asserted in tests without spinning up HTTP.
pub const ROUTE_TABLE: [(&str, &str); 23] = [
    ("GET", "/api/provider-accounts"),
    ("POST", "/api/provider-accounts"),
    ("PATCH", "/api/provider-accounts/{id}"),
    ("DELETE", "/api/provider-accounts/{id}"),
    ("POST", "/api/provider-accounts/{id}/opencode-go"),
    ("GET", "/api/provider-usage"),
    ("GET", "/api/provider-usage/summary"),
    (
        "POST",
        "/api/provider-usage/codex/{account_id}/reset-credit",
    ),
    ("POST", "/api/provider-usage/ollama/session"),
    ("POST", "/api/provider-usage/ollama/api-key"),
    ("GET", "/api/providers"),
    ("POST", "/api/providers/{id}/update"),
    ("GET", "/api/providers/{id}/auth/status"),
    ("POST", "/api/providers/{id}/auth/login"),
    ("POST", "/api/providers/{id}/auth/login/input"),
    (
        "GET",
        "/api/providers/{id}/auth/login/terminal/{terminalId}",
    ),
    (
        "POST",
        "/api/providers/{id}/auth/login/terminal/{terminalId}",
    ),
    (
        "DELETE",
        "/api/providers/{id}/auth/login/terminal/{terminalId}",
    ),
    ("POST", "/api/providers/{id}/auth/logout"),
    ("POST", "/api/providers/omniroute/test"),
    ("POST", "/api/providers/backend/test"),
    ("POST", "/api/providers/models/reset"),
    ("GET", "/api/providers/{id}/models"),
];

// ---------------------------------------------------------------------------
// Account handlers
// ---------------------------------------------------------------------------

async fn list_accounts(State(state): State<ProviderRoutes>, headers: HeaderMap) -> Response {
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    let (accounts, provider_types) = match state.directory.as_ref() {
        Some(directory) => (
            directory.list_accounts(&user.id).await.unwrap_or_default(),
            directory.refresh_types(),
        ),
        None => (Vec::new(), Vec::new()),
    };
    ok_json(json!({
        "accounts": accounts.into_iter().map(|account| redact_value(&account)).collect::<Vec<_>>(),
        "providerTypes": provider_types
            .into_iter()
            .map(|kind| redact_value(&kind))
            .collect::<Vec<_>>(),
    }))
}

async fn create_account(
    State(state): State<ProviderRoutes>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    let directory = match state.directory() {
        Ok(directory) => directory.clone(),
        Err(response) => return response,
    };
    let payload = match auth::parse_body(body, &headers).await {
        Ok(payload) => payload,
        Err(response) => return *response,
    };
    let map = match payload {
        Value::Object(map) => map,
        _ => return fail(400, "Invalid request body"),
    };
    if let Err(response) = valid_account_create(&map) {
        return response;
    }
    match directory.create_account(&user.id, &map).await {
        Ok(account) => auth::response(201, json!({ "account": redact_value(&account) })),
        Err(error) => error.into_response(),
    }
}

async fn rename_account(
    State(state): State<ProviderRoutes>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    let directory = match state.directory() {
        Ok(directory) => directory.clone(),
        Err(response) => return response,
    };
    let payload = match auth::parse_body(body, &headers).await {
        Ok(payload) => payload,
        Err(response) => return *response,
    };
    let label = payload.get("label").and_then(Value::as_str).unwrap_or("");
    match directory.rename_account(&id, &user.id, label).await {
        Ok(account) => {
            crate::runtime::auto_provider::invalidate_auto_catalogs(&id, &user.id);
            ok_json(json!({"account": account}))
        }
        Err(error) => error.into_response(),
    }
}

async fn delete_account(
    State(state): State<ProviderRoutes>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    let directory = match state.directory() {
        Ok(directory) => directory.clone(),
        Err(response) => return response,
    };
    match directory.delete_account(&id, &user.id).await {
        Ok(true) => {
            crate::runtime::auto_provider::invalidate_auto_catalogs(&id, &user.id);
            ok_json(json!({ "ok": true }))
        }
        Ok(false) => fail(404, "Provider account not found"),
        Err(error) => error.into_response(),
    }
}

async fn connect_opencode_go(
    State(state): State<ProviderRoutes>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    let directory = match state.directory() {
        Ok(directory) => directory.clone(),
        Err(response) => return response,
    };
    let payload = match auth::parse_body(body, &headers).await {
        Ok(payload) => payload,
        Err(response) => return *response,
    };
    let map = match payload {
        Value::Object(map) => map,
        _ => return fail(400, "Invalid request body"),
    };
    if directory.get_account(&id, &user.id).await.is_none() {
        return fail(404, "Provider account not found");
    }
    match directory.connect_opencode_go(&id, &user.id, &map).await {
        Ok(account) => ok_json(account),
        Err(error) => error.into_response(),
    }
}

// ---------------------------------------------------------------------------
// Usage handlers
// ---------------------------------------------------------------------------

async fn list_usage(State(state): State<ProviderRoutes>, headers: HeaderMap) -> Response {
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    let listed = match state.directory.as_ref() {
        Some(directory) => directory.list_accounts(&user.id).await.ok(),
        None => None,
    };
    let account_ids: Vec<String> = listed
        .unwrap_or_default()
        .into_iter()
        .filter_map(|account| {
            account
                .get("id")
                .and_then(Value::as_str)
                .map(|id| id.to_string())
        })
        .take(MAX_USAGE_ACCOUNTS)
        .collect();
    let usage = match state.usage.as_ref() {
        Some(usage) => usage.list_for_user(&user.id, &account_ids).await,
        None => Vec::new(),
    };
    ok_json(json!({
        "usage": usage.into_iter().map(|row| redact_value(&row)).collect::<Vec<_>>(),
    }))
}

async fn usage_summary(
    State(state): State<ProviderRoutes>,
    headers: HeaderMap,
    uri: axum::http::Uri,
) -> Response {
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    let query = query_params(&uri);
    let profile = query.get("profileId").cloned();
    if profile.as_deref() == Some("") {
        return fail(400, "Invalid usage profile.");
    }
    let mode = parse_refresh_mode(query.get("refresh").map(String::as_str));
    let summary = match state.usage.as_ref() {
        Some(usage) => usage.summary(&user.id, mode, profile.clone()).await,
        None => Ok(json!({ "profiles": [] })),
    };
    match summary {
        Ok(ref summary)
            if profile.is_some() && summary["profiles"].as_array().is_none_or(Vec::is_empty) =>
        {
            fail(404, "Usage profile not found.")
        }
        Ok(summary) => summary_response(redact_value(&summary)),
        Err(error) => fail(500, redact_text(&error)),
    }
}

/// TS `reply.header("Cache-Control", "no-store")` before sending the summary.
fn summary_response(summary: Value) -> Response {
    let mut response = ok_json(summary);
    response.headers_mut().insert(
        "cache-control",
        axum::http::HeaderValue::from_static("no-store"),
    );
    response
}

fn unique_reset_credit_fields(text: &str) -> bool {
    #[derive(serde::Deserialize)]
    struct ResetFields {
        #[serde(rename = "idempotencyKey")]
        _key: Option<serde::de::IgnoredAny>,
        #[serde(rename = "creditId")]
        _credit: Option<serde::de::IgnoredAny>,
    }
    serde_json::from_str::<ResetFields>(text).is_ok()
}

async fn codex_reset_credit(
    State(state): State<ProviderRoutes>,
    Path(account_id): Path<String>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    let Some(directory) = state.directory.as_ref() else {
        return fail(503, "Provider accounts are unavailable");
    };
    let payload = match auth::parse_body_for_method_with_json_object_check(
        &axum::http::Method::POST,
        body,
        &headers,
        Some(unique_reset_credit_fields),
    )
    .await
    {
        Ok(payload) => payload,
        Err(response) => return *response,
    };
    let idempotency_key = match payload.get("idempotencyKey").and_then(Value::as_str) {
        Some(raw) if raw.encode_utf16().count() <= 128 => crate::text::js_trim(raw),
        _ => return fail(400, "An idempotency key is required."),
    };
    if idempotency_key.is_empty() {
        return fail(400, "An idempotency key is required.");
    }
    let credit_id = match payload.get("creditId") {
        None | Some(Value::Null) => None,
        Some(Value::String(value)) if value.encode_utf16().count() <= 256 => Some(value.as_str()),
        _ => return fail(400, "Invalid reset credit."),
    };
    match directory
        .consume_codex_reset_credit(&account_id, &user.id, idempotency_key, credit_id)
        .await
    {
        Ok(outcome) => ok_json(json!({ "outcome": outcome })),
        Err(error) => error.into_response(),
    }
}

async fn ollama_session(
    State(state): State<ProviderRoutes>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    let settings = match state.settings() {
        Ok(settings) => settings.clone(),
        Err(response) => return response,
    };
    let payload = match auth::parse_body(body, &headers).await {
        Ok(payload) => payload,
        Err(response) => return *response,
    };
    let session = match valid_ollama_session(payload.get("session")) {
        Ok(session) => session,
        Err(response) => return response,
    };
    if let Some(session) = session.as_deref() {
        let verified = match state.probes.as_ref() {
            Some(probes) => probes.verify_ollama_session(session).await,
            None => {
                Err("Could not verify this session. Your saved session has not changed.".into())
            }
        };
        if let Err(error) = verified {
            // Message is scrubbed: it may quote the upstream body verbatim.
            return fail(400, redact_text(&error));
        }
    }
    match settings
        .update_api_key(&user.id, "OLLAMA_SESSION_COOKIE", session)
        .await
    {
        Ok(()) => ok_json(json!({ "ok": true })),
        Err(error) => fail(500, redact_text(&error)),
    }
}

async fn ollama_api_key(
    State(state): State<ProviderRoutes>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    let settings = match state.settings() {
        Ok(settings) => settings.clone(),
        Err(response) => return response,
    };
    let payload = match auth::parse_body(body, &headers).await {
        Ok(payload) => payload,
        Err(response) => return *response,
    };
    let key = match valid_ollama_api_key(payload.get("apiKey")) {
        Ok(key) => key,
        Err(response) => return response,
    };
    let verified = match state.probes.as_ref() {
        Some(probes) => probes.verify_ollama_api_key(&key).await,
        None => Err("unavailable".to_string()),
    };
    if verified.is_err() {
        return fail(
            400,
            "Could not retrieve usage with this key. Check the key and connection, then try again. Your saved key has not changed.",
        );
    }
    match settings
        .update_api_key(&user.id, "OLLAMA_API_KEY", Some(key))
        .await
    {
        Ok(()) => ok_json(json!({ "ok": true })),
        Err(error) => fail(500, redact_text(&error)),
    }
}

// ---------------------------------------------------------------------------
// Provider handlers
// ---------------------------------------------------------------------------

/// List the caller's accounts and the providers visible on the gateway and
/// paired devices, grouped by the owning node.
async fn list_providers(
    State(state): State<ProviderRoutes>,
    uri: axum::http::Uri,
    headers: HeaderMap,
) -> Response {
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    let runtime = match state.runtime() {
        Ok(runtime) => runtime.clone(),
        Err(response) => return response,
    };
    let directory = state.directory.clone();
    let force = parse_fresh(query_params(&uri).get("fresh").map(String::as_str));
    let (gateway, paired) = tokio::join!(
        runtime.gateway_providers(&user.id, force),
        remote::probe(&state, &user.id),
    );
    let owner = user.id.clone();
    let recent = state
        .auth
        .worker()
        .run(move |db| {
            let since = (chrono::Utc::now() - chrono::Duration::days(90))
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
            let mut stmt = db.prepare(
                "SELECT m.usage_provider, count(*) FROM messages m
              JOIN sessions s ON s.id=m.session_id WHERE s.user_id=?1 AND m.role='assistant'
              AND m.created_at>=?2 AND typeof(m.usage_provider)='text' GROUP BY m.usage_provider",
            )?;
            Ok(stmt
                .query_map([owner, since], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
                })?
                .collect::<Result<HashMap<_, _>, _>>()?)
        })
        .await
        .unwrap_or_default();
    let accounts = match directory.as_ref() {
        Some(directory) => directory.list_accounts(&user.id).await.unwrap_or_default(),
        None => Vec::new(),
    };
    let updates = state
        .updates
        .as_ref()
        .filter(|_| state.update_checks_enabled);
    let mut providers: Vec<Value> = Vec::new();
    for entry in gateway().into_iter().filter(|entry| {
        entry
            .get("id")
            .and_then(Value::as_str)
            .map(|id| runtime.is_visible_to(id, &user.id))
            .unwrap_or(false)
    }) {
        let id = entry
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let info = entry;
        let icon = directory
            .as_ref()
            .and_then(|directory| directory.icon(info["providerType"].as_str().unwrap_or(&id)));
        let mut item = provider_entry(&info, icon.as_deref());
        let provider_type = info
            .get("providerType")
            .and_then(Value::as_str)
            .unwrap_or(&id);
        if let Some(update) = updates.and_then(|updates| updates.cached_status(provider_type))
            && let Value::Object(map) = &mut item
        {
            map.insert("update".into(), json!(update));
        }
        providers.push(item);
    }
    let remote = remote::append_listing(&state, &user.id, paired, &accounts, &mut providers);
    let accounts = accounts
        .into_iter()
        .map(|account| {
            let mut value = redact_value(&account);
            if let Value::Object(map) = &mut value {
                let node = account_node(Some(&account));
                map.insert("nodeId".into(), Value::String(node.clone()));
                if !map.contains_key("nodeName") {
                    map.insert("nodeName".into(), Value::String(node));
                }
            }
            value
        })
        .collect::<Vec<_>>();
    for provider in &mut providers {
        let count = provider["id"]
            .as_str()
            .and_then(|id| recent.get(id))
            .copied()
            .unwrap_or(0);
        provider["recentReplies"] = json!(count);
    }
    ok_json(json!({
        "providers": providers,
        "accounts": accounts,
        "remoteProviders": remote,
    }))
}

async fn update_provider(
    State(state): State<ProviderRoutes>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    let account = match &state.directory {
        Some(directory) => directory.get_account(&id, &user.id).await,
        None => None,
    };
    if let Some(account) = &account
        && !remote::owner_account(&state, &user.id, account)
    {
        return fail(404, "Unknown provider");
    }
    let provider = state
        .providers
        .as_ref()
        .and_then(|runtime| runtime.info(&id, &user.id));
    if account.is_none() && provider.is_none() {
        return fail(404, format!("Unknown provider: {id}"));
    }
    let provider_type = account
        .as_ref()
        .and_then(|value| value["providerType"].as_str())
        .or_else(|| {
            provider
                .as_ref()
                .and_then(|value| value["providerType"].as_str())
        })
        .unwrap_or(&id);
    if !supports_provider_update(provider_type) {
        return fail(
            404,
            format!("Updates are not supported for provider {provider_type}"),
        );
    }
    let node = account_node(account.as_ref());
    if node == GATEWAY_NODE_NAME {
        let Some(updates) = &state.updates else {
            return fail(503, "Provider update is unavailable");
        };
        return match updates.update(provider_type).await {
            Ok(result) => ok_json(json!(result)),
            Err(error) => fail(500, redact_text(&error.message)),
        };
    }
    let Some(account) = account else {
        return fail(404, "Unknown provider");
    };
    match remote::request(&state, &user.id, &account, "update", None).await {
        Ok(result) => {
            state
                .remote_updates
                .record_explicit(&user.id, &account, &result);
            ok_json(result)
        }
        Err(FilesystemRequestError::Permission) => fail(403, "Remote node agent permission denied"),
        Err(FilesystemRequestError::Remote(error)) => fail(500, redact_text(&error)),
        Err(_) => fail(503, "Remote provider update is unavailable"),
    }
}

async fn auth_status(
    State(state): State<ProviderRoutes>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    let runtime = match state.runtime() {
        Ok(runtime) => runtime.clone(),
        Err(response) => return response,
    };
    if let Some(account) = remote::account(&state, &user.id, &id).await {
        return match remote::auth_status(&state, &user.id, &account).await {
            Ok(status) => ok_json(json!(status)),
            Err(error) => remote::auth_error(error),
        };
    }
    if runtime.info(&id, &user.id).is_none() {
        return fail(404, format!("Unknown provider: {id}"));
    }
    match runtime.auth_status(&id, &user.id).await {
        Ok(Some(status)) => ok_json(json!(status)),
        Ok(None) => fail(501, format!("Provider {id} does not support auth status")),
        Err(_) => fail(500, "Failed to check provider auth status."),
    }
}

async fn auth_login(
    State(state): State<ProviderRoutes>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    let runtime = match state.runtime() {
        Ok(runtime) => runtime.clone(),
        Err(response) => return response,
    };
    let account = remote::account(&state, &user.id, &id).await;
    if account.is_none() && runtime.info(&id, &user.id).is_none() {
        return fail(404, format!("Unknown provider: {id}"));
    }
    let result = if let Some(account) = &account {
        match remote::command(&state, &user.id, account, "start-login").await {
            Ok(result) => Ok(Some(result)),
            Err(error) => return remote::auth_error(error),
        }
    } else {
        runtime.start_login(&id, &user.id).await
    };
    if matches!(&result, Ok(Some(outcome)) if outcome.ok) {
        runtime.reset_models(&user.id);
        let hub = state.ws_hub.lock().unwrap().clone();
        if let Some(hub) = hub {
            state.login_watches.watch(
                (user.id, id.clone()),
                runtime,
                hub,
                account.map(|account| (state.clone(), account)),
            );
        }
    }
    auth_command_response(result, &id, "login")
}

/// Message the web UI shows for an expired or foreign login terminal. Another user's
/// terminal id is reported exactly like a missing one, so ids cannot be probed.
const LOGIN_TERMINAL_MISSING: &str =
    "OpenCode login is no longer available. Start a new login to try again.";

/// Largest browser-safe integer, matching `Number.isSafeInteger` in the Node route.
const MAX_SAFE_CURSOR: u64 = 9_007_199_254_740_991;

fn no_store(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

fn login_terminal_missing() -> Response {
    no_store(fail(404, LOGIN_TERMINAL_MISSING))
}

/// Resolve `:id`/`:terminalId` for the authenticated user. Returns `Err` with the response
/// to send when the provider or terminal is not visible to this user.
fn resolve_login_terminal(
    state: &ProviderRoutes,
    user: &str,
    provider_id: &str,
    terminal_id: &str,
) -> Result<Arc<crate::providers::login_terminal::LoginTerminal>, Response> {
    let runtime = state.runtime()?;
    if runtime.info(provider_id, user).is_none() {
        return Err(login_terminal_missing());
    }
    LoginTerminals::global()
        .get(provider_id, user, terminal_id)
        .ok_or_else(login_terminal_missing)
}

/// `GET /api/providers/:id/auth/login/terminal/:terminalId` — poll the login screen.
///
/// `?cursor=` is the cursor from the previous poll (defaults to 0), and the reply is
/// `{ output, cursor, status, message? }`. Completing a login invalidates the provider
/// snapshot and emits `provider.auth.changed` once.
async fn auth_login_terminal_read(
    State(state): State<ProviderRoutes>,
    Path((id, terminal_id)): Path<(String, String)>,
    uri: axum::http::Uri,
    headers: HeaderMap,
) -> Response {
    let query = query_params(&uri);
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(response) => return no_store(*response),
    };
    let terminal = match resolve_login_terminal(&state, &user.id, &id, &terminal_id) {
        Ok(terminal) => terminal,
        Err(response) => return response,
    };
    let cursor = match query.get("cursor").map(|raw| raw.trim()) {
        None | Some("") => 0usize,
        Some(raw) => match raw.parse::<u64>() {
            Ok(value) if value <= MAX_SAFE_CURSOR => value as usize,
            _ => return no_store(fail(400, "Invalid login terminal cursor.")),
        },
    };
    let update = terminal.read(Some(cursor));
    if update.status == "completed"
        && terminal.mark_reported()
        && let Ok(runtime) = state.runtime()
    {
        runtime.reset_models(&user.id);
        let hub = state.ws_hub.lock().unwrap().clone();
        if let Some(hub) = hub {
            hub.broadcast_user_event(
                &user.id,
                json!({
                    "type": "provider.auth.changed",
                    "sessionId": "",
                    "timestamp": crate::security::protocols::now_iso8601(),
                    "payload": {"providerId": id},
                }),
            );
        }
    }
    no_store(ok_json(update.to_json()))
}

/// `POST /api/providers/:id/auth/login/terminal/:terminalId` — keystrokes or a resize.
///
/// The body is either `{"data": "..."}` (up to 8192 characters) or
/// `{"cols": 16..=240, "rows": 5..=80}`. Success is `204`.
async fn auth_login_terminal_input(
    State(state): State<ProviderRoutes>,
    Path((id, terminal_id)): Path<(String, String)>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(response) => return no_store(*response),
    };
    let terminal = match resolve_login_terminal(&state, &user.id, &id, &terminal_id) {
        Ok(terminal) => terminal,
        Err(response) => return response,
    };
    let payload = match auth::parse_body(body, &headers).await {
        Ok(payload) => payload,
        Err(response) => return no_store(*response),
    };
    let data = payload.get("data").and_then(|value| value.as_str());
    let cols = payload.get("cols").and_then(|value| value.as_i64());
    let rows = payload.get("rows").and_then(|value| value.as_i64());
    match (data, cols, rows) {
        (Some(data), _, _) if !data.is_empty() && data.len() <= 8192 => {
            terminal.write(data);
        }
        (_, Some(cols), Some(rows)) if (16..=240).contains(&cols) && (5..=80).contains(&rows) => {
            terminal.resize(cols as u16, rows as u16);
        }
        _ => return no_store(fail(400, "Invalid login terminal input.")),
    }
    no_store(StatusCode::NO_CONTENT.into_response())
}

/// `DELETE /api/providers/:id/auth/login/terminal/:terminalId` — abandon the login.
async fn auth_login_terminal_close(
    State(state): State<ProviderRoutes>,
    Path((id, terminal_id)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(response) => return no_store(*response),
    };
    let terminal = match resolve_login_terminal(&state, &user.id, &id, &terminal_id) {
        Ok(terminal) => terminal,
        Err(response) => return response,
    };
    terminal.close();
    LoginTerminals::global().remove(&terminal_id);
    no_store(StatusCode::NO_CONTENT.into_response())
}

async fn auth_login_input(
    State(state): State<ProviderRoutes>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    let runtime = match state.runtime() {
        Ok(runtime) => runtime.clone(),
        Err(response) => return response,
    };
    let account = remote::account(&state, &user.id, &id).await;
    if account.is_none() && runtime.info(&id, &user.id).is_none() {
        return fail(404, "Unknown provider");
    }
    let payload = match auth::parse_body(body, &headers).await {
        Ok(payload) => payload,
        Err(response) => return *response,
    };
    let code = match valid_code_input(payload.get("code")) {
        Ok(code) => code,
        Err(response) => return response,
    };
    if let Some(account) = account {
        return remote::login_input(&state, &user.id, &account, &code).await;
    }
    if runtime.send_login_input(&id, &user.id, &code) {
        ok_json(json!({ "ok": true }))
    } else {
        // Never echo the submitted code back, not even in the failure message.
        fail(400, "Provider is not waiting for a code")
    }
}

async fn auth_logout(
    State(state): State<ProviderRoutes>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    let runtime = match state.runtime() {
        Ok(runtime) => runtime.clone(),
        Err(response) => return response,
    };
    let account = remote::account(&state, &user.id, &id).await;
    if account.is_none() && runtime.info(&id, &user.id).is_none() {
        return fail(404, format!("Unknown provider: {id}"));
    }
    state.login_watches.cancel(&(user.id.clone(), id.clone()));
    let result = if let Some(account) = &account {
        match remote::command(&state, &user.id, account, "logout").await {
            Ok(result) => Ok(Some(result)),
            Err(error) => return remote::auth_error(error),
        }
    } else {
        runtime.logout(&id, &user.id).await
    };
    if matches!(&result, Ok(Some(outcome)) if outcome.ok) {
        runtime.reset_models(&user.id);
    }
    auth_command_response(result, &id, "logout")
}

fn auth_command_response(
    result: Result<Option<AuthResult>, String>,
    id: &str,
    operation: &str,
) -> Response {
    match result {
        Ok(Some(result)) => {
            let status = if result.ok {
                200
            } else if result.status == "unsupported" {
                501
            } else {
                500
            };
            let payload = if operation == "login" {
                let Ok(login) =
                    crate::runtime::api_contracts::ProviderLoginResult::try_from(result)
                else {
                    return fail(500, "Invalid provider login response");
                };
                json!(login)
            } else {
                json!(result)
            };
            auth::response(status, redact_value(&payload))
        }
        Ok(None) => fail(501, format!("Provider {id} does not support {operation}")),
        Err(_) => fail(500, format!("Provider {operation} failed")),
    }
}

/// TS `(request.body as Record<string, unknown> | undefined) ?? {}`.
async fn parse_probe_body(body: Body) -> Result<Map<String, Value>, Response> {
    let bytes = axum::body::to_bytes(body, 64 * 1024)
        .await
        .map_err(|_| probe_error(400, "Invalid request body"))?;
    if bytes.is_empty() {
        return Ok(Map::new());
    }
    match serde_json::from_slice::<Value>(&bytes) {
        Ok(Value::Object(map)) => Ok(map),
        Ok(Value::Null) => Ok(Map::new()),
        _ => Err(probe_error(400, "Invalid request body")),
    }
}

/// TS `POST /api/providers/omniroute/test`: the draft base URL and key from the
/// body win over the saved settings, which win over the gateway configuration.
async fn omniroute_test(
    State(state): State<ProviderRoutes>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    let body = match parse_probe_body(body).await {
        Ok(body) => body,
        Err(response) => return response,
    };
    let Some(probes) = state.probes.as_ref() else {
        return probe_error(503, "Probing is unavailable");
    };
    let saved = match state.settings.as_ref() {
        Some(settings) => settings.api_keys(&user.id).await,
        None => Map::new(),
    };
    let saved_text = |name: &str| {
        saved
            .get(name)
            .and_then(Value::as_str)
            .map(js_trim)
            .filter(|value| !value.is_empty())
    };
    let (default_base, default_key) = probes.omniroute_defaults();
    let raw_base = normalize_jait_backend_base_url(
        text_field(&body, &["base_url", "baseUrl"])
            .or_else(|| saved_text("OMNIROUTE_BASE_URL"))
            .unwrap_or(&default_base),
        None,
    );
    let api_key = text_field(&body, &["api_key", "apiKey"])
        .or_else(|| saved_text("OMNIROUTE_API_KEY"))
        .unwrap_or(&default_key)
        .to_owned();
    let base_url = match probe_url(&raw_base) {
        Ok(base_url) => base_url,
        Err(message) => return probe_error(400, message),
    };
    match probes.probe_omniroute(&base_url, &api_key).await {
        Ok(payload) => ok_json(payload),
        Err(error) => probe_error(502, error),
    }
}

/// TS `POST /api/providers/backend/test`: any Jait backend through its model catalogue.
async fn backend_test(
    State(state): State<ProviderRoutes>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let _user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    let body = match parse_probe_body(body).await {
        Ok(body) => body,
        Err(response) => return response,
    };
    let requested = text_field(&body, &["backend", "type", "kind"]).unwrap_or_default();
    let Some(backend) = JaitBackend::parse(requested) else {
        let shown = if requested.is_empty() {
            "(empty)"
        } else {
            requested
        };
        return probe_error(400, format!("Unknown backend type: {shown}"));
    };
    let raw_base = normalize_jait_backend_base_url(
        text_field(&body, &["base_url", "baseUrl"]).unwrap_or(backend.default_base_url()),
        Some(backend),
    );
    let api_key = text_field(&body, &["api_key", "apiKey"])
        .unwrap_or_default()
        .to_owned();
    let model = text_field(&body, &["model"]).unwrap_or_default().to_owned();
    if backend == JaitBackend::OpenCodeGo && api_key.is_empty() {
        return probe_error(400, "Enter your OpenCode Go API key before testing.");
    }
    let base_url = match probe_url(&raw_base) {
        Ok(base_url) => base_url,
        Err(message) => return probe_error(400, message),
    };
    let Some(probes) = state.probes.as_ref() else {
        return probe_error(503, "Probing is unavailable");
    };
    let probe = BackendProbe {
        backend,
        base_url,
        api_key,
        model,
    };
    match probes.probe_backend(probe).await {
        Ok(payload) => ok_json(payload),
        Err(error) => probe_error(502, error),
    }
}

async fn models_reset(State(state): State<ProviderRoutes>, headers: HeaderMap) -> Response {
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    match state.runtime() {
        Ok(runtime) => {
            runtime.reset_models(&user.id);
            ok_json(json!({ "ok": true }))
        }
        Err(response) => response,
    }
}

pub(super) fn is_terminal_chat_provider(id: &str) -> bool {
    matches!(id, "jait" | "auto")
}

impl ProviderRoutes {
    pub(super) fn terminal_catalog(&self, user: &str) -> Response {
        let runtime = match self.runtime() {
            Ok(runtime) => runtime,
            Err(response) => return response,
        };
        let mut providers = Vec::new();
        if let Some(info) = runtime.info("jait", user) {
            providers.push(provider_entry(&info, None));
        }
        if !providers.is_empty() {
            providers.push(provider_entry(
                &json!({
                    "id":"auto",
                    "name":"Auto",
                    "description":"Automatically select a model for this message.",
                    "installed":true,
                    "available":true,
                }),
                None,
            ));
        }
        ok_json(json!({"providers":providers}))
    }

    pub(super) async fn terminal_models(
        &self,
        user: &str,
        id: &str,
        uri: &axum::http::Uri,
    ) -> Response {
        match id {
            "auto" => ok_json(json!({"models":[]})),
            "jait" => match self.runtime() {
                Ok(runtime) => list_gateway_models(self, runtime, user, id, uri).await,
                Err(response) => response,
            },
            _ => fail(404, "Unknown provider"),
        }
    }
}

async fn list_models(
    State(state): State<ProviderRoutes>,
    Path(id): Path<String>,
    headers: HeaderMap,
    uri: axum::http::Uri,
) -> Response {
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    let runtime = match state.runtime() {
        Ok(runtime) => runtime.clone(),
        Err(response) => return response,
    };
    if let Some(account) = remote::account(&state, &user.id, &id).await {
        return remote::models(&state, &user.id, &account).await;
    }
    list_gateway_models(&state, &runtime, &user.id, &id, &uri).await
}

async fn list_gateway_models(
    state: &ProviderRoutes,
    runtime: &Arc<dyn ProviderRuntime>,
    user: &str,
    id: &str,
    uri: &axum::http::Uri,
) -> Response {
    if runtime.info(id, user).is_none() {
        return fail(404, "Unknown provider");
    }
    let mut refresh = uri
        .query()
        .into_iter()
        .flat_map(|query| url::form_urlencoded::parse(query.as_bytes()))
        .filter_map(|(name, value)| (name == "refresh").then_some(value));
    let refresh_ollama =
        id == "jait" && refresh.next().as_deref() == Some("true") && refresh.next().is_none();
    match runtime.list_models(id, user, refresh_ollama).await {
        Ok(models) => {
            let mut payload = Map::new();
            if id == "jait"
                && let Some(settings) = &state.settings
                && let Some(preferences) = settings.model_preferences(user).await
            {
                payload.insert("currentBackend".into(), json!(preferences.backend));
                if !preferences.recent_models.is_empty() {
                    let available: HashSet<_> = models
                        .iter()
                        .filter_map(|model| model["id"].as_str())
                        .collect();
                    let recent: Vec<_> = preferences
                        .recent_models
                        .into_iter()
                        .filter(|id| available.contains(id.as_str()))
                        .take(5)
                        .collect();
                    payload.insert("recentModels".into(), json!(recent));
                }
            }
            payload.insert("models".into(), Value::Array(models));
            let mut response = ok_json(redact_value(&Value::Object(payload)));
            if id == "jait" {
                response.headers_mut().insert(
                    axum::http::header::CACHE_CONTROL,
                    axum::http::HeaderValue::from_static("no-store"),
                );
            }
            response
        }
        Err(error) => fail(502, redact_text(&error)),
    }
}

/// Persists provider API keys in the user's `user_settings` row.
pub struct DbSettingsStore {
    db: crate::db::worker::DatabaseWorker,
}

impl DbSettingsStore {
    pub fn new(auth: &AuthState) -> Self {
        Self { db: auth.worker() }
    }
}

impl SettingsStore for DbSettingsStore {
    fn api_keys(&self, user: &str) -> BoxFuture<'static, Map<String, Value>> {
        let (db, user) = (self.db.clone(), user.to_owned());
        Box::pin(async move {
            db.run(move |db| Ok(crate::services::users::UserService::new(db).get_settings(&user)?))
                .await
                .map(|settings| {
                    settings
                        .api_keys
                        .into_iter()
                        .map(|(key, value)| (key, Value::String(value)))
                        .collect()
                })
                .unwrap_or_default()
        })
    }
    fn model_preferences(&self, user: &str) -> BoxFuture<'static, Option<ModelPreferences>> {
        let (db, user) = (self.db.clone(), user.to_owned());
        Box::pin(async move {
            db.run(move |db| {
                let settings = crate::services::users::UserService::new(db).get_settings(&user)?;
                Ok(ModelPreferences {
                    backend: settings.jait_backend,
                    recent_models: settings.recent_models,
                })
            })
            .await
            .ok()
        })
    }
    fn update_api_key(
        &self,
        user: &str,
        key: &'static str,
        value: Option<String>,
    ) -> BoxFuture<'static, Result<(), String>> {
        let (db, user) = (self.db.clone(), user.to_owned());
        Box::pin(async move {
            db.run(move |db| {
                let users = crate::services::users::UserService::new(db);
                let mut keys = users.get_settings(&user)?.api_keys;
                match value {
                    Some(value) => {
                        keys.insert(key.to_owned(), value);
                    }
                    None => {
                        keys.remove(key);
                    }
                }
                users.update_settings(
                    &user,
                    crate::services::users::UserSettingsPatch {
                        api_keys: Some(keys),
                        ..Default::default()
                    },
                )?;
                Ok(())
            })
            .await
            .map_err(|error| error.to_string())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use serde_json::json;

    async fn body_json(response: Response) -> Value {
        let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
            .await
            .expect("response body");
        serde_json::from_slice(&bytes).expect("json body")
    }

    fn status(response: &Response) -> u16 {
        response.status().as_u16()
    }

    #[tokio::test]
    async fn login_terminal_response_keeps_the_owned_id_and_redacts_secrets() {
        let result = AuthResult {
            ok: true,
            status: "started".into(),
            provider_id: "local".into(),
            message: "Hello sk-test-example123".into(),
            details: crate::providers::provider_auth::DeviceAuthDetails {
                terminal_id: Some("terminal-1".into()),
                ..Default::default()
            },
            raw_output: None,
        };
        let response = auth_command_response(Ok(Some(result.clone())), "local", "login");
        assert_eq!(status(&response), 200);
        let body = body_json(response).await;
        assert_eq!(body["terminalId"], "terminal-1");
        assert_eq!(body["status"], "started");
        assert!(!body.to_string().contains("sk-test-example123"));
        let invalid = AuthResult {
            status: "unexpected".into(),
            ..result
        };
        let rejected = auth_command_response(Ok(Some(invalid)), "local", "login");
        assert_eq!(status(&rejected), 500);
        assert!(body_json(rejected).await.get("terminalId").is_none());
    }

    #[tokio::test]
    async fn login_watch_invalidates_only_the_owner_on_failure_or_success() {
        use tokio::sync::mpsc;
        struct Probe(
            Option<bool>,
            Option<&'static str>,
            mpsc::UnboundedSender<String>,
        );
        impl ProviderRuntime for Probe {
            fn auth_status(
                &self,
                id: &str,
                user: &str,
            ) -> BoxFuture<'static, Result<Option<ProviderAuthStatus>, String>> {
                assert_eq!((id, user), ("account", "owner"));
                let status = ProviderAuthStatus {
                    capabilities: crate::providers::provider_auth::NO_PROVIDER_AUTH,
                    authenticated: self.0,
                    username: None,
                    detail: None,
                    login_error: self.1.map(str::to_owned),
                };
                Box::pin(async move { Ok(Some(status)) })
            }
            fn reset_models(&self, user: &str) {
                self.2.send(user.to_owned()).unwrap();
            }
        }
        let hub = Arc::new(WsHub::new(Default::default()));
        for (authenticated, login_error) in [(Some(true), None), (None, Some("failed"))] {
            let (tx, mut rx) = mpsc::unbounded_channel();
            let watches = ProviderLoginWatches::default();
            let key = ("owner".into(), "account".into());
            watches.watch(
                key.clone(),
                Arc::new(Probe(authenticated, login_error, tx)),
                hub.clone(),
                None,
            );
            assert_eq!(
                tokio::time::timeout(Duration::from_secs(2), rx.recv())
                    .await
                    .unwrap()
                    .as_deref(),
                Some("owner")
            );
            assert!(watches.0.lock().unwrap().active.is_empty());
            assert!(rx.try_recv().is_err());
        }
    }

    #[test]
    fn route_table_matches_typescript() {
        let mut seen: Vec<(&str, &str)> = ROUTE_TABLE.to_vec();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), ROUTE_TABLE.len(), "duplicate method+path pair");
        // The reference registers GET, POST and DELETE for the same login terminal URL.
        assert_eq!(seen.len(), 23);
        for method in ["GET", "POST", "DELETE"] {
            assert!(ROUTE_TABLE.contains(&(
                method,
                "/api/providers/{id}/auth/login/terminal/{terminalId}"
            )));
        }
        assert!(ROUTE_TABLE.contains(&(
            "POST",
            "/api/provider-usage/codex/{account_id}/reset-credit"
        )));
        assert!(ROUTE_TABLE.contains(&("GET", "/api/provider-accounts")));
        assert!(ROUTE_TABLE.contains(&("POST", "/api/provider-accounts/{id}/opencode-go")));
        assert!(ROUTE_TABLE.contains(&("GET", "/api/provider-usage/summary")));
        assert!(ROUTE_TABLE.contains(&("POST", "/api/provider-usage/ollama/session")));
        assert!(ROUTE_TABLE.contains(&("POST", "/api/providers/{id}/auth/login/input")));
        assert!(ROUTE_TABLE.contains(&("POST", "/api/providers/models/reset")));
        assert!(ROUTE_TABLE.contains(&("GET", "/api/providers/{id}/models")));
    }

    #[test]
    fn redact_text_masks_api_key_prefixes() {
        let text = "failed with sk-live-abc123DEF and AIzaSyD-1234567890 plus ghp_zzz999";
        let redacted = redact_text(text);
        assert!(!redacted.contains("sk-live-abc123DEF"));
        assert!(!redacted.contains("AIzaSyD-1234567890"));
        assert!(!redacted.contains("ghp_zzz999"));
        assert_eq!(redacted.matches("[redacted]").count(), 3);
        assert!(redacted.starts_with("failed with sk-[redacted]"));
    }

    #[test]
    fn redact_text_masks_bearer_and_jwt() {
        let jwt = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0In0.c2lnbmF0dXJlLXZhbHVl";
        let text = format!("Authorization: Bearer abc.def-123 token={jwt}");
        let redacted = redact_text(&text);
        assert!(!redacted.contains("abc.def-123"));
        assert!(!redacted.contains(jwt));
        assert_eq!(redacted.matches("[redacted]").count(), 2);
    }

    #[test]
    fn redact_value_masks_nested_secret_keys() {
        let payload = json!({
            "id": "openai",
            "apiKey": "sk-abc",
            "oauth": { "accessToken": "tok", "code": "0/abc", "expiresAt": 12 },
            "accounts": [{ "label": "work", "session": "cookie", "notes": "call sk-xyz" }],
            "ok": true,
        });
        let redacted = redact_value(&payload);
        assert_eq!(redacted["apiKey"], json!("[redacted]"));
        assert_eq!(redacted["oauth"]["accessToken"], json!("[redacted]"));
        assert_eq!(redacted["oauth"]["code"], json!("[redacted]"));
        assert_eq!(redacted["oauth"]["expiresAt"], json!(12));
        assert_eq!(redacted["accounts"][0]["session"], json!("[redacted]"));
        assert_eq!(redacted["accounts"][0]["label"], json!("work"));
        assert!(
            redacted["accounts"][0]["notes"]
                .as_str()
                .expect("notes")
                .contains("[redacted]")
        );
        assert_eq!(redacted["ok"], json!(true));
        assert!(redacted.to_string().find("sk-abc").is_none());
        assert!(redacted.to_string().find("sk-xyz").is_none());
    }

    #[test]
    fn is_secret_key_keeps_user_facing_device_codes() {
        assert!(is_secret_key("apiKey"));
        assert!(is_secret_key("OLLAMA_API_KEY"));
        assert!(is_secret_key("Authorization"));
        assert!(is_secret_key("sessionCookie"));
        assert!(is_secret_key("refresh_token"));
        assert!(!is_secret_key("deviceCode"));
        assert!(!is_secret_key("userCode"));
        assert!(!is_secret_key("verificationUri"));
        assert!(!is_secret_key("label"));
    }

    #[tokio::test]
    async fn valid_code_input_rejects_blank_and_non_string() {
        for value in [
            json!(""),
            json!("   "),
            json!("\u{feff}\u{feff}"),
            json!(12),
            json!(null),
        ] {
            let response = valid_code_input(Some(&value)).expect_err("must reject");
            assert_eq!(status(&response), 400);
            let body = body_json(response).await;
            assert_eq!(body["error"], json!("Missing or empty code"));
        }
        let response = valid_code_input(None).expect_err("missing field");
        assert_eq!(status(&response), 400);
    }

    #[test]
    fn valid_code_input_trims_and_bounds_length() {
        assert_eq!(
            valid_code_input(Some(&json!("  abc-123 \n"))).expect("accepted"),
            "abc-123"
        );
        let too_long = "x".repeat(MAX_CREDENTIAL_INPUT + 1);
        let response = valid_code_input(Some(&json!(too_long))).expect_err("too long");
        assert_eq!(status(&response), 400);
    }

    #[tokio::test]
    async fn valid_ollama_api_key_uses_typescript_message() {
        for value in [json!(""), json!("  "), json!(false), json!(4097_usize)] {
            let response = valid_ollama_api_key(Some(&value)).expect_err("must reject");
            assert_eq!(status(&response), 400);
            let body = body_json(response).await;
            assert_eq!(body["error"], json!("Enter an Ollama Cloud API key."));
        }
        assert_eq!(
            valid_ollama_api_key(Some(&json!(" ollama-key "))).expect("accepted"),
            "ollama-key"
        );
        let oversized = json!("k".repeat(MAX_CREDENTIAL_INPUT + 1));
        assert_eq!(
            status(&valid_ollama_api_key(Some(&oversized)).expect_err("too long")),
            400
        );
    }

    #[test]
    fn valid_ollama_session_clears_on_null() {
        assert_eq!(
            status(&valid_ollama_session(None).expect_err("missing session")),
            400
        );
        assert_eq!(
            valid_ollama_session(Some(&json!(null))).expect("null clears"),
            None
        );
        assert_eq!(
            valid_ollama_session(Some(&json!(" __Secure-session=cookie-value "))).expect("string"),
            Some("cookie-value".to_string())
        );
        let response = valid_ollama_session(Some(&json!({"cookie": "x"}))).expect_err("object");
        assert_eq!(status(&response), 400);
    }

    #[tokio::test]
    async fn valid_account_create_requires_provider_type() {
        let mut body = Map::new();
        let response = valid_account_create(&body).expect_err("missing type");
        assert_eq!(status(&response), 400);
        let payload = body_json(response).await;
        assert_eq!(payload["error"], json!("Missing provider type"));

        body.insert("providerType".into(), json!("   "));
        assert_eq!(
            status(&valid_account_create(&body).expect_err("blank")),
            400
        );

        body.insert("providerType".into(), json!(" opencode-go "));
        body.insert("label".into(), json!(" primary "));
        let (provider_type, label) = valid_account_create(&body).expect("valid");
        assert_eq!(provider_type, "opencode-go");
        assert_eq!(label, "primary");

        body.insert("label".into(), json!(42));
        assert_eq!(
            status(&valid_account_create(&body).expect_err("bad label")),
            400
        );
    }

    #[tokio::test]
    async fn validate_base_url_rejects_credentials_and_bad_schemes() {
        assert_eq!(
            validate_base_url(" https://api.example.com/v1/ ").expect("ok"),
            "https://api.example.com/v1"
        );
        for bad in [
            "",
            "file:///etc/passwd",
            "ftp://example.com",
            "https://",
            "https://user:pw@example.com",
            "http://token@example.com/v1",
        ] {
            let response = validate_base_url(bad).expect_err("must reject");
            assert_eq!(status(&response), 400, "accepted {bad}");
        }
        let too_long = format!("https://example.com/{}", "a".repeat(2048));
        assert_eq!(
            status(&validate_base_url(&too_long).expect_err("long")),
            400
        );
    }

    #[test]
    fn refresh_mode_and_fresh_query_parsing() {
        assert_eq!(parse_refresh_mode(Some("0")), RefreshMode::Cached);
        assert_eq!(parse_refresh_mode(Some("force")), RefreshMode::Force);
        assert_eq!(parse_refresh_mode(None), RefreshMode::Refresh);
        assert_eq!(parse_refresh_mode(Some("yes")), RefreshMode::Refresh);
        assert!(parse_fresh(Some("1")));
        assert!(parse_fresh(Some("true")));
        assert!(!parse_fresh(Some("0")));
        assert!(!parse_fresh(None));
    }

    #[test]
    fn account_node_defaults_to_gateway() {
        assert_eq!(account_node(None), GATEWAY_NODE_NAME);
        assert_eq!(account_node(Some(&json!({}))), GATEWAY_NODE_NAME);
        assert_eq!(
            account_node(Some(&json!({ "nodeId": "" }))),
            GATEWAY_NODE_NAME
        );
        assert_eq!(account_node(Some(&json!({ "nodeId": "desk" }))), "desk");
    }

    #[test]
    fn provider_entry_stamps_visibility_metadata_and_redacts() {
        let info = json!({
            "id": "anthropic",
            "name": "Anthropic",
            "auth": { "apiKey": "sk-ant-secret" },
            "icon": "old",
        });
        let entry = provider_entry(&info, Some("data:image/svg+xml,new"));
        assert_eq!(entry["nodeId"], json!(GATEWAY_NODE_NAME));
        assert_eq!(entry["nodeName"], json!(GATEWAY_NODE_NAME));
        assert_eq!(entry["icon"], json!("data:image/svg+xml,new"));
        assert_eq!(entry["auth"]["apiKey"], json!("[redacted]"));

        let kept = provider_entry(&info, Some(""));
        assert_eq!(kept["icon"], json!("old"), "empty icon keeps adapter value");

        let scalar = provider_entry(&json!("plain"), None);
        assert_eq!(scalar["id"], json!("plain"));
        assert_eq!(scalar["nodeId"], json!(GATEWAY_NODE_NAME));
    }

    #[tokio::test]
    async fn probe_body_reads_the_settings_page_fields_and_bounds_the_request() {
        let body = Body::from(
            r#"{"backend":" ollama ","base_url":" http://x.test ","apiKey":" k ","model":" "}"#,
        );
        let fields = parse_probe_body(body).await.expect("parsed");
        assert_eq!(text_field(&fields, &["backend", "type"]), Some("ollama"));
        assert_eq!(
            text_field(&fields, &["base_url", "baseUrl"]),
            Some("http://x.test")
        );
        assert_eq!(text_field(&fields, &["api_key", "apiKey"]), Some("k"));
        assert_eq!(text_field(&fields, &["model"]), None, "blank is absent");

        assert!(
            parse_probe_body(Body::empty())
                .await
                .expect("empty")
                .is_empty()
        );
        assert!(
            parse_probe_body(Body::from("null"))
                .await
                .expect("null")
                .is_empty()
        );

        for rejected in ["not json", "[]", "\"text\""] {
            let response = parse_probe_body(Body::from(rejected))
                .await
                .expect_err("not an object");
            assert_eq!(status(&response), 400, "{rejected}");
            assert_eq!(
                body_json(response).await,
                json!({ "ok": false, "error": "Invalid request body" })
            );
        }

        let oversized = format!("{{\"base_url\":\"{}\"}}", "a".repeat(70 * 1024));
        let response = parse_probe_body(Body::from(oversized))
            .await
            .expect_err("body cap");
        assert_eq!(status(&response), 400);
    }

    #[test]
    fn probe_url_only_lets_a_parseable_http_url_through() {
        assert_eq!(
            probe_url("http://127.0.0.1:11434/v1"),
            Ok("http://127.0.0.1:11434/v1".to_owned())
        );
        assert_eq!(
            probe_url("file:///etc/passwd"),
            Err("Base URL must be an http(s) URL".to_owned())
        );
        assert_eq!(
            probe_url("http://user:pass@host/v1"),
            Err("Base URL must not contain credentials".to_owned())
        );
        // A bare word is normalized to http by the route; an unparseable host stays refused.
        assert_eq!(
            probe_url("http://not a url"),
            Err("Not a valid URL: http://not a url".to_owned())
        );
    }

    #[tokio::test]
    async fn probe_errors_carry_ok_false_and_scrub_secrets() {
        let response = probe_error(400, "key sk-live-123456 rejected");
        assert_eq!(status(&response), 400);
        let payload = body_json(response).await;
        assert_eq!(payload["ok"], json!(false));
        assert_eq!(payload["error"], json!("key sk-[redacted] rejected"));
    }

    #[tokio::test]
    async fn fail_and_ok_envelopes_match_typescript_shapes() {
        let response = fail(404, "Unknown provider");
        assert_eq!(status(&response), 404);
        assert_eq!(
            response
                .headers()
                .get("content-type")
                .and_then(|value| value.to_str().ok()),
            Some("application/json")
        );
        let payload = body_json(response).await;
        assert_eq!(payload, json!({ "error": "Unknown provider" }));

        let response = ok_json(json!({ "ok": true, "apiKey": "sk-leak" }));
        assert_eq!(status(&response), 200);
        let payload = body_json(response).await;
        assert_eq!(payload["ok"], json!(true));
        assert_eq!(payload["apiKey"], json!("[redacted]"));

        let response = summary_response(json!({ "profiles": [] }));
        assert_eq!(
            response
                .headers()
                .get("cache-control")
                .and_then(|value| value.to_str().ok()),
            Some("no-store")
        );
    }

    #[test]
    fn store_error_status_mapping() {
        let cases = [
            (StoreError::Invalid("x".into()), 400),
            (StoreError::NotFound("x".into()), 404),
            (StoreError::Conflict("x".into()), 409),
            (StoreError::Failed("x".into()), 500),
            (StoreError::Unavailable("x".into()), 503),
        ];
        for (error, expected) in cases {
            assert_eq!(status(&error.into_response()), expected);
        }
    }
}
