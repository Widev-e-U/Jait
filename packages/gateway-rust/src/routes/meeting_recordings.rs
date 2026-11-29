//! Owner-only meeting configuration and bounded live service requests.
use super::auth::{self, AuthState, response};
use crate::services::{
    meeting_recordings::{
        self, MeetingConfiguration, PreviewAudio, SettingsUpdate, SettingsValidation,
    },
    user_secrets::UserSecretService,
    users::UserService,
};
use axum::{
    Router,
    extract::{Request, State},
    http::{HeaderMap, Method},
    response::Response,
    routing::{get, post},
};
use serde_json::json;
use std::sync::Arc;
use tokio::sync::Semaphore;

#[derive(Clone)]
pub struct MeetingRecordingRoutes {
    auth: AuthState,
    secrets: UserSecretService,
    client: reqwest::Client,
    checks: Arc<Semaphore>,
    previews: Arc<Semaphore>,
}

impl MeetingRecordingRoutes {
    pub fn new(auth: AuthState, secrets: UserSecretService) -> Result<Self, reqwest::Error> {
        Ok(Self {
            auth,
            secrets,
            client: meeting_recordings::local_client()?,
            checks: Arc::new(Semaphore::new(1)),
            previews: Arc::new(Semaphore::new(1)),
        })
    }

    pub fn router(self) -> Router {
        Router::new()
            .route(
                "/api/meeting-recordings/settings",
                get(settings).put(settings),
            )
            .route("/api/meeting-recordings/test", post(check))
            .route("/api/meeting-recordings/preview", post(preview))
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

    async fn load(&self, owner: String) -> Result<MeetingConfiguration, Box<Response>> {
        let secrets = self.secrets.clone();
        self.auth
            .worker()
            .run(move |db| MeetingConfiguration::load(db, &secrets, &owner))
            .await
            .map_err(|_| Box::new(internal_error()))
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
    let body = match auth::parse_body_with_limit(body, &parts.headers, 8192).await {
        Ok(body) => body,
        Err(error) => return *error,
    };
    if method == Method::GET || method == Method::HEAD {
        return match state.load(owner).await {
            Ok(configuration) => response(200, json!(configuration.setup())),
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
    let secrets = state.secrets;
    match state
        .auth
        .worker()
        .run(move |db| update.save(db, &secrets, &owner))
        .await
    {
        Ok(configuration) => response(200, json!(configuration.setup())),
        Err(_) => internal_error(),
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
    let Some((bytes, mime)) = serde_json::from_value::<PreviewAudio>(body)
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
    match meeting_recordings::preview(&state.client, &configuration, bytes, mime).await {
        Some(segments) => response(200, json!(segments)),
        None => response(
            502,
            json!({"error":"Parakeet could not transcribe this preview."}),
        ),
    }
}
