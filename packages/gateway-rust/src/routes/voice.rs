//! Voice HTTP surface, ported from `packages/gateway/src/routes/voice.ts`.
//!
//! Route parity with the TypeScript Fastify module:
//!
//! | method | path                              | auth | notes                                  |
//! |--------|-----------------------------------|------|----------------------------------------|
//! | POST   | `/api/voice/transcribe`           | yes  | transcript/audio -> text + consent     |
//! | POST   | `/api/voice/speak`                | yes  | text -> base64 audio                   |
//! | GET    | `/api/voice/state/{sessionId}`    | yes  | `{ state }`                            |
//! | PATCH  | `/api/voice/state/{sessionId}`    | yes  | boolean-only patch, `{ state }`        |
//! | POST   | `/api/voice/transcribe-audio`     | yes  | provider STT, `{ text }`               |
//!
//! Security notes:
//! * The router applies the same authentication and origin boundary as the
//!   Node server before dispatching any voice handler.
//! * Audio bytes never reach logs; failures surface as fixed strings.
//! * Every size bound comes from `crate::voice` (`MAX_AUDIO`, `MAX_TEXT`) or the
//!   shared body limit in `routes::auth::parse_body`.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::{get, post};
use serde_json::{Value, json};

use super::auth::{self, AuthState};
use crate::security::http_auth::AuthUser;
use crate::services::meeting_recordings::{DictationError, MeetingDictation};
use crate::text::js_trim;
use crate::voice::{
    ScopedTranscriptionHttp, StatePatch, SttProvider, TranscriptionRequest, VoiceConsent,
    VoiceFuture, VoiceService, VoiceState, normalize_transcript, resolve_consent,
    transcribe_remote, transcription_request,
};

async fn voice_auth(
    State(auth): State<AuthState>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    if let Err(response) = auth::require_user(&auth, request.headers()).await {
        return *response;
    }
    next.run(request).await
}

/// Adapter that lets an object-safe `dyn ScopedTranscriptionHttp` be handed to
/// `transcribe_remote`, which takes `&impl ScopedTranscriptionHttp` (and is
/// therefore implicitly `Sized`).
struct SttRef<'a>(&'a (dyn ScopedTranscriptionHttp + 'a));

impl ScopedTranscriptionHttp for SttRef<'_> {
    fn post(&self, request: TranscriptionRequest) -> VoiceFuture<'_, Option<Value>> {
        self.0.post(request)
    }
}

/// Session used when the request body omits `sessionId`.
pub const DEFAULT_SESSION: &str = "default";
/// Default Faster-Whisper endpoint advertised in the NOT_CONFIGURED hint.
pub const DEFAULT_WHISPER_URL: &str = "http://localhost:8178";
/// Default OpenAI-compatible base URL.
pub const DEFAULT_OPENAI_BASE_URL: &str = "https://api.openai.com/v1";
/// Default OpenAI transcription model.
pub const DEFAULT_OPENAI_TRANSCRIBE_MODEL: &str = "gpt-4o-mini-transcribe";
/// Default ElevenLabs speech-to-text model.
pub const DEFAULT_ELEVENLABS_STT_MODEL: &str = "scribe_v2";
/// Upper bound on per-process voice sessions (bounded buffer, TS parity gap).
pub const DEFAULT_MAX_SESSIONS: usize = 1_000;

// ── provider configuration ──────────────────────────────────────────

/// Static configuration for the transcription providers. Mirrors the subset of
/// `AppConfig` plus environment variables the TS handler reads.
#[derive(Clone, Debug, Default)]
pub struct VoiceRouteConfig {
    pub whisper_url: Option<String>,
    pub stt_prompt: Option<String>,
    pub openai_api_key: Option<String>,
    pub openai_base_url: Option<String>,
    pub openai_transcribe_model: Option<String>,
    pub elevenlabs_api_key: Option<String>,
    pub elevenlabs_stt_model: Option<String>,
    pub elevenlabs_language_code: Option<String>,
    pub elevenlabs_stt_url: Option<String>,
    pub wyoming_base_url: Option<String>,
    pub wyoming_token: Option<String>,
    pub wyoming_entity: Option<String>,
}

fn env_non_empty(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

impl VoiceRouteConfig {
    /// Fill unset provider fields from the process environment. The TS module
    /// reads `process.env` for the ElevenLabs/OpenAI knobs directly.
    pub fn from_env() -> Self {
        Self {
            openai_api_key: env_non_empty("OPENAI_API_KEY"),
            openai_base_url: env_non_empty("OPENAI_BASE_URL"),
            openai_transcribe_model: env_non_empty("OPENAI_TRANSCRIBE_MODEL"),
            elevenlabs_api_key: env_non_empty("ELEVENLABS_API_KEY"),
            elevenlabs_stt_model: env_non_empty("ELEVENLABS_STT_MODEL"),
            elevenlabs_language_code: env_non_empty("ELEVENLABS_LANGUAGE_CODE"),
            elevenlabs_stt_url: env_non_empty("ELEVENLABS_STT_URL"),
            wyoming_base_url: env_non_empty("HA_URL"),
            wyoming_token: env_non_empty("HA_TOKEN"),
            wyoming_entity: env_non_empty("HA_STT_ENTITY"),
            whisper_url: env_non_empty("WHISPER_URL"),
            // Dictation uses the built-in hint only when JAIT_STT_PROMPT is
            // unset. An explicit blank disables it. Account hints still win.
            stt_prompt: Some(
                std::env::var("JAIT_STT_PROMPT")
                    .unwrap_or_else(|_| crate::app_config::DEFAULT_STT_PROMPT.to_owned()),
            ),
        }
    }
}

/// Per-user settings slice needed by `transcribe-audio`.
#[derive(Clone, Debug, Default)]
pub struct VoiceSettings {
    /// `settings.sttProvider`.
    pub stt_provider: Option<String>,
    /// `settings.apiKeys` — provider URLs, tokens and prompts live here.
    pub api_keys: std::collections::BTreeMap<String, String>,
    /// `settings.disabledTools`.
    pub disabled_tools: Vec<String>,
}

impl VoiceSettings {
    /// `apiKeys[name] || undefined` — blank values are falsy in the TS code.
    pub fn key(&self, name: &str) -> Option<&str> {
        self.api_keys
            .get(name)
            .map(String::as_str)
            .filter(|v| !js_trim(v).is_empty())
    }
}

/// Settings provider. Mirrors the `settings = users.getSettings(user.id)` call.
pub trait VoiceSettingsSource: Send + Sync {
    fn settings<'a>(&'a self, user: &'a AuthUser) -> crate::voice::VoiceFuture<'a, VoiceSettings>;
}

/// Reads `stt_provider` and `api_keys` from the persisted user settings.
pub struct DbVoiceSettings {
    db: crate::db::worker::DatabaseWorker,
}

impl DbVoiceSettings {
    pub fn new(auth: &AuthState) -> Self {
        Self { db: auth.worker() }
    }
}

impl VoiceSettingsSource for DbVoiceSettings {
    fn settings<'a>(&'a self, user: &'a AuthUser) -> crate::voice::VoiceFuture<'a, VoiceSettings> {
        Box::pin(async move {
            let id = user.id.clone();
            let settings = self
                .db
                .run(move |db| Ok(crate::services::users::UserService::new(db).get_settings(&id)?))
                .await
                .map_err(|e| e.to_string())?;
            Ok(VoiceSettings {
                stt_provider: Some(settings.stt_provider),
                api_keys: settings.api_keys,
                disabled_tools: settings.disabled_tools,
            })
        })
    }
}

/// Consent manager host — same contract the TS `ConsentManager` fulfils.
pub type ConsentHost = Arc<Mutex<dyn VoiceConsent + Send>>;

/// Adapter so a boxed/dyn consent manager satisfies `&mut impl VoiceConsent`.
struct ConsentRef<'a>(&'a mut (dyn VoiceConsent + Send));

impl VoiceConsent for ConsentRef<'_> {
    fn pending(&self, session: Option<&str>) -> Vec<String> {
        self.0.pending(session)
    }
    fn resolve(
        &mut self,
        request: &str,
        approved: bool,
        source: &str,
        utterance: &str,
    ) -> Result<(), String> {
        self.0.resolve(request, approved, source, utterance)
    }
}

/// Empty consent manager used when the caller does not wire one up.
#[derive(Debug, Default)]
pub struct NoConsent;

impl VoiceConsent for NoConsent {
    fn pending(&self, _session: Option<&str>) -> Vec<String> {
        Vec::new()
    }
    fn resolve(&mut self, _r: &str, _a: bool, _s: &str, _u: &str) -> Result<(), String> {
        Err("Voice consent manager is not configured".into())
    }
}

// ── provider resolution ────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SttKind {
    Whisper,
    Gpt,
    ElevenLabs,
    Wyoming,
}

/// Owned form of a resolved [`SttProvider`], so the borrow lives in the handler.
#[derive(Clone, Debug)]
struct SttResolution {
    kind: SttKind,
    base: String,
    key: String,
    model: String,
    prompt: Option<String>,
    language: Option<String>,
    endpoint: Option<String>,
    entity: Option<String>,
}

impl SttResolution {
    fn provider(&self) -> SttProvider<'_> {
        match self.kind {
            SttKind::Whisper => SttProvider::Whisper {
                base: &self.base,
                prompt: self.prompt.as_deref(),
            },
            SttKind::Gpt => SttProvider::Gpt {
                base: &self.base,
                key: &self.key,
                model: &self.model,
                prompt: self.prompt.as_deref(),
            },
            SttKind::ElevenLabs => SttProvider::ElevenLabs {
                endpoint: self.endpoint.as_deref(),
                key: &self.key,
                model: &self.model,
                language: self.language.as_deref(),
            },
            SttKind::Wyoming => SttProvider::Wyoming {
                base: &self.base,
                token: &self.key,
                entity: self.entity.as_deref(),
            },
        }
    }

    fn empty_text_detail(&self) -> &'static str {
        match self.kind {
            SttKind::Whisper => "No text returned from Faster Whisper",
            SttKind::Gpt => "No text returned from GPT transcription",
            SttKind::ElevenLabs => "No text returned from ElevenLabs STT",
            SttKind::Wyoming => "No text returned from Wyoming STT",
        }
    }
}

// ── router state ────────────────────────────────────────────────────

#[derive(Default)]
struct WakeCandidateRateLimit {
    admissions: VecDeque<(String, Instant)>,
}

impl WakeCandidateRateLimit {
    fn admit(&mut self, user_id: &str, now: Instant) -> bool {
        const MIN_INTERVAL: Duration = Duration::from_secs(2);
        const MAX_TRACKED: usize = 512;
        let position = self.admissions.iter().position(|(id, _)| id == user_id);
        if position.is_some_and(|index| now.duration_since(self.admissions[index].1) < MIN_INTERVAL)
        {
            return false;
        }

        // The reference evicts the first insertion at capacity, even on updates.
        if self.admissions.len() == MAX_TRACKED {
            self.admissions.pop_front();
        }
        if let Some((_, last_admission)) = self.admissions.iter_mut().find(|(id, _)| id == user_id)
        {
            *last_admission = now;
        } else {
            self.admissions.push_back((user_id.to_owned(), now));
        }
        true
    }
}

/// Shared state for the voice routes.
#[derive(Clone)]
pub struct VoiceRoutes {
    auth: AuthState,
    voice: Arc<Mutex<VoiceService>>,
    consent: ConsentHost,
    stt: Option<Arc<dyn ScopedTranscriptionHttp>>,
    meeting_dictation: Option<MeetingDictation>,
    settings: Option<Arc<dyn VoiceSettingsSource>>,
    system_one: Option<Arc<crate::services::system_one::SystemOne>>,
    last_wake_candidate: Arc<Mutex<WakeCandidateRateLimit>>,
    config: VoiceRouteConfig,
    clock: Arc<dyn Fn() -> String + Send + Sync>,
}

impl VoiceRoutes {
    pub fn new(auth: AuthState, config: VoiceRouteConfig) -> Self {
        Self {
            auth,
            voice: Arc::new(Mutex::new(VoiceService::new(DEFAULT_MAX_SESSIONS))),
            consent: Arc::new(Mutex::new(NoConsent)),
            stt: None,
            meeting_dictation: None,
            settings: None,
            system_one: None,
            last_wake_candidate: Arc::new(Mutex::new(WakeCandidateRateLimit::default())),
            config,
            clock: Arc::new(iso_now),
        }
    }

    pub fn with_voice(mut self, voice: VoiceService) -> Self {
        self.voice = Arc::new(Mutex::new(voice));
        self
    }

    pub fn with_consent(mut self, consent: ConsentHost) -> Self {
        self.consent = consent;
        self
    }

    pub fn with_transcription(mut self, stt: Arc<dyn ScopedTranscriptionHttp>) -> Self {
        self.stt = Some(stt);
        self
    }

    pub(crate) fn with_meeting_dictation(mut self, dictation: MeetingDictation) -> Self {
        self.meeting_dictation = Some(dictation);
        self
    }

    pub fn with_settings(mut self, settings: Arc<dyn VoiceSettingsSource>) -> Self {
        self.settings = Some(settings);
        self
    }

    /// Decision engine used to review ambiguous wake-word transcripts.
    pub fn with_system_one(mut self, engine: Arc<crate::services::system_one::SystemOne>) -> Self {
        self.system_one = Some(engine);
        self
    }

    // ── POST /api/voice/wake-candidate ─────────────────────────────
    /// Only final ambiguous addresses reach the model; rate-limited per user.
    /// Every non-error outcome is `{ activate: false }` unless the reviewer says yes.
    pub async fn post_wake_candidate(&self, headers: HeaderMap, body: Body) -> Response {
        let user = match auth::require_user(&self.auth, &headers).await {
            Ok(user) => user,
            Err(response) => return *response,
        };
        let deny = || auth::response(200, json!({ "activate": false }));
        let parsed = match auth::parse_body_with_limit(body, &headers, 4096).await {
            Ok(value) => value,
            Err(response) => return *response,
        };
        let transcript = parsed
            .get("transcript")
            .and_then(Value::as_str)
            .map(|t| js_trim(t).to_string())
            .unwrap_or_default();
        if transcript.is_empty() || transcript.encode_utf16().count() > 1000 {
            return deny();
        }
        let (Some(settings_source), Some(engine)) = (&self.settings, &self.system_one) else {
            return deny();
        };
        let Ok(settings) = settings_source.settings(&user).await else {
            return deny();
        };
        if settings
            .disabled_tools
            .iter()
            .any(|t| t == "decision.evaluate")
        {
            return deny();
        }
        {
            let mut seen = match self.last_wake_candidate.lock() {
                Ok(guard) => guard,
                Err(poisoned) => poisoned.into_inner(),
            };
            if !seen.admit(&user.id, Instant::now()) {
                return deny();
            }
        }
        let keys: std::collections::HashMap<String, String> =
            settings.api_keys.into_iter().collect();
        let cancellation = crate::services::system_one::Cancellation::default();
        let review = crate::voice::wake_candidate::is_wake_candidate(
            &transcript,
            Some(&keys),
            Some(&cancellation),
            engine,
        );
        let activate = tokio::time::timeout(std::time::Duration::from_secs(2), review)
            .await
            .unwrap_or(false);
        auth::response(200, json!({ "activate": activate }))
    }

    pub fn with_clock(mut self, clock: Arc<dyn Fn() -> String + Send + Sync>) -> Self {
        self.clock = clock;
        self
    }

    /// Mount the voice surface on a fresh router.
    pub fn router(self) -> Router {
        let auth = self.auth.clone();
        Router::new()
            .route("/api/voice/transcribe", post(transcribe_handler))
            .route("/api/voice/speak", post(speak_handler))
            .route("/api/voice/wake-candidate", post(wake_candidate_handler))
            .route(
                "/api/voice/state/{session_id}",
                get(state_handler).patch(patch_state_handler),
            )
            .route(
                "/api/voice/transcribe-audio",
                post(transcribe_audio_handler),
            )
            .with_state(self)
            .layer(axum::middleware::from_fn_with_state(auth, voice_auth))
    }

    fn lock_voice(&self) -> MutexGuard<'_, VoiceService> {
        match self.voice.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    // ── POST /api/voice/transcribe ─────────────────────────────────
    pub async fn post_transcribe(&self, headers: HeaderMap, body: Body) -> Response {
        let body = match auth::parse_body(body, &headers).await {
            Ok(value) => value,
            Err(response) => return *response,
        };
        let session = body
            .get("sessionId")
            .and_then(Value::as_str)
            .unwrap_or(DEFAULT_SESSION)
            .to_string();
        let transcript = body
            .get("transcript")
            .and_then(Value::as_str)
            .map(str::to_string);
        let audio = body
            .get("audioBase64")
            .and_then(Value::as_str)
            .map(str::to_string);
        let now = (self.clock)();

        let outcome = {
            let mut voice = self.lock_voice();
            voice.transcribe(&session, transcript.as_deref(), audio.as_deref(), &now)
        };
        let transcription = match outcome {
            Ok(value) => value,
            Err(_) => return empty_transcript(),
        };
        if transcription.text.is_empty() {
            return empty_transcript();
        }

        let text = transcription.text.clone();
        let consent = {
            let mut host = match self.consent.lock() {
                Ok(guard) => guard,
                Err(poisoned) => poisoned.into_inner(),
            };
            resolve_consent(&mut ConsentRef(&mut *host), Some(&session), &text)
        };
        let consent = match consent {
            Ok(value) => {
                serde_json::to_value(value).unwrap_or_else(|_| json!({ "handled": false }))
            }
            Err(_) => return auth::internal_error(),
        };

        let mut payload = match serde_json::to_value(&transcription) {
            Ok(value) => value,
            Err(_) => return auth::internal_error(),
        };
        if let Value::Object(map) = &mut payload {
            map.insert("consent".into(), consent);
        }
        auth::response(200, payload)
    }

    // ── POST /api/voice/speak ──────────────────────────────────────
    pub async fn post_speak(&self, headers: HeaderMap, body: Body) -> Response {
        let body = match auth::parse_body(body, &headers).await {
            Ok(value) => value,
            Err(response) => return *response,
        };
        let session = body
            .get("sessionId")
            .and_then(Value::as_str)
            .unwrap_or(DEFAULT_SESSION)
            .to_string();
        let text = body
            .get("text")
            .and_then(Value::as_str)
            .map(|raw| js_trim(raw).to_string())
            .unwrap_or_default();
        if text.is_empty() {
            return auth::response(
                400,
                json!({ "error": "VALIDATION_ERROR", "details": "text is required" }),
            );
        }
        let now = (self.clock)();
        let outcome = {
            let mut voice = self.lock_voice();
            voice.speak(&session, &text, &now)
        };
        match outcome {
            Ok(speech) => match serde_json::to_value(&speech) {
                Ok(value) => auth::response(200, value),
                Err(_) => auth::internal_error(),
            },
            Err(detail) => auth::response(
                400,
                json!({ "error": "VALIDATION_ERROR", "details": detail }),
            ),
        }
    }

    // ── GET /api/voice/state/{sessionId} ───────────────────────────
    pub async fn get_state(&self, session_id: String) -> Response {
        let state: Result<VoiceState, String> = {
            let mut voice = self.lock_voice();
            voice.state(&session_id).cloned()
        };
        match state {
            Ok(state) => state_response(&state),
            Err(detail) => auth::response(
                400,
                json!({ "error": "VALIDATION_ERROR", "details": detail }),
            ),
        }
    }

    // ── PATCH /api/voice/state/{sessionId} ─────────────────────────
    pub async fn patch_state(
        &self,
        session_id: String,
        headers: HeaderMap,
        body: Body,
    ) -> Response {
        let body = match auth::parse_body(body, &headers).await {
            Ok(value) => value,
            Err(response) => return *response,
        };
        // Only real booleans are applied; every other key is ignored, exactly
        // like the `typeof === "boolean"` guards in the TS handler.
        let patch = StatePatch {
            wake_word_enabled: body.get("wakeWordEnabled").and_then(Value::as_bool),
            talk_mode_enabled: body.get("talkModeEnabled").and_then(Value::as_bool),
            listening: body.get("listening").and_then(Value::as_bool),
            ..StatePatch::default()
        };
        let outcome = {
            let mut voice = self.lock_voice();
            voice.update(&session_id, patch)
        };
        match outcome {
            Ok(state) => state_response(&state),
            Err(detail) => auth::response(
                400,
                json!({ "error": "VALIDATION_ERROR", "details": detail }),
            ),
        }
    }

    // ── POST /api/voice/transcribe-audio ───────────────────────────
    pub async fn post_transcribe_audio(&self, headers: HeaderMap, body: Body) -> Response {
        // The router authenticates before this configuration probe, as Node's server does.
        let Some(settings_source) = &self.settings else {
            return not_configured();
        };
        let user = match auth::require_user(&self.auth, &headers).await {
            Ok(user) => user,
            Err(response) => return *response,
        };
        let body = match auth::parse_body(body, &headers).await {
            Ok(value) => value,
            Err(response) => return *response,
        };
        let audio = body
            .get("audioBase64")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let session = body
            .get("sessionId")
            .and_then(Value::as_str)
            .unwrap_or(DEFAULT_SESSION)
            .to_string();
        if audio.is_empty() {
            return auth::response(
                400,
                json!({ "error": "VALIDATION_ERROR", "details": "audioBase64 is required" }),
            );
        }
        if body.get("chatDictation").and_then(Value::as_bool) == Some(true)
            && let Some(dictation) = &self.meeting_dictation
        {
            match dictation.configuration(user.id.clone()).await {
                Ok(Some(config)) => {
                    return match dictation.transcribe(user.id, config, &audio).await {
                        Ok(text) => {
                            auth::response(200, json!({"text": normalize_transcript(&text)}))
                        }
                        Err(DictationError::InvalidAudio) => auth::response(
                            400,
                            json!({
                                "error": "VALIDATION_ERROR",
                                "details": "Parakeet dictation requires valid audio up to five minutes long",
                            }),
                        ),
                        Err(DictationError::Busy) => auth::response(
                            429,
                            json!({
                                "error": "TRANSCRIPTION_BUSY",
                                "details": "Parakeet is transcribing another dictation",
                            }),
                        ),
                        Err(DictationError::TranscriptionFailed) => transcription_failed(
                            "Parakeet could not transcribe this dictation".into(),
                        ),
                    };
                }
                Ok(None) => {}
                Err(_) => return auth::internal_error(),
            }
        }
        let settings = match settings_source.settings(&user).await {
            Ok(settings) => settings,
            Err(_) => return auth::internal_error(),
        };
        let provider = body
            .get("provider")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| settings.stt_provider.clone())
            .unwrap_or_default();

        let resolution = match self.resolve_stt(&provider, &settings) {
            Ok(resolution) => resolution,
            Err(response) => return response,
        };
        let Some(stt) = &self.stt else {
            return not_configured();
        };
        let request = match transcription_request(resolution.provider(), &audio) {
            Ok(request) => request,
            // Node base64 decoding failures (including the size cap) are the
            // provider call throwing in TS, which maps to 502.
            Err(detail) => return transcription_failed(detail),
        };
        let text = match transcribe_remote(&SttRef(stt.as_ref()), request).await {
            Ok(Some(text)) if !text.is_empty() => text,
            Ok(_) => return transcription_failed(resolution.empty_text_detail().to_string()),
            Err(detail) => return transcription_failed(detail),
        };

        let now = (self.clock)();
        let _ = self
            .lock_voice()
            .transcribe(&session, Some(&text), None, &now);
        auth::response(200, json!({ "text": normalize_transcript(&text) }))
    }

    fn resolve_stt(
        &self,
        provider: &str,
        settings: &VoiceSettings,
    ) -> Result<SttResolution, Response> {
        let cfg = &self.config;
        match provider {
            "whisper" => {
                let Some(base) = settings.key("WHISPER_URL").or(cfg.whisper_url.as_deref()) else {
                    return Err(auth::response(
                        400,
                        json!({
                            "error": "NOT_CONFIGURED",
                            "details": "WHISPER_URL must be set in Settings → Voice or environment (default: http://localhost:8178)",
                        }),
                    ));
                };
                Ok(SttResolution {
                    kind: SttKind::Whisper,
                    base: base.to_string(),
                    key: String::new(),
                    model: String::new(),
                    prompt: prompt_for(settings, cfg),
                    language: None,
                    endpoint: None,
                    entity: None,
                })
            }
            "gpt" => {
                let key = settings
                    .key("OPENAI_API_KEY")
                    .or(cfg.openai_api_key.as_deref())
                    .map(str::to_string)
                    .filter(|k| !js_trim(k).is_empty());
                let Some(key) = key else {
                    return Err(auth::response(
                        400,
                        json!({
                            "error": "NOT_CONFIGURED",
                            "details": "OPENAI_API_KEY must be set in Settings → API keys or environment",
                        }),
                    ));
                };
                let base = settings
                    .key("OPENAI_BASE_URL")
                    .or(cfg.openai_base_url.as_deref())
                    .map(|v| js_trim(v).to_string())
                    .filter(|v| !v.is_empty())
                    .unwrap_or_else(|| DEFAULT_OPENAI_BASE_URL.to_string());
                let model = settings
                    .key("OPENAI_TRANSCRIBE_MODEL")
                    .or(cfg.openai_transcribe_model.as_deref())
                    .map(|v| js_trim(v).to_string())
                    .filter(|v| !v.is_empty())
                    .unwrap_or_else(|| DEFAULT_OPENAI_TRANSCRIBE_MODEL.to_string());
                Ok(SttResolution {
                    kind: SttKind::Gpt,
                    base,
                    key,
                    model,
                    prompt: prompt_for(settings, cfg),
                    language: None,
                    endpoint: None,
                    entity: None,
                })
            }
            "elevenlabs" => {
                let key = settings
                    .key("ELEVENLABS_API_KEY")
                    .or(cfg.elevenlabs_api_key.as_deref())
                    .map(str::to_string)
                    .filter(|k| !js_trim(k).is_empty());
                let Some(key) = key else {
                    return Err(auth::response(
                        400,
                        json!({
                            "error": "NOT_CONFIGURED",
                            "details": "ELEVENLABS_API_KEY must be set in Settings → Voice or environment",
                        }),
                    ));
                };
                let model = settings
                    .key("ELEVENLABS_STT_MODEL")
                    .or(cfg.elevenlabs_stt_model.as_deref())
                    .map(|v| js_trim(v).to_string())
                    .filter(|v| !v.is_empty())
                    .unwrap_or_else(|| DEFAULT_ELEVENLABS_STT_MODEL.to_string());
                let language = settings
                    .key("ELEVENLABS_LANGUAGE_CODE")
                    .or(cfg.elevenlabs_language_code.as_deref())
                    .map(|v| js_trim(v).to_string())
                    .filter(|v| !v.is_empty());
                let endpoint = settings
                    .key("ELEVENLABS_STT_URL")
                    .or(cfg.elevenlabs_stt_url.as_deref())
                    .map(|v| js_trim(v).to_string())
                    .filter(|v| !v.is_empty());
                Ok(SttResolution {
                    kind: SttKind::ElevenLabs,
                    base: String::new(),
                    key,
                    model,
                    prompt: None,
                    language,
                    endpoint,
                    entity: None,
                })
            }
            "wyoming" => {
                let Some(base) = settings.key("HA_URL") else {
                    return Err(ha_not_configured());
                };
                let Some(token) = settings.key("HA_TOKEN") else {
                    return Err(ha_not_configured());
                };
                Ok(SttResolution {
                    kind: SttKind::Wyoming,
                    base: base.to_string(),
                    key: token.to_string(),
                    model: String::new(),
                    prompt: None,
                    language: None,
                    endpoint: None,
                    entity: settings
                        .key("HA_STT_ENTITY")
                        .map(|v| js_trim(v).to_string())
                        .filter(|v| !v.is_empty()),
                })
            }
            _ => Err(auth::response(
                400,
                json!({ "error": "VALIDATION_ERROR", "details": "Unsupported STT provider" }),
            )),
        }
    }
}

fn prompt_for(settings: &VoiceSettings, cfg: &VoiceRouteConfig) -> Option<String> {
    settings
        .key("STT_PROMPT")
        .map(|v| js_trim(v).to_string())
        .filter(|v| !v.is_empty())
        .or_else(|| {
            cfg.stt_prompt
                .as_deref()
                .map(|v| js_trim(v).to_string())
                .filter(|v| !v.is_empty())
        })
}

fn ha_not_configured() -> Response {
    auth::response(
        400,
        json!({
            "error": "NOT_CONFIGURED",
            "details": "HA_URL and HA_TOKEN must be set in Settings → API keys",
        }),
    )
}

fn not_configured() -> Response {
    auth::response(
        501,
        json!({
            "error": "NOT_CONFIGURED",
            "details": "Voice audio transcription not available",
        }),
    )
}

fn transcription_failed(details: String) -> Response {
    auth::response(
        502,
        json!({ "error": "TRANSCRIPTION_FAILED", "details": details }),
    )
}

fn empty_transcript() -> Response {
    auth::response(
        400,
        json!({
            "error": "VALIDATION_ERROR",
            "details": "No transcript or audio provided",
        }),
    )
}

fn state_response(state: &VoiceState) -> Response {
    match serde_json::to_value(state) {
        Ok(value) => auth::response(200, json!({ "state": value })),
        Err(_) => auth::internal_error(),
    }
}

// ── axum handlers ───────────────────────────────────────────────────

async fn transcribe_handler(
    State(routes): State<VoiceRoutes>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    routes.post_transcribe(headers, body).await
}

async fn wake_candidate_handler(
    State(routes): State<VoiceRoutes>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    routes.post_wake_candidate(headers, body).await
}

async fn speak_handler(
    State(routes): State<VoiceRoutes>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    routes.post_speak(headers, body).await
}

async fn state_handler(
    State(routes): State<VoiceRoutes>,
    Path(session_id): Path<String>,
) -> Response {
    routes.get_state(session_id).await
}

async fn patch_state_handler(
    State(routes): State<VoiceRoutes>,
    Path(session_id): Path<String>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    routes.patch_state(session_id, headers, body).await
}

async fn transcribe_audio_handler(
    State(routes): State<VoiceRoutes>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    routes.post_transcribe_audio(headers, body).await
}

// ── clock ───────────────────────────────────────────────────────────

fn iso_now() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.000Z",
        year,
        month,
        day,
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

/// Howard Hinnant's `civil_from_days`.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;
    use crate::security::http_auth::sign_auth_token;
    use axum::body::to_bytes;
    use axum::http::HeaderValue;
    use axum::http::{StatusCode, header};
    use std::path::PathBuf;
    use std::sync::Mutex as StdMutex;

    const NOW: &str = "2024-05-01T00:00:00.000Z";
    const SECRET: &str = "voice-fixture-key";

    // ── fixtures ───────────────────────────────────────────────────
    struct Fixture {
        auth: AuthState,
        token: String,
    }

    fn fixture() -> Fixture {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/gateway-rust/voice-routes")
            .join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&root).unwrap();
        let db = db::open_database(&root.join("voice.sqlite")).unwrap();
        db::migrate_database(&db).unwrap();
        db.execute(
            "INSERT INTO users(id,username,password_hash,created_at,updated_at) \
             VALUES('owner','owner','unused','now','now')",
            [],
        )
        .unwrap();
        let user = AuthUser {
            id: "owner".into(),
            username: "owner".into(),
        };
        let token = sign_auth_token(&user, SECRET).unwrap();
        Fixture {
            auth: AuthState::new(db, SECRET.to_string()).unwrap(),
            token,
        }
    }

    fn authed_headers(token: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        );
        headers.insert(
            header::AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {token}")).unwrap(),
        );
        headers.insert(
            header::COOKIE,
            HeaderValue::from_str(&format!("jait_token={token}")).unwrap(),
        );
        headers
    }

    fn anon_headers() -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        );
        headers
    }

    fn json_body(value: Value) -> Body {
        Body::from(value.to_string())
    }

    async fn read(response: Response) -> (StatusCode, Value) {
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 8 * 1024 * 1024)
            .await
            .unwrap();
        let value = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap_or(Value::Null)
        };
        (status, value)
    }

    #[test]
    fn wake_candidate_capacity_evicts_the_first_inserted_user() {
        let mut limit = WakeCandidateRateLimit::default();
        let start = Instant::now();
        assert!(limit.admit("first", start));
        assert!(limit.admit("second", start));
        assert!(!limit.admit("first", start + Duration::from_millis(1999)));

        let later = start + Duration::from_secs(2);
        assert!(limit.admit("first", later));
        for id in 2..512 {
            assert!(limit.admit(&id.to_string(), later));
        }
        assert!(limit.admit("new", later));
        assert!(limit.admit("first", later));
        assert!(!limit.admit("new", later));
    }

    #[tokio::test]
    async fn wake_candidate_uses_the_bounded_json_body_contract() {
        let Fixture { auth, token } = fixture();
        let routes = VoiceRoutes::new(auth, VoiceRouteConfig::default());
        let mut headers = authed_headers(&token);
        let (status, body) = read(
            routes
                .post_wake_candidate(headers.clone(), Body::from("{"))
                .await,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["code"], "FST_ERR_CTP_INVALID_JSON_BODY");

        let oversized = json_body(json!({ "transcript": "a".repeat(4096) }));
        let (status, body) =
            read(routes.post_wake_candidate(headers.clone(), oversized).await).await;
        assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
        assert_eq!(body["code"], "FST_ERR_CTP_BODY_TOO_LARGE");

        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/octet-stream"),
        );
        let (status, body) =
            read(routes.post_wake_candidate(headers, Body::from("{}")).await).await;
        assert_eq!(status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
        assert_eq!(body["code"], "FST_ERR_CTP_INVALID_MEDIA_TYPE");
    }

    fn config(whisper: Option<&str>) -> VoiceRouteConfig {
        VoiceRouteConfig {
            whisper_url: whisper.map(str::to_string),
            ..VoiceRouteConfig::default()
        }
    }

    fn route_config(whisper: Option<&str>) -> VoiceRouteConfig {
        config(whisper)
    }

    struct FakeSettings {
        settings: VoiceSettings,
    }

    impl VoiceSettingsSource for FakeSettings {
        fn settings<'a>(
            &'a self,
            user: &'a AuthUser,
        ) -> crate::voice::VoiceFuture<'a, VoiceSettings> {
            assert_eq!(user.id, "owner");
            Box::pin(async move { Ok(self.settings.clone()) })
        }
    }

    /// Records requests and replays a canned provider reply.
    struct FakeHttp {
        reply: StdMutex<Result<Option<Value>, String>>,
        seen: StdMutex<Vec<TranscriptionRequest>>,
    }

    impl FakeHttp {
        fn answering(text: &str) -> Arc<Self> {
            Arc::new(Self {
                reply: StdMutex::new(Ok(Some(json!({ "text": text })))),
                seen: StdMutex::new(Vec::new()),
            })
        }
        fn failing(detail: &str) -> Arc<Self> {
            Arc::new(Self {
                reply: StdMutex::new(Err(detail.to_string())),
                seen: StdMutex::new(Vec::new()),
            })
        }
        fn requests(&self) -> usize {
            self.seen.lock().unwrap().len()
        }
        fn last_url(&self) -> Option<String> {
            self.seen.lock().unwrap().last().map(|r| r.url.clone())
        }
    }

    // FakeHttp must satisfy the async trait object; implement on the Arc
    // wrapper via an inner type so `Arc<FakeHttp>` can be coerced.
    impl ScopedTranscriptionHttp for FakeHttp {
        fn post(&self, request: TranscriptionRequest) -> VoiceFuture<'_, Option<Value>> {
            self.seen.lock().unwrap().push(request);
            let reply = self.reply.lock().unwrap().clone();
            Box::pin(async move { reply })
        }
    }

    fn settings_with(provider: Option<&str>, keys: &[(&str, &str)]) -> VoiceSettings {
        let mut api_keys = std::collections::BTreeMap::new();
        for (name, value) in keys {
            api_keys.insert((*name).to_string(), (*value).to_string());
        }
        VoiceSettings {
            stt_provider: provider.map(str::to_string),
            api_keys,
            disabled_tools: Vec::new(),
        }
    }

    fn wired(
        fix: Fixture,
        cfg: VoiceRouteConfig,
        settings: VoiceSettings,
        http: Arc<FakeHttp>,
    ) -> VoiceRoutes {
        VoiceRoutes::new(fix.auth, cfg)
            .with_transcription(http)
            .with_settings(Arc::new(FakeSettings { settings }))
            .with_clock(Arc::new(|| NOW.to_string()))
    }

    // ── 1. POST /api/voice/transcribe ──────────────────────────────

    #[tokio::test]
    async fn transcribe_without_transcript_or_audio_is_a_validation_error() {
        let fix = fixture();
        let routes = VoiceRoutes::new(fix.auth, route_config(None));
        let (status, body) = read(
            routes
                .post_transcribe(anon_headers(), json_body(json!({})))
                .await,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["error"], "VALIDATION_ERROR");
        assert_eq!(body["details"], "No transcript or audio provided");
    }

    #[tokio::test]
    async fn transcribe_rejects_a_malformed_json_body() {
        let fix = fixture();
        let routes = VoiceRoutes::new(fix.auth, route_config(None));
        let (status, body) = read(
            routes
                .post_transcribe(anon_headers(), Body::from("{not-json"))
                .await,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(
            body.get("error").is_some(),
            "expected an error envelope: {body}"
        );
    }

    #[tokio::test]
    async fn transcribe_echoes_the_transcript_and_reports_consent() {
        let fix = fixture();
        let routes = VoiceRoutes::new(fix.auth, route_config(None));
        let (status, body) = read(
            routes
                .post_transcribe(
                    anon_headers(),
                    json_body(json!({ "sessionId": "s1", "transcript": "hello there" })),
                )
                .await,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["text"], "hello there");
        assert!(
            body.get("consent").is_some(),
            "consent envelope missing: {body}"
        );
        assert!(
            !body.to_string().contains("hello there\",\"consent"),
            "leak check"
        );
    }

    // ── 2. POST /api/voice/transcribe-audio ────────────────────────

    #[tokio::test]
    async fn transcribe_audio_is_501_before_auth_when_not_wired() {
        let fix = fixture();
        let routes = VoiceRoutes::new(fix.auth, route_config(Some("http://127.0.0.1:8178")));
        // No credentials at all: the NOT_CONFIGURED probe must win.
        let (status, body) = read(
            routes
                .post_transcribe_audio(anon_headers(), json_body(json!({ "audioBase64": "AAAA" })))
                .await,
        )
        .await;
        assert_eq!(status, StatusCode::NOT_IMPLEMENTED);
        assert_eq!(body["error"], "NOT_CONFIGURED");
        assert_eq!(body["details"], "Voice audio transcription not available");
    }

    #[tokio::test]
    async fn transcribe_audio_requires_a_session_once_configured() {
        let fix = fixture();
        let http = FakeHttp::answering("ignored");
        let routes = wired(
            fix,
            route_config(Some("http://127.0.0.1:8178")),
            settings_with(Some("whisper"), &[]),
            http.clone(),
        );
        let (status, _body) = read(
            routes
                .post_transcribe_audio(anon_headers(), json_body(json!({ "audioBase64": "AAAA" })))
                .await,
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert_eq!(http.requests(), 0, "no upstream call before auth");
    }

    #[tokio::test]
    async fn transcribe_audio_rejects_an_empty_payload() {
        let fix = fixture();
        let token = fix.token.clone();
        let http = FakeHttp::answering("ignored");
        let routes = wired(
            fix,
            route_config(Some("http://127.0.0.1:8178")),
            settings_with(Some("whisper"), &[]),
            http.clone(),
        );
        let (status, body) = read(
            routes
                .post_transcribe_audio(
                    authed_headers(&token),
                    json_body(json!({ "sessionId": "s1" })),
                )
                .await,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["error"], "VALIDATION_ERROR");
        assert_eq!(body["details"], "audioBase64 is required");
        assert_eq!(http.requests(), 0);
    }

    #[tokio::test]
    async fn transcribe_audio_requires_a_whisper_url() {
        let fix = fixture();
        let token = fix.token.clone();
        let http = FakeHttp::answering("ignored");
        let routes = wired(
            fix,
            route_config(None),
            settings_with(Some("whisper"), &[]),
            http.clone(),
        );
        let (status, body) = read(
            routes
                .post_transcribe_audio(
                    authed_headers(&token),
                    json_body(json!({ "audioBase64": "AAAA" })),
                )
                .await,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["error"], "NOT_CONFIGURED");
        let details = body["details"].as_str().unwrap_or_default();
        assert!(
            details.contains("WHISPER_URL must be set"),
            "unexpected details: {details}"
        );
        assert_eq!(http.requests(), 0);
    }

    #[tokio::test]
    async fn transcribe_audio_maps_provider_failures_to_502() {
        let fix = fixture();
        let token = fix.token.clone();
        let http = FakeHttp::failing("Transcription timed out after 15000ms");
        let routes = wired(
            fix,
            route_config(Some("http://127.0.0.1:8178")),
            settings_with(Some("whisper"), &[]),
            http.clone(),
        );
        let (status, body) = read(
            routes
                .post_transcribe_audio(
                    authed_headers(&token),
                    json_body(json!({ "audioBase64": "AAAA" })),
                )
                .await,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_GATEWAY);
        assert_eq!(body["error"], "TRANSCRIPTION_FAILED");
        assert_eq!(body["details"], "Transcription timed out after 15000ms");
        assert_eq!(http.requests(), 1);
    }

    #[tokio::test]
    async fn transcribe_audio_returns_the_transcript_from_the_provider() {
        let fix = fixture();
        let token = fix.token.clone();
        let http = FakeHttp::answering("  hi from whisper  ");
        let routes = wired(
            fix,
            route_config(Some("http://127.0.0.1:8178")),
            settings_with(Some("whisper"), &[]),
            http.clone(),
        );
        let (status, body) = read(
            routes
                .post_transcribe_audio(
                    authed_headers(&token),
                    json_body(json!({ "audioBase64": "AAAA" })),
                )
                .await,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(http.requests(), 1);
        let url = http.last_url().expect("provider request recorded");
        assert!(
            url.starts_with("http://127.0.0.1:8178"),
            "unexpected upstream url: {url}"
        );
        assert_eq!(body, json!({ "text": "  hi from whisper  " }));
    }

    #[tokio::test]
    async fn transcribe_audio_prefers_the_settings_whisper_url() {
        let fix = fixture();
        let token = fix.token.clone();
        let http = FakeHttp::answering("ok");
        let routes = wired(
            fix,
            route_config(Some("http://127.0.0.1:8178")),
            settings_with(Some("whisper"), &[("WHISPER_URL", "http://127.0.0.1:9999")]),
            http.clone(),
        );
        let (status, _body) = read(
            routes
                .post_transcribe_audio(
                    authed_headers(&token),
                    json_body(json!({ "audioBase64": "AAAA" })),
                )
                .await,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let url = http.last_url().expect("provider request recorded");
        assert!(
            url.starts_with("http://127.0.0.1:9999"),
            "settings URL should win: {url}"
        );
    }

    #[tokio::test]
    async fn transcribe_audio_sends_gpt_multipart_request() {
        let fix = fixture();
        let token = fix.token.clone();
        let mut cfg = config(None);
        cfg.openai_api_key = Some("fixture-key".into());
        cfg.openai_base_url = Some("http://127.0.0.1:9999/v1/".into());
        let http = FakeHttp::answering("from gpt");
        let routes = wired(
            fix,
            cfg,
            settings_with(Some("gpt"), &[("STT_PROMPT", "  Jait  ")]),
            http.clone(),
        );
        let (status, body) = read(
            routes
                .post_transcribe_audio(
                    authed_headers(&token),
                    json_body(json!({ "audioBase64": "aGk=" })),
                )
                .await,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body, json!({ "text": "from gpt" }));
        let seen = http.seen.lock().unwrap();
        let req = seen.last().expect("provider request recorded");
        assert_eq!(req.url, "http://127.0.0.1:9999/v1/audio/transcriptions");
        assert!(req.multipart);
        assert_eq!(req.file_field, "file");
        assert_eq!(req.audio, b"hi");
        assert!(
            req.headers
                .contains(&("Authorization".into(), "Bearer fixture-key".into()))
        );
        assert!(
            req.fields
                .contains(&("model".into(), DEFAULT_OPENAI_TRANSCRIBE_MODEL.into()))
        );
        assert!(req.fields.contains(&("prompt".into(), "Jait".into())));
    }

    #[tokio::test]
    async fn transcribe_audio_sends_elevenlabs_multipart_request() {
        let fix = fixture();
        let token = fix.token.clone();
        let mut cfg = config(None);
        cfg.elevenlabs_api_key = Some("el-key".into());
        cfg.elevenlabs_stt_url = Some("http://127.0.0.1:9998/v1/speech-to-text/".into());
        cfg.elevenlabs_stt_model = Some("scribe_v2".into());
        cfg.elevenlabs_language_code = Some("de".into());
        let http = FakeHttp::answering("from elevenlabs");
        let routes = wired(
            fix,
            cfg,
            settings_with(Some("elevenlabs"), &[("STT_PROMPT", "ignored")]),
            http.clone(),
        );
        let (status, body) = read(
            routes
                .post_transcribe_audio(
                    authed_headers(&token),
                    json_body(json!({ "audioBase64": "aGk=" })),
                )
                .await,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body, json!({ "text": "from elevenlabs" }));
        let seen = http.seen.lock().unwrap();
        let req = seen.last().expect("provider request recorded");
        assert_eq!(req.url, "http://127.0.0.1:9998/v1/speech-to-text");
        assert!(req.multipart);
        assert_eq!(req.file_field, "file");
        assert_eq!(req.audio, b"hi");
        assert!(
            req.headers
                .contains(&("xi-api-key".into(), "el-key".into()))
        );
        assert!(
            req.fields
                .contains(&("model_id".into(), "scribe_v2".into()))
        );
        assert!(req.fields.contains(&("language_code".into(), "de".into())));
        assert!(!req.fields.iter().any(|(name, _)| name == "prompt"));
    }

    #[tokio::test]
    async fn transcribe_audio_sends_whisper_prompt_multipart_request() {
        let fix = fixture();
        let token = fix.token.clone();
        let mut cfg = config(None);
        cfg.whisper_url = Some("http://127.0.0.1:9997/".into());
        let http = FakeHttp::answering("from whisper");
        let routes = wired(
            fix,
            cfg,
            settings_with(Some("whisper"), &[("STT_PROMPT", "  Jait  ")]),
            http.clone(),
        );
        let (status, body) = read(
            routes
                .post_transcribe_audio(
                    authed_headers(&token),
                    json_body(json!({ "audioBase64": "aGk=" })),
                )
                .await,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body, json!({ "text": "from whisper" }));
        let seen = http.seen.lock().unwrap();
        let req = seen.last().expect("provider request recorded");
        assert_eq!(req.url, "http://127.0.0.1:9997/transcribe");
        assert!(req.multipart);
        assert_eq!(req.file_field, "audio");
        assert_eq!(req.audio, b"hi");
        assert_eq!(req.fields, vec![("prompt".into(), "Jait".into())]);
        assert!(
            req.headers
                .iter()
                .all(|(name, _)| !name.eq_ignore_ascii_case("authorization"))
        );
    }

    #[tokio::test]
    async fn gpt_transcription_model_prefers_saved_settings_then_environment() {
        let fix = fixture();
        let mut cfg = config(None);
        cfg.openai_api_key = Some("fixture-key".into());
        let settings = VoiceSettings::default();
        let routes = VoiceRoutes::new(fix.auth.clone(), cfg.clone());
        assert_eq!(
            routes.resolve_stt("gpt", &settings).unwrap().model,
            DEFAULT_OPENAI_TRANSCRIBE_MODEL
        );

        cfg.openai_transcribe_model = Some("environment-model".into());
        let routes = VoiceRoutes::new(fix.auth, cfg);
        for (saved, expected) in [(" ", "environment-model"), (" saved-model ", "saved-model")] {
            let settings = settings_with(None, &[("OPENAI_TRANSCRIBE_MODEL", saved)]);
            let provider = routes.resolve_stt("gpt", &settings).unwrap();
            assert_eq!(provider.model, expected);
            assert_eq!(
                provider.empty_text_detail(),
                "No text returned from GPT transcription"
            );
        }
    }

    #[tokio::test]
    async fn transcription_requests_are_bounded_in_size() {
        // 23M base64 chars decode to ~17.25 MiB, past the 16 MiB cap.
        let oversized = "A".repeat(23_000_000);
        let err = crate::voice::transcription_request(
            crate::voice::SttProvider::Whisper {
                base: "http://127.0.0.1:8178",
                prompt: None,
            },
            &oversized,
        )
        .err()
        .expect("oversized audio must be rejected");
        assert!(
            err.to_lowercase().contains("too large"),
            "unexpected error: {err}"
        );
    }

    // ── 3. POST /api/voice/speak + PATCH /api/voice/state ──────────

    #[tokio::test]
    async fn speak_rejects_blank_text() {
        let fix = fixture();
        let routes = VoiceRoutes::new(fix.auth, route_config(None));
        let (status, body) = read(
            routes
                .post_speak(anon_headers(), json_body(json!({ "text": "   " })))
                .await,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["error"], "VALIDATION_ERROR");
    }

    #[tokio::test]
    async fn patch_state_only_applies_boolean_toggles() {
        let fix = fixture();
        let routes = VoiceRoutes::new(fix.auth, route_config(None));
        let (status, body) = read(
            routes
                .patch_state(
                    "s1".to_string(),
                    anon_headers(),
                    json_body(json!({
                        "wakeWordEnabled": false,
                        "listening": true,
                        "bogus": "nope",
                        "sessionId": "other"
                    })),
                )
                .await,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let encoded = body.to_string();
        assert!(
            encoded.contains("wakeWordEnabled"),
            "missing state: {encoded}"
        );
        assert!(encoded.contains("listening"), "missing state: {encoded}");
        assert!(!encoded.contains("bogus"), "unknown keys must be ignored");
    }
}
