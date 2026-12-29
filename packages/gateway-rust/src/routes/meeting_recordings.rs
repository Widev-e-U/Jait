//! Owner-only meeting configuration and bounded live service requests.
mod notes;
mod participant_voices;

use super::auth::{self, AuthState, response};
use crate::services::{
    meeting_jobs::{
        self, AttachmentInput, CreateRecording, MeetingJob, MeetingJobStore, TranscriptReview,
    },
    meeting_recordings::{
        self, MeetingConfiguration, MeetingDictation, PreviewAudio, SettingsSave, SettingsUpdate,
        SettingsValidation, VoiceLabel,
    },
    meeting_worker::MeetingWorker,
    user_secrets::UserSecretService,
    users::UserService,
};
use axum::{
    Router,
    extract::{Path, Request, State},
    http::{
        HeaderMap, Method,
        header::{CACHE_CONTROL, CONTENT_TYPE, HeaderValue},
    },
    response::Response,
    routing::{delete, get, post, put},
};
use serde::Deserialize;
use serde_json::json;
use std::sync::{Arc, LazyLock};
use tokio::sync::Semaphore;

#[derive(Clone)]
pub struct MeetingRecordingRoutes {
    auth: AuthState,
    secrets: UserSecretService,
    client: reqwest::Client,
    checks: Arc<Semaphore>,
    previews: Arc<Semaphore>,
    asks: Arc<Semaphore>,
    worker: MeetingWorker,
}

impl MeetingRecordingRoutes {
    pub fn new(auth: AuthState, secrets: UserSecretService) -> Result<Self, reqwest::Error> {
        let client = meeting_recordings::local_client()?;
        let worker = MeetingWorker::new(auth.worker(), secrets.clone(), client.clone());
        Ok(Self {
            auth,
            secrets,
            client,
            worker,
            checks: Arc::new(Semaphore::new(1)),
            previews: Arc::new(Semaphore::new(1)),
            asks: Arc::new(Semaphore::new(1)),
        })
    }

    pub(crate) fn with_provider(mut self, provider: meeting_recordings::MeetingProvider) -> Self {
        self.worker.set_provider(provider);
        self
    }

    pub(crate) fn dictation(&self) -> MeetingDictation {
        MeetingDictation::new(
            self.auth.worker(),
            self.secrets.clone(),
            self.client.clone(),
        )
    }

    pub fn worker(&self) -> MeetingWorker {
        self.worker.clone()
    }

    pub fn router(self) -> Router {
        Router::new()
            .merge(participant_voices::router())
            .merge(notes::router())
            .route(
                "/api/meeting-recordings/settings",
                get(settings).put(settings).patch(patch_settings),
            )
            .route(
                "/api/meeting-recordings/summary-models",
                get(summary_models),
            )
            .route("/api/meeting-recordings/test", post(check))
            .route("/api/meeting-recordings/preview", post(preview))
            .route("/api/meeting-recordings/ask", post(ask_question))
            .route("/api/meeting-recordings/jobs", get(latest).post(create))
            .route("/api/meeting-recordings/jobs/{id}/audio", put(append))
            .route("/api/meeting-recordings/jobs/{id}/submit", post(submit))
            .route("/api/meeting-recordings/jobs/{id}/retry", post(retry))
            .route("/api/meeting-recordings/jobs/{id}/save", post(save))
            .route(
                "/api/meeting-recordings/jobs/{id}/attachments",
                post(attachments_add),
            )
            .route(
                "/api/meeting-recordings/jobs/{id}/attachments/{attachmentId}",
                delete(attachments_remove),
            )
            .route(
                "/api/meeting-recordings/notes/{id}/attachments/{attachmentId}",
                get(attachment_read),
            )
            .route("/api/meeting-recordings/jobs/{id}", delete(discard))
            .with_state(self)
    }

    async fn owner(&self, headers: &HeaderMap) -> Result<String, Box<Response>> {
        let user = auth::require_user(&self.auth, headers).await?;
        let owner = user.id.clone();
        let is_owner = self
            .auth
            .worker()
            .run(move |db| Ok(UserService::new(db).is_owner(&owner)?))
            .await
            .map_err(|_| Box::new(internal_error()))?;
        if !is_owner {
            return Err(Box::new(response(
                403,
                json!({"error":"Only the gateway owner can configure or use meeting recording."}),
            )));
        }
        Ok(user.id)
    }

    async fn public_setup(&self, owner: String, config: &MeetingConfiguration) -> Response {
        let provider = self
            .auth
            .worker()
            .run(move |db| {
                let users = UserService::new(db);
                if !users.is_owner(&owner)? {
                    return Ok(None);
                }
                Ok(Some(users.get_settings(&owner)?.chat_provider))
            })
            .await;
        match provider {
            Ok(Some(provider)) => {
                let mut setup = json!(config.setup());
                setup["chatProvider"] = json!(provider);
                response(200, setup)
            }
            Ok(None) => job_error(
                403,
                "Only the gateway owner can configure or use meeting recording.",
            ),
            Err(_) => internal_error(),
        }
    }

    async fn load(&self, owner: String) -> Result<MeetingConfiguration, Box<Response>> {
        let secrets = self.secrets.clone();
        self.auth
            .worker()
            .run(move |db| MeetingConfiguration::load(db, &secrets, &owner))
            .await
            .map_err(|_| Box::new(internal_error()))
    }
    async fn ensure_configured(&self, owner: &str) -> Result<(), Box<Response>> {
        if self.load(owner.to_owned()).await?.configured() {
            return Ok(());
        }
        Err(Box::new(job_error(409, "Complete meeting settings first.")))
    }

    async fn job_change(
        &self,
        operation: impl FnOnce(
            &rusqlite::Connection,
        ) -> Result<Option<MeetingJob>, crate::db::worker::OperationError>
        + Send
        + 'static,
        conflict: &str,
        wake: bool,
    ) -> Response {
        let worker = self.worker.clone();
        match self
            .auth
            .worker()
            .run(move |db| {
                let result = operation(db)?;
                // Wake after the durable change, even if the HTTP caller has disconnected.
                if wake && result.is_some() {
                    worker.wake();
                }
                Ok(result)
            })
            .await
        {
            Ok(Some(job)) => response(200, json!(job)),
            Ok(None) => job_error(409, conflict),
            Err(_) => internal_error(),
        }
    }
}

fn internal_error() -> Response {
    response(500, json!({"error":"Internal Server Error"}))
}

async fn settings(State(state): State<MeetingRecordingRoutes>, request: Request) -> Response {
    let owner = match state.owner(request.headers()).await {
        Ok(owner) => owner,
        Err(error) => return *error,
    };
    let method = request.method().clone();
    let (parts, body) = request.into_parts();
    let body =
        match auth::parse_body_with_limit_for_method(&method, body, &parts.headers, 8192).await {
            Ok(body) => body,
            Err(error) => return *error,
        };
    if method == Method::GET || method == Method::HEAD {
        return match state.load(owner.clone()).await {
            Ok(configuration) => state.public_setup(owner, &configuration).await,
            Err(error) => *error,
        };
    }
    let update = match serde_json::from_value::<SettingsUpdate>(body)
        .map_err(|_| SettingsValidation::Invalid)
        .and_then(SettingsUpdate::validate)
    {
        Ok(update) => update,
        Err(SettingsValidation::Invalid) => {
            return response(400, json!({"error":"Invalid meeting settings."}));
        }
        Err(SettingsValidation::Endpoint) => {
            return response(
                400,
                json!({"error":"Use HTTP(S) endpoint URLs with explicit ports and a private IP or localhost."}),
            );
        }
    };
    let secrets = state.secrets.clone();
    settings_saved(
        &state,
        owner.clone(),
        state
            .auth
            .worker()
            .run(move |db| update.save(db, &secrets, &owner))
            .await,
    )
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SettingsPatch {
    dictation_voice_label: VoiceLabel,
}

async fn patch_settings(State(state): State<MeetingRecordingRoutes>, request: Request) -> Response {
    let owner = match state.owner(request.headers()).await {
        Ok(owner) => owner,
        Err(error) => return *error,
    };
    let (parts, body) = request.into_parts();
    let body = match auth::parse_body_with_limit(body, &parts.headers, 1024).await {
        Ok(body) => body,
        Err(error) => return *error,
    };
    let Ok(patch) = serde_json::from_value::<SettingsPatch>(body) else {
        return job_error(400, "Invalid speaker name.");
    };
    let secrets = state.secrets.clone();
    settings_saved(
        &state,
        owner.clone(),
        state
            .auth
            .worker()
            .run(move |db| {
                MeetingConfiguration::patch_voice_label(
                    db,
                    &secrets,
                    &owner,
                    patch.dictation_voice_label,
                )
            })
            .await,
    )
    .await
}

async fn settings_saved(
    state: &MeetingRecordingRoutes,
    owner: String,
    result: Result<SettingsSave, crate::db::worker::DatabaseError>,
) -> Response {
    match result {
        Ok(SettingsSave::Saved(configuration)) => state.public_setup(owner, &configuration).await,
        Ok(SettingsSave::ObsidianTokenConflict) => job_error(
            409,
            "Clear the saved Obsidian token before changing its endpoint.",
        ),
        Ok(SettingsSave::MissingParakeet) => {
            job_error(400, "Save a Parakeet URL to enable the voice profile.")
        }
        Ok(SettingsSave::UntrainedVoice) => job_error(
            409,
            "Train your own voice profile before enabling meeting voice collection.",
        ),
        Err(_) => internal_error(),
    }
}

async fn summary_models(
    State(state): State<MeetingRecordingRoutes>,
    headers: HeaderMap,
) -> Response {
    let owner = match state.owner(&headers).await {
        Ok(owner) => owner,
        Err(error) => return *error,
    };
    let configuration = match state.load(owner).await {
        Ok(configuration) => configuration,
        Err(error) => return *error,
    };
    if !configuration.has_nemotron_endpoint() {
        return job_error(409, "Save the Nemotron URL first.");
    }
    match configuration.summary_models(&state.client).await {
        Some(models) => response(200, json!(models)),
        None => job_error(502, "Could not load models from the saved Nemotron URL."),
    }
}

async fn check(State(state): State<MeetingRecordingRoutes>, request: Request) -> Response {
    let owner = match state.owner(request.headers()).await {
        Ok(owner) => owner,
        Err(error) => return *error,
    };
    let (parts, body) = request.into_parts();
    if let Err(error) = auth::parse_body_with_limit(body, &parts.headers, 4096).await {
        return *error;
    }
    let configuration = match state.load(owner).await {
        Ok(configuration) => configuration,
        Err(error) => return *error,
    };
    if !configuration.configured() {
        return response(
            409,
            json!({"error":"Complete and save meeting settings first."}),
        );
    }
    let Ok(_permit) = state.checks.try_acquire() else {
        return response(
            409,
            json!({"error":"A connection test is already running."}),
        );
    };
    response(
        200,
        json!(meeting_recordings::connection_checks(&state.client, &configuration).await),
    )
}

async fn preview(State(state): State<MeetingRecordingRoutes>, request: Request) -> Response {
    let owner = match state.owner(request.headers()).await {
        Ok(owner) => owner,
        Err(error) => return *error,
    };
    let (parts, body) = request.into_parts();
    let body = match auth::parse_body_with_limit(body, &parts.headers, 710_000).await {
        Ok(body) => body,
        Err(error) => return *error,
    };
    let configuration = match state.load(owner).await {
        Ok(configuration) => configuration,
        Err(error) => return *error,
    };
    if !configuration.configured() {
        return response(409, json!({"error":"Complete meeting settings first."}));
    }
    let Some((bytes, mime, identify_speaker)) = serde_json::from_value::<PreviewAudio>(body)
        .ok()
        .and_then(PreviewAudio::decode)
    else {
        return response(400, json!({"error":"Invalid preview audio."}));
    };
    let Ok(_permit) = state.previews.try_acquire() else {
        return response(
            429,
            json!({"error":"Parakeet is processing another preview."}),
        );
    };
    match meeting_recordings::preview(&state.client, &configuration, bytes, mime, identify_speaker)
        .await
    {
        Some(segments) => response(200, json!(segments)),
        None => response(
            502,
            json!({"error":"Parakeet could not transcribe this preview."}),
        ),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AskRequest {
    transcript: String,
    question: String,
    history: Vec<meeting_recordings::MeetingChatMessage>,
}

fn utf16_len(value: &str) -> usize {
    value.encode_utf16().count()
}

async fn ask_question(State(state): State<MeetingRecordingRoutes>, request: Request) -> Response {
    let owner = match state.owner(request.headers()).await {
        Ok(owner) => owner,
        Err(error) => return *error,
    };
    let configuration = match state.load(owner.clone()).await {
        Ok(configuration) => configuration,
        Err(error) => return *error,
    };
    if !configuration.configured() {
        return response(409, json!({"error":"Complete meeting settings first."}));
    }
    let (parts, body) = request.into_parts();
    let body = match auth::parse_body_with_limit(
        body,
        &parts.headers,
        meeting_recordings::ASK_TRANSCRIPT_LIMIT * 6 + 65_536,
    )
    .await
    {
        Ok(body) => body,
        Err(error) => return *error,
    };
    let parsed = serde_json::from_value::<AskRequest>(body)
        .ok()
        .filter(|input| {
            !crate::text::js_trim(&input.transcript).is_empty()
                && utf16_len(crate::text::js_trim(&input.transcript))
                    <= meeting_recordings::ASK_TRANSCRIPT_LIMIT
                && !crate::text::js_trim(&input.question).is_empty()
                && utf16_len(crate::text::js_trim(&input.question))
                    <= meeting_recordings::ASK_QUESTION_LIMIT
                && input.history.len() <= meeting_recordings::ASK_HISTORY_LIMIT
                && input.history.iter().all(|message| {
                    (message.role == "user" || message.role == "assistant")
                        && !message.content.is_empty()
                        && utf16_len(&message.content) <= meeting_recordings::ASK_MESSAGE_LIMIT
                })
        });
    let Some(input) = parsed else {
        return response(400, json!({"error":"Invalid meeting question."}));
    };
    let Ok(_permit) = state.asks.try_acquire() else {
        return response(
            409,
            json!({"error":"A meeting question is already running."}),
        );
    };
    let transcript = crate::text::js_trim(&input.transcript).to_owned();
    let question = crate::text::js_trim(&input.question).to_owned();
    match meeting_recordings::ask_with_provider(
        &state.client,
        &configuration,
        &transcript,
        &input.history,
        &question,
        state.worker.completion(&owner).as_ref(),
    )
    .await
    {
        Some(answer) => response(200, json!({"answer":answer})),
        None if configuration.has_nemotron_endpoint() => job_error(
            502,
            "The local meeting model could not answer that question.",
        ),
        None => job_error(
            502,
            "The meeting chat provider could not answer that question.",
        ),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AttachmentsRequest {
    attachments: Vec<AttachmentWire>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AttachmentWire {
    id: String,
    name: String,
    mime_type: String,
    data: String,
}

async fn attachments_add(
    State(state): State<MeetingRecordingRoutes>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    let owner = match state.owner(request.headers()).await {
        Ok(owner) => owner,
        Err(error) => return *error,
    };
    let (parts, body) = request.into_parts();
    let body = match auth::parse_body_with_limit(
        body,
        &parts.headers,
        meeting_jobs::ATTACHMENTS_MAX_BYTES * 2 + 65_536,
    )
    .await
    {
        Ok(body) => body,
        Err(error) => return *error,
    };
    let parsed = serde_json::from_value::<AttachmentsRequest>(body)
        .ok()
        .filter(|input| {
            valid_id(&id)
                && (1..=meeting_jobs::ATTACHMENTS_MAX_COUNT).contains(&input.attachments.len())
                && input.attachments.iter().all(|item| {
                    valid_id(&item.id)
                        && matches!(
                            item.mime_type.as_str(),
                            "image/png" | "image/jpeg" | "image/gif" | "image/webp"
                        )
                        && (1..=500).contains(&utf16_len(&item.name))
                })
        })
        .and_then(|input| {
            input
                .attachments
                .into_iter()
                .map(|item| {
                    meeting_recordings::decode_attachment(&item.data).map(|data| AttachmentInput {
                        id: item.id,
                        name: item.name,
                        mime_type: item.mime_type,
                        data,
                    })
                })
                .collect::<Option<Vec<_>>>()
        });
    let Some(inputs) = parsed else {
        return job_error(400, "Invalid meeting attachment.");
    };
    match state
        .auth
        .worker()
        .run(move |db| Ok(MeetingJobStore(db).add_attachments(&owner, &id, inputs)?))
        .await
    {
        Ok(Some(attachments)) => response(200, json!(attachments)),
        Ok(None) => job_error(409, "This meeting cannot accept those attachments."),
        Err(_) => internal_error(),
    }
}

async fn attachments_remove(
    State(state): State<MeetingRecordingRoutes>,
    Path((id, attachment_id)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let owner = match state.owner(&headers).await {
        Ok(owner) => owner,
        Err(error) => return *error,
    };
    if !valid_id(&id) || !valid_id(&attachment_id) {
        return job_error(409, "This attachment cannot be removed.");
    }
    match state
        .auth
        .worker()
        .run(move |db| Ok(MeetingJobStore(db).remove_attachment(&owner, &id, &attachment_id)?))
        .await
    {
        Ok(true) => response(200, json!({"ok":true})),
        Ok(false) => job_error(409, "This attachment cannot be removed."),
        Err(_) => internal_error(),
    }
}

async fn attachment_read(
    State(state): State<MeetingRecordingRoutes>,
    Path((id, attachment_id)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let owner = match state.owner(&headers).await {
        Ok(owner) => owner,
        Err(error) => return *error,
    };
    let found = if valid_id(&id) && valid_id(&attachment_id) {
        match state
            .auth
            .worker()
            .run(move |db| Ok(MeetingJobStore(db).attachment(&owner, &id, &attachment_id)?))
            .await
        {
            Ok(found) => found,
            Err(_) => return internal_error(),
        }
    } else {
        None
    };
    let Some((mime_type, data)) = found else {
        return job_error(404, "Meeting attachment not found.");
    };
    let mut result = Response::new(axum::body::Body::from(data));
    if let Ok(value) = HeaderValue::from_str(&mime_type) {
        result.headers_mut().insert(CONTENT_TYPE, value);
    }
    result.headers_mut().insert(
        CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=31536000, immutable"),
    );
    result
}

fn job_error(status: u16, message: &str) -> Response {
    response(status, json!({"error":message}))
}

fn valid_id(id: &str) -> bool {
    use uuid::{Uuid, Variant};
    id.len() == 36
        && Uuid::parse_str(id).is_ok_and(|id| {
            id.is_nil()
                || id == Uuid::max()
                || (id.get_variant() == Variant::RFC4122 && (1..=8).contains(&id.get_version_num()))
        })
}

fn valid_recording(input: &CreateRecording) -> bool {
    static MIME: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"(?i-u)^audio/(webm|ogg|mp4|wav|aac|mpeg)(;codecs=[a-z0-9., -]+)?$")
            .unwrap()
    });
    static UTC: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(\.[0-9]+)?Z$")
            .unwrap()
    });
    valid_id(&input.id)
        && (1..=meeting_jobs::MAX_BYTES).contains(&input.total_bytes)
        && input.mime_type.len() <= 100
        && MIME.is_match(&input.mime_type)
        && UTC.is_match(&input.started_at)
        && chrono::DateTime::parse_from_rfc3339(&input.started_at).is_ok_and(|date| {
            use chrono::Timelike;
            date.nanosecond() < 1_000_000_000
        })
}

async fn latest(State(state): State<MeetingRecordingRoutes>, headers: HeaderMap) -> Response {
    let owner = match state.owner(&headers).await {
        Ok(owner) => owner,
        Err(error) => return *error,
    };
    match state
        .auth
        .worker()
        .run(move |db| Ok(MeetingJobStore(db).latest(&owner)?))
        .await
    {
        Ok(job) => response(200, json!(job)),
        Err(_) => internal_error(),
    }
}

async fn create(State(state): State<MeetingRecordingRoutes>, request: Request) -> Response {
    let owner = match state.owner(request.headers()).await {
        Ok(owner) => owner,
        Err(error) => return *error,
    };
    let (parts, body) = request.into_parts();
    let body = match auth::parse_body_with_limit(body, &parts.headers, 4096).await {
        Ok(body) => body,
        Err(error) => return *error,
    };
    let Ok(input) = serde_json::from_value::<CreateRecording>(body) else {
        return job_error(400, "Invalid recording.");
    };
    if !valid_recording(&input) {
        return job_error(400, "Invalid recording.");
    }
    if let Err(error) = state.ensure_configured(&owner).await {
        return *error;
    }
    state
        .job_change(
            move |db| Ok(MeetingJobStore(db).create(&owner, input)?),
            "A recording is already pending.",
            false,
        )
        .await
}

#[derive(Deserialize)]
struct AudioChunk {
    offset: u32,
    audio: String,
}

async fn append(
    State(state): State<MeetingRecordingRoutes>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    let owner = match state.owner(request.headers()).await {
        Ok(owner) => owner,
        Err(error) => return *error,
    };
    let (parts, body) = request.into_parts();
    let body = match auth::parse_body_with_limit(body, &parts.headers, 710_000).await {
        Ok(body) => body,
        Err(error) => return *error,
    };
    let chunk = serde_json::from_value::<AudioChunk>(body)
        .ok()
        .and_then(|chunk| {
            (valid_id(&id) && chunk.offset <= meeting_jobs::MAX_BYTES)
                .then(|| meeting_recordings::decode_chunk(&chunk.audio))
                .flatten()
                .map(|audio| (chunk.offset, audio))
        });
    let Some((offset, bytes)) = chunk else {
        return job_error(400, "Invalid audio chunk.");
    };
    state
        .job_change(
            move |db| Ok(MeetingJobStore(db).append(&owner, &id, offset, &bytes)?),
            "The recording cannot accept audio at this offset.",
            false,
        )
        .await
}

async fn submit(
    State(state): State<MeetingRecordingRoutes>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    submit_or_retry(state, id, request, false).await
}

async fn retry(
    State(state): State<MeetingRecordingRoutes>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    submit_or_retry(state, id, request, true).await
}

async fn submit_or_retry(
    state: MeetingRecordingRoutes,
    id: String,
    request: Request,
    retry: bool,
) -> Response {
    let owner = match state.owner(request.headers()).await {
        Ok(owner) => owner,
        Err(error) => return *error,
    };
    let (parts, body) = request.into_parts();
    let body = match auth::parse_body_with_limit(
        body,
        &parts.headers,
        meeting_jobs::LIVE_DRAFT_LIMIT * 6 + 4096,
    )
    .await
    {
        Ok(body) => body,
        Err(error) => return *error,
    };
    if let Err(error) = state.ensure_configured(&owner).await {
        return *error;
    }
    let review = if retry
        || (body.is_null() && !parts.headers.contains_key(axum::http::header::CONTENT_TYPE))
    {
        None
    } else {
        match serde_json::from_value::<TranscriptReview>(body) {
            Ok(review)
                if review.transcript.encode_utf16().count() <= meeting_jobs::LIVE_DRAFT_LIMIT =>
            {
                Some(review)
            }
            _ => return job_error(400, "Invalid meeting transcript draft."),
        }
    };
    let secrets = state.secrets.clone();
    state
        .job_change(
            move |db| {
                let keep_audio = if !retry && review.as_ref().is_some_and(|review| review.complete)
                {
                    MeetingConfiguration::load(db, &secrets, &owner)?.collects_voices()
                } else {
                    false
                };
                Ok(MeetingJobStore(db).submit(&owner, &id, retry, review, keep_audio)?)
            },
            "The recording upload is incomplete or missing.",
            true,
        )
        .await
}

#[derive(Deserialize)]
struct SaveTranscript {
    transcript: String,
}

async fn save(
    State(state): State<MeetingRecordingRoutes>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    let owner = match state.owner(request.headers()).await {
        Ok(owner) => owner,
        Err(error) => return *error,
    };
    let (parts, body) = request.into_parts();
    let body = match auth::parse_body_with_limit(
        body,
        &parts.headers,
        meeting_jobs::TRANSCRIPT_LIMIT * 6 + 4096,
    )
    .await
    {
        Ok(body) => body,
        Err(error) => return *error,
    };
    if let Err(error) = state.ensure_configured(&owner).await {
        return *error;
    }
    let transcript = match serde_json::from_value::<SaveTranscript>(body) {
        Ok(body) if body.transcript.encode_utf16().count() <= meeting_jobs::TRANSCRIPT_LIMIT => {
            body.transcript
        }
        _ => return job_error(400, "Invalid meeting transcript."),
    };
    state
        .job_change(
            move |db| Ok(MeetingJobStore(db).save(&owner, &id, &transcript)?),
            "The recording is not ready for review.",
            true,
        )
        .await
}

async fn discard(
    State(state): State<MeetingRecordingRoutes>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let owner = match state.owner(&headers).await {
        Ok(owner) => owner,
        Err(error) => return *error,
    };
    match state
        .auth
        .worker()
        .run(move |db| Ok(MeetingJobStore(db).discard(&owner, &id)?))
        .await
    {
        Ok(true) => response(200, json!({"ok":true})),
        Ok(false) => job_error(409, "This recording cannot be discarded."),
        Err(_) => internal_error(),
    }
}
