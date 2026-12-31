use super::{
    MeetingConfiguration, MeetingOwner, MeetingRecordingRoutes, ParsedBody, VoiceLabel,
    internal_error, job_error, response, settings_saved, valid_id,
};
use crate::services::meeting_recordings::ParticipantVoices;
use axum::{
    Router,
    body::Body,
    extract::{Path, State},
    http::header,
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

async fn list(
    State(state): State<MeetingRecordingRoutes>,
    MeetingOwner(owner): MeetingOwner,
) -> Response {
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

async fn collection(
    State(state): State<MeetingRecordingRoutes>,
    MeetingOwner(owner): MeetingOwner,
    ParsedBody(body): ParsedBody<256>,
) -> Response {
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
    MeetingOwner(owner): MeetingOwner,
) -> Response {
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
    MeetingOwner(owner): MeetingOwner,
    ParsedBody(body): ParsedBody<1024>,
) -> Response {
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
    MeetingOwner(owner): MeetingOwner,
) -> Response {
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
