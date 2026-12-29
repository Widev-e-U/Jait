use super::{
    MeetingConfiguration, MeetingRecordingRoutes, VoiceLabel, auth, internal_error, job_error,
    response, settings_saved, valid_id,
};
use crate::services::meeting_recordings::ParticipantVoices;
use axum::{
    Router,
    body::Body,
    extract::{Path, Request, State},
    http::{HeaderMap, header},
    response::Response,
    routing::{get, patch, put},
};
use serde::Deserialize;
use serde_json::json;

pub(super) fn router() -> Router<MeetingRecordingRoutes> {
    Router::new()
        .route("/api/meeting-recordings/speaker-profiles", get(list))
        .route(
            "/api/meeting-recordings/speaker-profiles/collection",
            put(collection),
        )
        .route(
            "/api/meeting-recordings/speaker-profiles/{id}/sample",
            get(sample),
        )
        .route(
            "/api/meeting-recordings/speaker-profiles/{id}",
            patch(rename).delete(remove),
        )
}

async fn list(State(state): State<MeetingRecordingRoutes>, headers: HeaderMap) -> Response {
    let owner = match state.owner(&headers).await {
        Ok(owner) => owner,
        Err(error) => return *error,
    };
    let secrets = state.secrets;
    match state
        .auth
        .worker()
        .run(move |db| {
            ParticipantVoices {
                db,
                secrets: &secrets,
                owner: &owner,
            }
            .list()
        })
        .await
    {
        Ok(profiles) => {
            let mut result = response(200, json!(profiles));
            result
                .headers_mut()
                .insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
            result
        }
        Err(_) => internal_error(),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CollectionUpdate {
    enabled: bool,
}

async fn collection(State(state): State<MeetingRecordingRoutes>, request: Request) -> Response {
    let owner = match state.owner(request.headers()).await {
        Ok(owner) => owner,
        Err(error) => return *error,
    };
    let (parts, body) = request.into_parts();
    let body = match auth::parse_body_with_limit(body, &parts.headers, 256).await {
        Ok(body) => body,
        Err(error) => return *error,
    };
    let Ok(update) = serde_json::from_value::<CollectionUpdate>(body) else {
        return job_error(400, "Invalid voice collection setting.");
    };
    let secrets = state.secrets.clone();
    settings_saved(
        &state,
        owner.clone(),
        state
            .auth
            .worker()
            .run(move |db| {
                MeetingConfiguration::set_voice_collection(db, &secrets, &owner, update.enabled)
            })
            .await,
    )
    .await
}

async fn sample(
    State(state): State<MeetingRecordingRoutes>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let owner = match state.owner(&headers).await {
        Ok(owner) => owner,
        Err(error) => return *error,
    };
    if !valid_id(&id) {
        return job_error(404, "Voice sample not found.");
    }
    let secrets = state.secrets;
    match state
        .auth
        .worker()
        .run(move |db| {
            ParticipantVoices {
                db,
                secrets: &secrets,
                owner: &owner,
            }
            .sample(&id)
        })
        .await
    {
        Ok(Some(wav)) => Response::builder()
            .header(header::CACHE_CONTROL, "no-store")
            .header(header::CONTENT_TYPE, "audio/wav")
            .body(Body::from(wav))
            .expect("WAV response headers are static"),
        Ok(None) => job_error(404, "Voice sample not found."),
        Err(_) => internal_error(),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RenameProfile {
    name: VoiceLabel,
}

async fn rename(
    State(state): State<MeetingRecordingRoutes>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    let owner = match state.owner(request.headers()).await {
        Ok(owner) => owner,
        Err(error) => return *error,
    };
    let (parts, body) = request.into_parts();
    let body = match auth::parse_body_with_limit(body, &parts.headers, 1024).await {
        Ok(body) => body,
        Err(error) => return *error,
    };
    let Ok(rename) = serde_json::from_value::<RenameProfile>(body) else {
        return job_error(400, "Enter a valid speaker name.");
    };
    let name = rename.name.into_inner();
    if name.is_empty() {
        return job_error(400, "Enter a valid speaker name.");
    }
    update(state, owner, id, Some(name)).await
}

async fn remove(
    State(state): State<MeetingRecordingRoutes>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let owner = match state.owner(&headers).await {
        Ok(owner) => owner,
        Err(error) => return *error,
    };
    update(state, owner, id, None).await
}

async fn update(
    state: MeetingRecordingRoutes,
    owner: String,
    id: String,
    name: Option<String>,
) -> Response {
    if !valid_id(&id) {
        return job_error(404, "Voice profile not found.");
    }
    let secrets = state.secrets;
    match state
        .auth
        .worker()
        .run(move |db| {
            ParticipantVoices {
                db,
                secrets: &secrets,
                owner: &owner,
            }
            .update(&id, name)
        })
        .await
    {
        Ok(true) => response(200, json!({"ok":true})),
        Ok(false) => job_error(404, "Voice profile not found."),
        Err(_) => internal_error(),
    }
}
