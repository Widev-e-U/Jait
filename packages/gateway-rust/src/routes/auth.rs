//! Account HTTP adapter. Database work and password derivation run off async workers.
mod oidc;
mod passkeys;
mod password_workers;
mod sign_in;

pub use oidc::OidcSettings;
use password_workers::PasswordWorkers;

use crate::{
    db::worker::{DatabaseError, DatabaseWorker},
    security::{
        http_auth::{self, AuthUser},
        request_origin,
    },
    services::users::{ModelPin, ModelRecent, Patch, UserService, UserSettings, UserSettingsPatch},
};
use axum::{
    Extension, Json, Router,
    body::to_bytes,
    extract::{FromRequest, FromRequestParts, Path, Request, State},
    http::{HeaderMap, Method, StatusCode, header},
    middleware::{Next, from_fn_with_state},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashSet},
    num::NonZeroU16,
    sync::Arc,
};
pub(crate) type Error = Box<dyn std::error::Error + Send + Sync>;
pub const BODY_LIMIT: usize = 25 * 1024 * 1024;

pub const ENV_KEYS: &[&str] = &[
    "OPENAI_API_KEY",
    "OPENAI_BASE_URL",
    "OPENAI_MODEL",
    "OPENAI_TRANSCRIBE_MODEL",
    "OPENAI_WEB_SEARCH_MODEL",
    "OPENAI_REALTIME_MODEL",
    "OPENAI_REALTIME_VOICE",
    "OPENAI_REALTIME_TRANSCRIBE_MODEL",
    "OPENAI_REALTIME_TURN_DETECTION",
    "OPENAI_REALTIME_SEMANTIC_EAGERNESS",
    "ELEVENLABS_API_KEY",
    "ELEVENLABS_STT_MODEL",
    "ELEVENLABS_STT_URL",
    "ELEVENLABS_LANGUAGE_CODE",
    "BRAVE_API_KEY",
    "PERPLEXITY_API_KEY",
    "OPENROUTER_API_KEY",
    "OMNIROUTE_BASE_URL",
    "OMNIROUTE_API_KEY",
    "XAI_API_KEY",
    "GEMINI_API_KEY",
    "MOONSHOT_API_KEY",
    "KIMI_BASE_URL",
    "KIMI_MODEL",
    "PERPLEXITY_MODEL",
    "PERPLEXITY_OPENROUTER_MODEL",
    "GROK_MODEL",
    "GEMINI_MODEL",
    "SYSTEM_ONE_BASE_URL",
    "SYSTEM_ONE_API_KEY",
    "SYSTEM_ONE_MODEL",
    "SYSTEM_ONE_TIMEOUT_MS",
    "ARTIFICIAL_ANALYSIS_API_KEY",
    "JEV_API_KEY",
    "JEV_MODEL",
];
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolSettingsInfo {
    pub name: String,
    #[serde(default)]
    pub display_name: Option<String>,
    pub description: String,
    pub tier: String,
    pub category: String,
    pub source: String,
}
#[derive(Clone)]
pub struct AuthState {
    pub(crate) file_backups: super::project::Backups,
    db: DatabaseWorker,
    pub(crate) provider_usage: crate::services::provider_usage::ProviderUsageService,
    passwords: PasswordWorkers,
    secret: Arc<String>,
    pub cors_origin: String,
    pub(crate) auth_origin: Option<String>,
    oidc: Option<Arc<oidc::Provider>>,
    sign_in_attempts: sign_in::Attempts,
    pub env_set: Arc<BTreeMap<String, bool>>,
    pub tools: Option<Arc<Vec<ToolSettingsInfo>>>,
    auto_warm: Option<(
        Arc<crate::providers::registry_runtime::RegistryRuntime>,
        tokio::runtime::Handle,
    )>,
}
impl AuthState {
    /// Takes explicit storage and secret. No default paths or credential discovery.
    pub fn new(db: Connection, secret: String) -> Result<Self, Error> {
        Self::validate_secret(&secret)?;
        let worker = DatabaseWorker::new(db, NonZeroU16::new(64).expect("fixed queue capacity"))?;
        Ok(Self::from_validated_worker(worker, secret))
    }

    /// Share an explicitly owned worker with its lifecycle supervisor.
    pub(crate) fn from_worker(worker: DatabaseWorker, secret: String) -> Result<Self, Error> {
        Self::validate_secret(&secret)?;
        Ok(Self::from_validated_worker(worker, secret))
    }

    fn validate_secret(secret: &str) -> Result<(), Error> {
        http_auth::sign_auth_token(
            &AuthUser {
                id: "configuration-check".into(),
                username: "configuration-check".into(),
            },
            secret,
        )
        .map_err(|_| http_auth::SecretError)?;
        Ok(())
    }

    fn from_validated_worker(db: DatabaseWorker, secret: String) -> Self {
        Self {
            file_backups: super::project::Backups::default(),
            provider_usage: crate::services::provider_usage::ProviderUsageService::new(
                db.clone(),
                None,
            ),
            db,
            passwords: PasswordWorkers::new(),
            secret: Arc::new(secret),
            cors_origin: String::new(),
            auth_origin: None,
            oidc: None,
            sign_in_attempts: sign_in::Attempts::default(),
            env_set: Arc::new(BTreeMap::new()),
            tools: None,
            auto_warm: None,
        }
    }
    pub(crate) fn configure_oidc(&mut self, settings: Option<OidcSettings>) {
        if self.auth_origin.is_some() {
            self.oidc = settings.map(|settings| Arc::new(oidc::Provider::new(settings)));
        }
    }

    pub(crate) fn configure_auto_warm(
        &mut self,
        runtime: Arc<crate::providers::registry_runtime::RegistryRuntime>,
    ) {
        self.auto_warm = Some((runtime, tokio::runtime::Handle::current()));
    }

    fn warm_auto(&self, user_id: &str, settings: &UserSettings) {
        if let Some((runtime, handle)) = &self.auto_warm
            && settings.chat_provider == "auto"
        {
            crate::runtime::auto_provider::warm_auto_routing(
                runtime,
                user_id,
                &settings.api_keys,
                handle,
            );
        }
    }

    pub(crate) fn resolve_user(&self, headers: &HeaderMap) -> Option<AuthUser> {
        auth_user(headers, &self.secret)
    }

    /// The token signing secret, so connection transports admit exactly the tokens
    /// these routes mint instead of depending on an embedder-supplied token table.
    pub(crate) fn signing_secret(&self) -> Arc<String> {
        self.secret.clone()
    }
    pub(crate) fn origin_allowed(&self, headers: &HeaderMap) -> bool {
        request_origin::is_allowed_request_origin(
            headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()),
            headers.get(header::HOST).and_then(|v| v.to_str().ok()),
            &self.cors_origin,
        ) || http_auth::extract_bearer_token(
            headers
                .get(header::AUTHORIZATION)
                .and_then(|v| v.to_str().ok()),
        )
        .is_some()
    }
    pub async fn with_database<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&Connection) -> Result<T, Error> + Send + 'static,
    ) -> Result<T, Error> {
        self.db
            .run(operation)
            .await
            .map_err(|error| Box::new(error) as Error)
    }
    /// Run a read-only SQLite operation on the WAL read pool (or primary worker for in-memory DBs).
    pub async fn with_read_database<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&Connection) -> Result<T, Error> + Send + 'static,
    ) -> Result<T, Error> {
        self.db
            .run_read(operation)
            .await
            .map_err(|error| Box::new(error) as Error)
    }
    /// The shared lane, so an opt-in transport issues bounded reads against the
    /// same connection and observes this state's supervisor shutdown.
    pub(crate) fn worker(&self) -> DatabaseWorker {
        self.db.clone()
    }
    pub async fn shutdown(&self) -> Result<(), DatabaseError> {
        self.passwords.close();
        self.db.shutdown().await
    }
    pub fn router(self) -> Router {
        let router = Router::new()
            .route("/api/auth/register", post(handle))
            .route("/api/auth/login", post(handle))
            .route("/api/auth/logout", post(handle))
            .route("/api/auth/refresh", post(handle))
            .route("/api/auth/invitations", post(handle))
            .route("/api/auth/methods", get(sign_in_methods))
            .route("/api/auth/me", get(handle))
            .route("/api/auth/settings", get(handle).patch(handle))
            .route("/api/auth/settings/archive", delete(handle))
            .route("/api/auth/settings/env-status", get(handle))
            .route("/api/auth/settings/tools", get(handle).patch(handle))
            .route("/api/auth/session/bind", post(handle));
        if self.auth_origin.is_none() {
            return router.with_state(self);
        }
        let sign_in = Router::new()
            .route("/api/auth/account-methods", get(account_methods))
            .route("/api/auth/passkeys/{id}", delete(remove_passkey))
            .route(
                "/api/auth/passkeys/register/options",
                post(passkeys::register_options),
            )
            .route(
                "/api/auth/passkeys/register/verify",
                post(passkeys::register_verify),
            )
            .route(
                "/api/auth/passkeys/login/options",
                post(passkeys::login_options),
            )
            .route(
                "/api/auth/passkeys/login/verify",
                post(passkeys::login_verify),
            );
        let sign_in = if self.oidc.is_some() {
            sign_in
                .route("/api/auth/oidc/start", post(oidc::start))
                .route("/api/auth/oidc/callback", get(oidc::callback))
                .route("/api/auth/oidc/link", post(oidc::link).delete(oidc::unlink))
        } else {
            sign_in
        };
        let router =
            router.merge(sign_in.route_layer(from_fn_with_state(self.clone(), sign_in_guard)));
        router.with_state(self)
    }
}
pub(crate) fn response(status: u16, body: Value) -> Response {
    (
        StatusCode::from_u16(status).expect("fixed status"),
        Json(body),
    )
        .into_response()
}

/// Keep the charset used by routes that advertise UTF-8 for JSON.
/// Leave other media types and responses without a body alone.
pub(super) fn with_json_charset(mut response: Response) -> Response {
    if response
        .headers()
        .get(header::CONTENT_TYPE)
        .is_some_and(|v| v == "application/json")
    {
        response.headers_mut().insert(
            header::CONTENT_TYPE,
            axum::http::HeaderValue::from_static("application/json; charset=utf-8"),
        );
    }
    response
}

/// The percent decoder leaves malformed escapes untouched. Reject them before
/// decoding, and reject invalid UTF-8 rather than inserting replacement characters.
pub(super) fn decode_url_component(encoded: &str) -> Option<std::borrow::Cow<'_, str>> {
    for escape in encoded.split('%').skip(1) {
        if !escape
            .as_bytes()
            .get(..2)?
            .iter()
            .all(u8::is_ascii_hexdigit)
        {
            return None;
        }
    }
    percent_encoding::percent_decode_str(encoded)
        .decode_utf8()
        .ok()
}

pub(super) fn bad_url(path: &str) -> Response {
    response(
        400,
        json!({
            "error":"Bad Request", "code":"FST_ERR_BAD_URL",
            "message":format!("'{path}' is not a valid url component"), "statusCode":400
        }),
    )
}

/// Verify the current origin, token and user record before reading a protected body.
pub(super) struct Authenticated(pub(super) AuthUser);

impl<S: AsRef<AuthState> + Sync> FromRequestParts<S> for Authenticated {
    type Rejection = Response;

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        state: &S,
    ) -> Result<Self, Response> {
        require_user(state.as_ref(), &parts.headers)
            .await
            .map(Self)
            .map_err(|error| *error)
    }
}

/// Use the gateway's existing content-type and size errors. Routes that need
/// method-specific parsing or another check first call the parser directly.
pub(super) struct ParsedBody<const LIMIT: usize = BODY_LIMIT>(pub(super) Value);

impl<S: Sync, const LIMIT: usize> FromRequest<S> for ParsedBody<LIMIT> {
    type Rejection = Response;

    async fn from_request(request: Request, _: &S) -> Result<Self, Response> {
        let (parts, body) = request.into_parts();
        parse_body_with_limit(body, &parts.headers, LIMIT)
            .await
            .map(Self)
            .map_err(|error| *error)
    }
}

/// Shared server boundary for explicitly mounted protected routes.
pub(crate) async fn require_user(
    state: &AuthState,
    headers: &HeaderMap,
) -> Result<AuthUser, Box<Response>> {
    if !state.origin_allowed(headers) {
        return Err(Box::new(response(403, json!({"error":"ORIGIN_FORBIDDEN"}))));
    }
    let user = state
        .resolve_user(headers)
        .ok_or_else(|| Box::new(denied()))?;
    let owner = user.id.clone();
    match state
        .with_read_database(move |db| Ok(UserService::new(db).exists(&owner)?))
        .await
    {
        Ok(true) => Ok(user),
        Ok(false) => Err(Box::new(denied())),
        Err(e) => Err(Box::new(database_failure(&e))),
    }
}
pub(crate) fn denied() -> Response {
    response(401, json!({"detail":"login_required"}))
}
pub(crate) fn internal_error() -> Response {
    response(
        500,
        json!({"statusCode":500,"error":"Internal Server Error","message":"Internal Server Error"}),
    )
}
fn methods_response(body: Value) -> Response {
    no_store(response(200, body))
}

fn no_store(mut result: Response) -> Response {
    result.headers_mut().insert(
        header::CACHE_CONTROL,
        "no-store".parse().expect("fixed header"),
    );
    result
}

async fn sign_in_guard(
    State(state): State<AuthState>,
    mut request: Request,
    next: Next,
) -> Response {
    if !state.origin_allowed(request.headers()) {
        return response(403, json!({"error":"ORIGIN_FORBIDDEN"}));
    }
    if !http_auth::is_public_api_path(request.uri().path()) {
        let user = match require_user(&state, request.headers()).await {
            Ok(user) => user,
            Err(error) => return *error,
        };
        request.extensions_mut().insert(user);
    }
    next.run(request).await
}

async fn sign_in_methods(State(state): State<AuthState>, headers: HeaderMap) -> Response {
    if !state.origin_allowed(&headers) {
        return response(403, json!({"error":"ORIGIN_FORBIDDEN"}));
    }
    let oidc = state.oidc.as_ref().map(|provider| provider.appearance());
    methods_response(json!({"passkeys":state.auth_origin.is_some(),"oidc":oidc}))
}

async fn account_methods(
    State(state): State<AuthState>,
    Extension(user): Extension<AuthUser>,
) -> Response {
    let oidc = state.oidc.clone();
    match state
        .with_database(move |db| {
            let users = UserService::new(db);
            let passkeys = users.list_passkeys(&user.id)?;
            let linked = match oidc {
                Some(oidc) => users.has_oidc_link(&user.id, oidc.issuer())?,
                None => false,
            };
            Ok((passkeys, linked))
        })
        .await
    {
        Ok((passkeys, linked)) => {
            methods_response(json!({"passkeys":passkeys,"oidcLinked":linked}))
        }
        Err(error) => no_store(database_failure(&error)),
    }
}

async fn remove_passkey(
    State(state): State<AuthState>,
    Extension(user): Extension<AuthUser>,
    Path(credential_id): Path<String>,
    request: sign_in::SignInRequest,
) -> Response {
    let verified_hash = match reauthenticate(&state, &user, &request.body).await {
        Ok(hash) => hash,
        Err(error) => return no_store(*error),
    };
    let result = match state
        .with_database(move |db| {
            Ok(UserService::new(db).remove_passkey(&user.id, &credential_id, &verified_hash)?)
        })
        .await
    {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => response(404, json!({"detail":"Passkey not found"})),
        Err(error) => database_failure(&error),
    };
    no_store(result)
}

fn sign_in_origin_matches(state: &AuthState, headers: &HeaderMap) -> bool {
    let mut origins = headers.get_all(header::ORIGIN).iter();
    origins
        .next()
        .and_then(|value| value.to_str().ok())
        .is_some_and(|origin| {
            state.auth_origin.as_deref() == Some(origin) && origins.next().is_none()
        })
}

async fn reauthenticate(
    state: &AuthState,
    user: &AuthUser,
    body: &Value,
) -> Result<String, Box<Response>> {
    let incorrect_password = || Box::new(response(403, json!({"detail":"Incorrect password"})));
    let password = body["password"]
        .as_str()
        .ok_or_else(incorrect_password)?
        .to_owned();
    let owner = user.clone();
    let hash = state
        .with_database(move |db| {
            Ok(UserService::new(db).passkey_password_hash(&owner.id, &owner.username)?)
        })
        .await
        .map_err(|error| Box::new(database_failure(&error)))?
        .ok_or_else(incorrect_password)?;
    state
        .passwords
        .run(move || crate::services::users::verify_password_hash(&password, &hash).then_some(hash))
        .await
        .map_err(|_| Box::new(unavailable()))?
        .ok_or_else(incorrect_password)
}

fn cookie_value(headers: &HeaderMap) -> Option<String> {
    // fastify-cookie keeps the first occurrence and decodes percent encoding.
    for header in headers.get_all(header::COOKIE) {
        let Ok(header) = header.to_str() else {
            continue;
        };
        for pair in header.split(';') {
            if let Some((name, value)) = pair.trim().split_once('=')
                && name.trim() == http_auth::AUTH_COOKIE_NAME
            {
                let value = value.trim().trim_matches('"');
                return Some(
                    percent_encoding::percent_decode_str(value)
                        .decode_utf8()
                        .map(|v| v.into_owned())
                        .unwrap_or_else(|_| value.into()),
                );
            }
        }
    }
    None
}
fn auth_user(headers: &HeaderMap, secret: &str) -> Option<AuthUser> {
    let cookie = cookie_value(headers);
    http_auth::resolve_auth(
        headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok()),
        cookie.as_deref(),
        secret,
    )
}
fn token_response(user: AuthUser, state: &AuthState) -> Result<Response, Error> {
    let token = http_auth::sign_auth_token(&user, &state.secret)?;
    let secure = if state
        .auth_origin
        .as_deref()
        .is_some_and(|origin| origin.starts_with("https://"))
    {
        "; Secure"
    } else {
        ""
    };
    let cookie =
        format!("jait_token={token}; Max-Age=604800; Path=/; HttpOnly; SameSite=Lax{secure}");
    let mut result = response(200, json!({"access_token":token,"user":user}));
    result
        .headers_mut()
        .insert(header::SET_COOKIE, cookie.parse()?);
    Ok(result)
}
fn settings_response(s: UserSettings) -> Value {
    json!({"theme":s.theme,"api_keys":s.api_keys,"disabled_tools":s.disabled_tools,"stt_provider":s.stt_provider,
        "default_chat_runtime_mode":s.default_chat_runtime_mode,
        "default_agent_sandbox":s.default_agent_sandbox,
        "chat_streaming_action":s.chat_streaming_action,"chat_provider":s.chat_provider,"jait_backend":s.jait_backend,
        "recent_models":s.recent_models,"selected_model":s.selected_model,"reasoning_effort":s.reasoning_effort,
        "project_picker_path":s.project_picker_path,"project_picker_node_id":s.project_picker_node_id,
        "navigation_order":s.navigation_order.unwrap_or_default(),
        "model_favorites":s.model_favorites.unwrap_or_default(),
        "model_recents":s.model_recents.unwrap_or_default(),"updated_at":s.updated_at})
}
fn settings_http_response(s: UserSettings) -> Response {
    #[derive(Serialize)]
    struct SettingsResponse {
        theme: String,
        api_keys: BTreeMap<String, String>,
        disabled_tools: Vec<String>,
        stt_provider: String,
        default_chat_runtime_mode: String,
        default_agent_sandbox: bool,
        chat_streaming_action: String,
        chat_provider: String,
        jait_backend: String,
        recent_models: Vec<String>,
        selected_model: Option<String>,
        reasoning_effort: Option<String>,
        project_picker_path: Option<String>,
        project_picker_node_id: Option<String>,
        navigation_order: Vec<String>,
        model_favorites: Vec<ModelPin>,
        model_recents: Vec<ModelRecent>,
        updated_at: String,
    }
    (
        StatusCode::OK,
        Json(SettingsResponse {
            theme: s.theme,
            api_keys: s.api_keys,
            disabled_tools: s.disabled_tools,
            stt_provider: s.stt_provider,
            default_chat_runtime_mode: s.default_chat_runtime_mode,
            default_agent_sandbox: s.default_agent_sandbox,
            chat_streaming_action: s.chat_streaming_action,
            chat_provider: s.chat_provider,
            jait_backend: s.jait_backend,
            recent_models: s.recent_models,
            selected_model: s.selected_model,
            reasoning_effort: s.reasoning_effort,
            project_picker_path: s.project_picker_path,
            project_picker_node_id: s.project_picker_node_id,
            navigation_order: s.navigation_order.unwrap_or_default(),
            model_favorites: s.model_favorites.unwrap_or_default(),
            model_recents: s.model_recents.unwrap_or_default(),
            updated_at: s.updated_at,
        }),
    )
        .into_response()
}
fn trimmed(body: &Value, key: &str) -> String {
    crate::text::js_trim(body[key].as_str().unwrap_or("")).into()
}
fn enum_patch(body: &Value, key: &str, values: &[&str]) -> Option<String> {
    body[key]
        .as_str()
        .filter(|v| values.contains(v))
        .map(String::from)
}
fn nullable_patch(body: &Value, key: &str) -> Patch<Option<String>> {
    match body.get(key) {
        Some(Value::Null) => Patch::Set(None),
        Some(Value::String(s)) => {
            Patch::Set(Some(crate::text::js_trim(s).to_string()).filter(|v| !v.is_empty()))
        }
        _ => Patch::Missing,
    }
}
fn strings(body: &Value, key: &str) -> Option<Vec<String>> {
    body[key].as_array().map(|items| {
        items
            .iter()
            .filter_map(|v| v.as_str().map(String::from))
            .collect()
    })
}
fn settings_patch(body: &Value) -> UserSettingsPatch {
    let api_keys = match body.get("api_keys") {
        Some(Value::Object(values)) => Some(
            values
                .iter()
                .filter_map(|(k, v)| {
                    v.as_str()
                        .map(|v| (k.clone(), crate::text::js_trim(v).into()))
                })
                .collect(),
        ),
        Some(Value::Array(values)) => Some(
            values
                .iter()
                .enumerate()
                .filter_map(|(k, v)| {
                    v.as_str()
                        .map(|v| (k.to_string(), crate::text::js_trim(v).into()))
                })
                .collect(),
        ),
        _ => None,
    };
    let reasoning_effort = match body.get("reasoning_effort") {
        Some(Value::Null) => Patch::Set(None),
        Some(Value::String(s)) => Patch::Set(
            ["minimal", "low", "medium", "high"]
                .contains(&s.as_str())
                .then(|| s.clone()),
        ),
        _ => Patch::Missing,
    };
    UserSettingsPatch {
        theme: enum_patch(body, "theme", &["light", "dark", "system"]),
        api_keys,
        disabled_tools: strings(body, "disabled_tools"),
        stt_provider: enum_patch(
            body,
            "stt_provider",
            &["wyoming", "whisper", "gpt", "elevenlabs"],
        ),
        default_chat_runtime_mode: enum_patch(
            body,
            "default_chat_runtime_mode",
            &["supervised", "full-access"],
        ),
        default_agent_sandbox: body.get("default_agent_sandbox").and_then(Value::as_bool),
        chat_streaming_action: enum_patch(
            body,
            "chat_streaming_action",
            &["steer", "queue", "thread"],
        ),
        chat_provider: Some(trimmed(body, "chat_provider")).filter(|v| !v.is_empty()),
        jait_backend: enum_patch(
            body,
            "jait_backend",
            &[
                "openai",
                "openrouter",
                "ollama",
                "omniroute",
                "gemini",
                "anthropic",
                "grok",
                "perplexity",
                "moonshot",
                "kimi",
                "vllm",
                "opencode-go",
            ],
        ),
        recent_models: strings(body, "recent_models").map(|v| v.into_iter().take(20).collect()),
        selected_model: nullable_patch(body, "selected_model"),
        reasoning_effort,
        project_picker_path: nullable_patch(body, "project_picker_path"),
        project_picker_node_id: nullable_patch(body, "project_picker_node_id"),
        navigation_order: navigation_order(body),
        model_favorites: model_favorite_pins(body),
        model_recents: model_recent_pins(body),
    }
}
/// First occurrence of each well-formed pin, at most 50, matching the reference route.
fn model_pin_pairs(body: &Value, key: &str) -> Option<Vec<(String, String, Value)>> {
    let mut out: Vec<(String, String, Value)> = Vec::new();
    for item in body[key].as_array()? {
        let provider = crate::text::js_trim(item["provider"].as_str().unwrap_or("")).to_string();
        let model_id = crate::text::js_trim(item["modelId"].as_str().unwrap_or("")).to_string();
        if provider.is_empty()
            || model_id.is_empty()
            || provider.encode_utf16().count() > 64
            || model_id.encode_utf16().count() > 512
        {
            continue;
        }
        if out.iter().any(|(p, m, _)| *p == provider && *m == model_id) {
            continue;
        }
        out.push((
            provider,
            model_id,
            item.get("at").cloned().unwrap_or(Value::Null),
        ));
        if out.len() >= 50 {
            break;
        }
    }
    Some(out)
}
fn model_favorite_pins(body: &Value) -> Option<Vec<ModelPin>> {
    Some(
        model_pin_pairs(body, "model_favorites")?
            .into_iter()
            .map(|(provider, model_id, _)| ModelPin { provider, model_id })
            .collect(),
    )
}
fn model_recent_pins(body: &Value) -> Option<Vec<ModelRecent>> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    Some(
        model_pin_pairs(body, "model_recents")?
            .into_iter()
            .map(|(provider, model_id, at)| ModelRecent {
                provider,
                model_id,
                at: at
                    .as_i64()
                    .or_else(|| at.as_f64().map(|f| f as i64))
                    .unwrap_or(now),
            })
            .collect(),
    )
}
/// First occurrence of each 1-64 UTF-16 unit string, at most 50, as the reference route keeps.
fn navigation_order(body: &Value) -> Option<Vec<String>> {
    let items = body["navigation_order"].as_array()?;
    let mut order: Vec<String> = Vec::new();
    for item in items.iter().filter_map(Value::as_str) {
        if (1..=64).contains(&item.encode_utf16().count()) && !order.iter().any(|v| v == item) {
            order.push(item.into());
        }
    }
    order.truncate(50);
    Some(order)
}
enum PasswordWork {
    None,
    Registration(String),
    Login {
        id: String,
        hash: String,
        verified: bool,
    },
}
fn unavailable() -> Response {
    response(
        503,
        json!({"statusCode":503,"error":"Service Unavailable","message":"Service Unavailable"}),
    )
}
pub(crate) fn database_failure(error: &Error) -> Response {
    if matches!(
        error.downcast_ref::<DatabaseError>(),
        Some(DatabaseError::Busy | DatabaseError::Closed)
    ) {
        unavailable()
    } else {
        internal_error()
    }
}
async fn password_work(
    state: &AuthState,
    path: &str,
    body: &Value,
) -> Result<PasswordWork, Box<Response>> {
    if !matches!(path, "/api/auth/login" | "/api/auth/register") {
        return Ok(PasswordWork::None);
    }
    let username = trimmed(body, "username");
    let password = body["password"].as_str().unwrap_or("").to_string();
    if username.is_empty() || password.is_empty() {
        return Ok(PasswordWork::None);
    }
    if path == "/api/auth/register" && password.encode_utf16().count() >= 8 {
        let hash = state
            .passwords
            .run(move || crate::services::users::hash_password(&password))
            .await
            .map_err(|_| Box::new(unavailable()))?
            .map_err(|_| Box::new(internal_error()))?;
        return Ok(PasswordWork::Registration(hash));
    }
    if path == "/api/auth/login" {
        let stored = state
            .with_database(move |db| Ok(UserService::new(db).password_snapshot(&username)?))
            .await
            .map_err(|error| Box::new(database_failure(&error)))?;
        if let Some((id, hash)) = stored {
            let encoded = hash.clone();
            let verified = state
                .passwords
                .run(move || crate::services::users::verify_password_hash(&password, &encoded))
                .await
                .map_err(|_| Box::new(unavailable()))?;
            return Ok(PasswordWork::Login { id, hash, verified });
        }
    }
    Ok(PasswordWork::None)
}
async fn handle(State(state): State<AuthState>, request: Request) -> Response {
    if !request_origin::is_allowed_request_origin(
        request
            .headers()
            .get(header::ORIGIN)
            .and_then(|v| v.to_str().ok()),
        request
            .headers()
            .get(header::HOST)
            .and_then(|v| v.to_str().ok()),
        &state.cors_origin,
    ) && http_auth::extract_bearer_token(
        request
            .headers()
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok()),
    )
    .is_none()
    {
        return response(403, json!({"error":"ORIGIN_FORBIDDEN"}));
    }
    let user = state.resolve_user(request.headers());
    let is_public = http_auth::is_public_api_path(request.uri().path());
    if !is_public && user.is_none() {
        return denied();
    }
    // Fast single-hop read-only paths on the WAL read pool (zero writer contention).
    if *request.method() == Method::GET && !is_public {
        let user_get = user.clone().expect("checked above");
        match request.uri().path() {
            "/api/auth/me" => {
                let id = user_get.id;
                return match state
                    .with_read_database(move |db| {
                        #[derive(Serialize)]
                        struct MeResponse {
                            id: String,
                            username: String,
                        }
                        let Some(stored) = UserService::new(db).find_by_id(&id)? else {
                            return Ok(denied());
                        };
                        Ok((
                            StatusCode::OK,
                            Json(MeResponse {
                                id: stored.id,
                                username: stored.username,
                            }),
                        )
                            .into_response())
                    })
                    .await
                {
                    Ok(result) => result,
                    Err(error) => database_failure(&error),
                };
            }
            "/api/auth/settings" => {
                let id = user_get.id.clone();
                let worker_state = state.clone();
                match state
                    .with_read_database(move |db| {
                        let users = UserService::new(db);
                        if !users.exists(&id)? {
                            return Ok(Some(denied()));
                        }
                        let Some(settings) = users.get_settings_if_present(&id)? else {
                            return Ok(None);
                        };
                        worker_state.warm_auto(&id, &settings);
                        Ok(Some(settings_http_response(settings)))
                    })
                    .await
                {
                    Ok(Some(result)) => return result,
                    Ok(None) => {
                        // First read for a user without a settings row: fall through to writer.
                        let worker_state = state.clone();
                        return match state
                            .with_database(move |db| {
                                dispatch(
                                    &worker_state,
                                    db,
                                    "GET",
                                    "/api/auth/settings",
                                    Value::Null,
                                    user,
                                    PasswordWork::None,
                                )
                            })
                            .await
                        {
                            Ok(result) => result,
                            Err(error) => database_failure(&error),
                        };
                    }
                    Err(error) => return database_failure(&error),
                }
            }
            "/api/auth/settings/env-status" => {
                let id = user_get.id;
                return match state
                    .with_read_database(move |db| {
                        if !UserService::new(db).exists(&id)? {
                            return Ok(denied());
                        }
                        Ok(response(
                            200,
                            json!({"env_set":ENV_KEYS.iter().map(|k|(k.to_string(), std::env::var(k).map(|v| !v.is_empty()).unwrap_or(false))).collect::<BTreeMap<_,_>>()}),
                        ))
                    })
                    .await
                {
                    Ok(result) => result,
                    Err(error) => database_failure(&error),
                };
            }
            "/api/auth/settings/tools" => {
                let id = user_get.id.clone();
                let worker_state = state.clone();
                match state
                    .with_read_database(move |db| {
                        let users = UserService::new(db);
                        if !users.exists(&id)? {
                            return Ok(Some(denied()));
                        }
                        let Some(tools) = &worker_state.tools else {
                            return Ok(Some(response(
                                503,
                                json!({"detail":"tool registry not available"}),
                            )));
                        };
                        let Some(settings) = users.get_settings_if_present(&id)? else {
                            return Ok(None);
                        };
                        let disabled: HashSet<_> = settings.disabled_tools.into_iter().collect();
                        let tools: Vec<_> = tools
                            .iter()
                            .map(|t| {
                                json!({
                                    "name": t.name,
                                    "displayName": t.display_name.as_ref().unwrap_or(&t.name),
                                    "description": t.description,
                                    "tier": t.tier,
                                    "category": t.category,
                                    "source": t.source,
                                    "enabled": !disabled.contains(&t.name),
                                    "locked": t.tier == "core"
                                })
                            })
                            .collect();
                        Ok(Some(response(
                            200,
                            json!({"total":tools.len(),"tools":tools,"disabled_count":disabled.len()}),
                        )))
                    })
                    .await
                {
                    Ok(Some(result)) => return result,
                    Ok(None) => {
                        let worker_state = state.clone();
                        return match state
                            .with_database(move |db| {
                                dispatch(
                                    &worker_state,
                                    db,
                                    "GET",
                                    "/api/auth/settings/tools",
                                    Value::Null,
                                    user,
                                    PasswordWork::None,
                                )
                            })
                            .await
                        {
                            Ok(result) => result,
                            Err(error) => database_failure(&error),
                        };
                    }
                    Err(error) => return database_failure(&error),
                }
            }
            _ => {}
        }
    }
    let path = request.uri().path().to_string();
    let method = request.method().clone();
    let headers = request.headers().clone();
    let json_object_check =
        (path == "/api/auth/login").then_some(unique_login_fields as fn(&str) -> bool);
    let body = match parse_body_with_limit_inner(
        Some(&method),
        request.into_body(),
        &headers,
        BODY_LIMIT,
        json_object_check,
    )
    .await
    {
        Ok(body) => body,
        Err(result) => {
            if !is_public && let Some(user) = &user {
                let id = user.id.clone();
                match state
                    .with_read_database(move |db| Ok(UserService::new(db).exists(&id)?))
                    .await
                {
                    Ok(true) => {}
                    Ok(false) => return denied(),
                    Err(error) => return database_failure(&error),
                }
            }
            return *result;
        }
    };
    let password = match password_work(&state, &path, &body).await {
        Ok(password) => password,
        Err(response) => return *response,
    };
    let worker_state = state.clone();
    match state
        .with_database(move |db| {
            dispatch(
                &worker_state,
                db,
                method.as_str(),
                &path,
                body,
                user,
                password,
            )
        })
        .await
    {
        Ok(result) => result,
        Err(error) => database_failure(&error),
    }
}
fn dispatch(
    state: &AuthState,
    db: &Connection,
    method: &str,
    path: &str,
    body: Value,
    user: Option<AuthUser>,
    password_work: PasswordWork,
) -> Result<Response, Error> {
    let users = UserService::new(db);
    if path == "/api/auth/register" || path == "/api/auth/login" {
        let username = trimmed(&body, "username");
        let password = body["password"].as_str().unwrap_or("");
        if username.is_empty() || password.is_empty() {
            return Ok(response(
                400,
                json!({"detail":"username and password are required"}),
            ));
        }
        if path.ends_with("/register") {
            if password.encode_utf16().count() < 8 {
                return Ok(response(
                    400,
                    json!({"detail":"password must be at least 8 characters"}),
                ));
            }
            if users.find_by_username(&username)?.is_some() {
                return Ok(response(409, json!({"detail":"username already exists"})));
            }
            if users.count_users()? > 0 {
                let invitation = trimmed(&body, "invitation");
                if invitation.is_empty() || !users.consume_invitation(&invitation)? {
                    return Ok(response(
                        403,
                        json!({"detail":"An invitation from the gateway owner is required"}),
                    ));
                }
            }
            let PasswordWork::Registration(hash) = password_work else {
                return Ok(internal_error());
            };
            let user = users.create_user_with_hash(&username, &hash)?;
            return token_response(
                AuthUser {
                    id: user.id,
                    username: user.username,
                },
                state,
            );
        }
        let PasswordWork::Login {
            id,
            hash,
            verified: true,
        } = password_work
        else {
            return Ok(response(401, json!({"detail":"invalid_credentials"})));
        };
        // Revalidate the credential snapshot after CPU work: deleted or changed
        // credentials must never receive a token from an older verification.
        let Some(user) = users.user_for_password_snapshot(&id, &hash)? else {
            return Ok(response(401, json!({"detail":"invalid_credentials"})));
        };
        return token_response(
            AuthUser {
                id: user.id,
                username: user.username,
            },
            state,
        );
    }
    if path == "/api/auth/refresh" {
        let Some(user) = user else {
            return Ok(StatusCode::NO_CONTENT.into_response());
        };
        let Some(user) = users.find_by_id(&user.id)? else {
            return Ok(StatusCode::NO_CONTENT.into_response());
        };
        return token_response(
            AuthUser {
                id: user.id,
                username: user.username,
            },
            state,
        );
    }
    let Some(user) = user else {
        return Ok(denied());
    };
    if (method, path) == ("GET", "/api/auth/me") {
        let Some(stored) = users.find_by_id(&user.id)? else {
            return Ok(denied());
        };
        return Ok(response(
            200,
            json!({"id":stored.id,"username":stored.username}),
        ));
    }
    if !users.exists(&user.id)? {
        return Ok(denied());
    }
    Ok(match (method, path) {
        ("POST", "/api/auth/logout") => {
            let mut result = response(200, json!({"ok":true}));
            result.headers_mut().insert(header::SET_COOKIE,"jait_token=; Max-Age=0; Path=/; Expires=Thu, 01 Jan 1970 00:00:00 GMT; HttpOnly; SameSite=Lax".parse()?);
            result
        }
        ("POST", "/api/auth/invitations") => match users.create_invitation(&user.id)? {
            Some(invitation) => response(200, json!({"invitation":invitation,"expiresInHours":24})),
            None => response(
                403,
                json!({"detail":"Only the gateway owner can invite accounts"}),
            ),
        },
        ("GET", "/api/auth/settings") => {
            let settings = users.get_settings(&user.id)?;
            state.warm_auto(&user.id, &settings);
            response(200, settings_response(settings))
        }
        ("PATCH", "/api/auth/settings") => {
            let patch = settings_patch(&body);
            let should_warm = patch.chat_provider.is_some() || patch.api_keys.is_some();
            let settings = users.update_settings(&user.id, patch)?;
            if should_warm {
                state.warm_auto(&user.id, &settings);
            }
            response(200, settings_response(settings))
        }
        ("DELETE", "/api/auth/settings/archive") => response(
            200,
            json!({"ok":true,"removed":users.clear_archived_sessions(&user.id)?}),
        ),
        ("GET", "/api/auth/settings/env-status") => response(
            200,
            json!({"env_set":ENV_KEYS.iter().map(|k|(k.to_string(), std::env::var(k).map(|v| !v.is_empty()).unwrap_or(false))).collect::<BTreeMap<_,_>>()}),
        ),
        ("GET", "/api/auth/settings/tools") => {
            let Some(tools) = &state.tools else {
                return Ok(response(
                    503,
                    json!({"detail":"tool registry not available"}),
                ));
            };
            let disabled: HashSet<_> = users
                .get_settings(&user.id)?
                .disabled_tools
                .into_iter()
                .collect();
            let tools:Vec<_>=tools.iter().map(|t|json!({"name":t.name,"displayName":t.display_name.as_ref().unwrap_or(&t.name),"description":t.description,"tier":t.tier,"category":t.category,"source":t.source,"enabled":!disabled.contains(&t.name),"locked":t.tier=="core"})).collect();
            response(
                200,
                json!({"total":tools.len(),"tools":tools,"disabled_count":disabled.len()}),
            )
        }
        ("PATCH", "/api/auth/settings/tools") => {
            let Some(tools) = &state.tools else {
                return Ok(response(
                    503,
                    json!({"detail":"tool registry not available"}),
                ));
            };
            let Some(input) = body["disabled_tools"].as_array() else {
                return Ok(response(
                    400,
                    json!({"detail":"disabled_tools must be an array of tool name strings"}),
                ));
            };
            let disabled = input
                .iter()
                .filter_map(Value::as_str)
                .filter(|name| tools.iter().any(|t| t.name == *name && t.tier != "core"))
                .map(String::from)
                .collect();
            let updated = users.update_settings(
                &user.id,
                UserSettingsPatch {
                    disabled_tools: Some(disabled),
                    ..Default::default()
                },
            )?;
            response(
                200,
                json!({"disabled_tools":updated.disabled_tools,"updated_at":updated.updated_at}),
            )
        }
        ("POST", "/api/auth/session/bind") => {
            let session = body["session_id"].as_str().unwrap_or("");
            if session.is_empty() {
                response(400, json!({"detail":"session_id is required"}))
            } else if users.bind_session_to_user(&user.id, session)? {
                response(200, json!({"ok":true}))
            } else {
                response(404, json!({"detail":"session not found"}))
            }
        }
        _ => response(404, json!({"error":"Not Found"})),
    })
}

pub(crate) async fn parse_body(
    body: axum::body::Body,
    headers: &HeaderMap,
) -> Result<Value, Box<Response>> {
    parse_body_with_limit(body, headers, BODY_LIMIT).await
}

/// Method-aware variant mirroring Fastify: GET, HEAD and TRACE are bodyless
/// methods, so their handlers run without content-type body parsing. An
/// empty body therefore yields `Null` instead of the empty-JSON error.
/// Methods that carry bodies (POST, PATCH, PUT, DELETE, OPTIONS, QUERY)
/// retain the strict empty-body behavior.
pub(crate) async fn parse_body_for_method(
    method: &Method,
    body: axum::body::Body,
    headers: &HeaderMap,
) -> Result<Value, Box<Response>> {
    parse_body_with_limit_for_method(method, body, headers, BODY_LIMIT).await
}

pub(crate) async fn parse_body_with_limit(
    body: axum::body::Body,
    headers: &HeaderMap,
    limit: usize,
) -> Result<Value, Box<Response>> {
    parse_body_with_limit_inner(None, body, headers, limit, None).await
}

pub(crate) async fn parse_body_with_limit_for_method(
    method: &Method,
    body: axum::body::Body,
    headers: &HeaderMap,
    limit: usize,
) -> Result<Value, Box<Response>> {
    parse_body_with_limit_inner(Some(method), body, headers, limit, None).await
}

pub(crate) async fn parse_body_for_method_with_json_object_check(
    method: &Method,
    body: axum::body::Body,
    headers: &HeaderMap,
    check: Option<fn(&str) -> bool>,
) -> Result<Value, Box<Response>> {
    parse_body_with_limit_inner(Some(method), body, headers, BODY_LIMIT, check).await
}

async fn parse_body_with_limit_inner(
    method: Option<&Method>,
    body: axum::body::Body,
    headers: &HeaderMap,
    limit: usize,
    json_object_check: Option<fn(&str) -> bool>,
) -> Result<Value, Box<Response>> {
    let error = |status, body| Box::new(response(status, body));
    let bytes = to_bytes(body, limit).await.map_err(|_| error(413, json!({"statusCode":413,"code":"FST_ERR_CTP_BODY_TOO_LARGE","error":"Payload Too Large","message":"Request body is too large"})))?;
    parse_body_bytes_with_json_object_check(method, &bytes, headers, json_object_check)
}

pub(crate) fn parse_body_bytes(
    method: Option<&Method>,
    bytes: &[u8],
    headers: &HeaderMap,
) -> Result<Value, Box<Response>> {
    parse_body_bytes_with_json_object_check(method, bytes, headers, None)
}

// Deserialize only to check top-level field multiplicity. Values are still
// handled by the shared body parser and credential validation.
#[derive(Deserialize)]
struct UniqueLoginFields {
    #[serde(rename = "username")]
    _username: Option<serde::de::IgnoredAny>,
    #[serde(rename = "password")]
    _password: Option<serde::de::IgnoredAny>,
}

fn unique_login_fields(text: &str) -> bool {
    serde_json::from_str::<UniqueLoginFields>(text).is_ok()
}

fn parse_body_bytes_with_json_object_check(
    method: Option<&Method>,
    bytes: &[u8],
    headers: &HeaderMap,
    json_object_check: Option<fn(&str) -> bool>,
) -> Result<Value, Box<Response>> {
    let error = |status, body| Box::new(response(status, body));
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let json_type = content_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .eq_ignore_ascii_case("application/json");
    if bytes.is_empty() {
        let bodyless_method =
            method.is_some_and(|m| *m == Method::GET || *m == Method::HEAD || *m == Method::TRACE);
        return if json_type && !bodyless_method {
            Err(error(
                400,
                json!({"statusCode":400,"code":"FST_ERR_CTP_EMPTY_JSON_BODY","error":"Bad Request","message":"Body cannot be empty when content-type is set to 'application/json'"}),
            ))
        } else {
            Ok(Value::Null)
        };
    }
    if json_type {
        let invalid = || {
            error(
                400,
                json!({"statusCode":400,"code":"FST_ERR_CTP_INVALID_JSON_BODY","error":"Bad Request","message":"Body is not valid JSON but content-type is set to 'application/json'"}),
            )
        };
        // Fastify decodes request bytes as UTF-8 with replacement, strips one
        // leading BOM and rejects prototype/constructor poisoning recursively.
        let text = String::from_utf8_lossy(bytes);
        let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
        let value: Value = serde_json::from_str(text).map_err(|_| invalid())?;
        if forbidden_json_property(&value)
            || (value.is_object() && json_object_check.is_some_and(|check| !check(text)))
        {
            return Err(invalid());
        }
        return Ok(value);
    }
    if content_type.starts_with("text/plain") {
        return Ok(Value::String(String::from_utf8_lossy(bytes).into_owned()));
    }
    Err(error(
        415,
        json!({"statusCode":415,"code":"FST_ERR_CTP_INVALID_MEDIA_TYPE","error":"Unsupported Media Type","message":"Unsupported Media Type"}),
    ))
}

fn forbidden_json_property(value: &Value) -> bool {
    match value {
        Value::Object(map) => {
            map.contains_key("__proto__")
                || map
                    .get("constructor")
                    .is_some_and(|c| c.is_object() && c.get("prototype").is_some())
                || map.values().any(forbidden_json_property)
        }
        Value::Array(array) => array.iter().any(forbidden_json_property),
        _ => false,
    }
}

#[cfg(test)]
pub(super) fn route_auth(name: &str) -> (AuthState, String) {
    let db = rusqlite::Connection::open_in_memory().unwrap();
    crate::db::migrate_database(&db).unwrap();
    let user = UserService::new(&db)
        .create_user_with_hash(name, "test-hash")
        .unwrap();
    let secret = "route-test-secret-at-least-thirty-two-bytes";
    let token = http_auth::sign_auth_token(
        &AuthUser {
            id: user.id,
            username: user.username,
        },
        secret,
    )
    .unwrap();
    let auth = AuthState::new(db, secret.into()).unwrap();
    (auth, token)
}

#[cfg(test)]
mod worker_ownership_tests {
    use super::*;

    #[tokio::test]
    async fn protected_routes_keep_auth_owner_and_body_rejections_in_order() {
        use crate::routes::{meeting_recordings::MeetingRecordingRoutes, threads::ThreadRoutes};
        use crate::services::user_secrets::UserSecretService;
        use axum::body::Body;
        use tower::ServiceExt;

        let (auth, token) = route_auth("protected-route");
        let routes = ThreadRoutes::new(auth.clone()).router().merge(
            MeetingRecordingRoutes::new(auth.clone(), UserSecretService::new("fixture"))
                .unwrap()
                .router(),
        );
        let bearer = format!("Bearer {token}");
        let send = async |builder: axum::http::request::Builder, body: &str| {
            let request = builder
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(body.to_owned()))
                .unwrap();
            routes.clone().oneshot(request).await.unwrap().status()
        };
        let settings = || axum::http::Request::patch("/api/meeting-recordings/settings");
        let list =
            || axum::http::Request::get("/api/threads").header(header::AUTHORIZATION, &bearer);
        let create = || axum::http::Request::post("/api/threads");
        let patch = || settings().header(header::AUTHORIZATION, &bearer);
        let foreign = create().header(header::ORIGIN, "https://foreign.example");
        assert_eq!(send(create(), "{").await, 401);
        assert_eq!(send(foreign, "{").await, 403);
        assert_eq!(send(list(), "").await, 200);
        let query = |params: &str| {
            axum::http::Request::get(format!("/api/threads?{params}"))
                .header(header::AUTHORIZATION, &bearer)
        };
        assert_eq!(send(query("sessionId=&session%49d=x"), "").await, 500);
        assert_eq!(send(query("limit=1&l%69mit=2"), "").await, 200);
        assert_eq!(send(settings(), "{").await, 401);
        assert_eq!(send(patch(), "{").await, 400);
        assert_eq!(send(patch(), &" ".repeat(1025)).await, 413);
        auth.with_database(|db| {
            db.execute(
                "INSERT INTO users (id,username,password_hash,created_at,updated_at)
                VALUES ('earlier','earlier','unused','0000','0000')",
                [],
            )?;
            Ok(())
        })
        .await
        .unwrap();
        assert_eq!(send(patch(), "{").await, 403);
        assert_eq!(send(list(), "").await, 200);
        auth.with_database(|db| {
            db.execute("DELETE FROM users WHERE username='protected-route'", [])?;
            Ok(())
        })
        .await
        .unwrap();
        assert_eq!(send(list(), "").await, 401);
        auth.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn supervised_worker_is_shared_with_auth_and_closed_by_supervisor() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE sample (value INTEGER)")
            .unwrap();
        let worker = DatabaseWorker::new(db, NonZeroU16::new(2).unwrap()).unwrap();
        let auth = AuthState::from_worker(worker.clone(), "test-secret".into()).unwrap();
        auth.with_database(|db| {
            db.execute("INSERT INTO sample VALUES (42)", [])?;
            Ok(())
        })
        .await
        .unwrap();
        assert_eq!(
            worker
                .run(|db| Ok(
                    db.query_row("SELECT value FROM sample", [], |row| row.get::<_, i64>(0))?
                ))
                .await
                .unwrap(),
            42
        );
        worker.shutdown().await.unwrap();
        assert!(auth.with_database(|_| Ok(())).await.is_err());
    }
}
