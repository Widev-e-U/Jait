use super::{MeetingRecordingRoutes, internal_error, job_error, response, valid_id};
use crate::services::meeting_notes::MeetingNotes;
use axum::{
    Router,
    extract::{Path, Request, State},
    http::{HeaderMap, HeaderValue, header::CACHE_CONTROL},
    response::Response,
    routing::get,
};
use serde::Deserialize;
use serde_json::json;

const BODY_LIMIT: usize = 24 * 1024 * 1024;

pub(super) fn router() -> Router<MeetingRecordingRoutes> {
    Router::new()
        .route("/api/meeting-recordings/notes", get(list))
        .route("/api/meeting-recordings/notes/{id}", get(read).put(update))
}

fn no_store(mut reply: Response) -> Response {
    reply
        .headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    reply
}

async fn list(State(state): State<MeetingRecordingRoutes>, headers: HeaderMap) -> Response {
    let owner = match state.owner(&headers).await {
        Ok(owner) => owner,
        Err(error) => return *error,
    };
    let reply = match state
        .auth
        .worker()
        .run(move |db| Ok(MeetingNotes::new(db).list(&owner, -1, 0, "")?))
        .await
    {
        Ok(notes) => response(200, json!(notes)),
        Err(_) => internal_error(),
    };
    no_store(reply)
}

async fn read(
    State(state): State<MeetingRecordingRoutes>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let owner = match state.owner(&headers).await {
        Ok(owner) => owner,
        Err(error) => return *error,
    };
    if !valid_id(&id) {
        return no_store(job_error(404, "Meeting note not found."));
    }
    let reply = match state
        .auth
        .worker()
        .run(move |db| Ok(MeetingNotes::new(db).read(&owner, &id)?))
        .await
    {
        Ok(Some(note)) => response(200, json!(note)),
        Ok(None) => job_error(404, "Meeting note not found."),
        Err(_) => internal_error(),
    };
    no_store(reply)
}

#[derive(Deserialize)]
struct Edit {
    markdown: String,
    revision: f64,
}

async fn update(
    State(state): State<MeetingRecordingRoutes>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    let owner = match state.owner(request.headers()).await {
        Ok(owner) => owner,
        Err(error) => return *error,
    };
    let (parts, body) = request.into_parts();
    let body = match super::auth::parse_body_with_limit(body, &parts.headers, BODY_LIMIT).await {
        Ok(body) => body,
        Err(error) => return *error,
    };
    let Ok(edit) = serde_json::from_value::<Edit>(body) else {
        return job_error(400, "Invalid meeting note.");
    };
    if !valid_id(&id)
        || !(1.0..=f64::from(i32::MAX - 1)).contains(&edit.revision)
        || edit.revision.fract() != 0.0
    {
        return job_error(400, "Invalid meeting note.");
    }
    let revision = edit.revision as i32;
    match state
        .auth
        .worker()
        .run(move |db| Ok(MeetingNotes::new(db).update(&owner, &id, &edit.markdown, revision)?))
        .await
    {
        Ok(None) => job_error(
            409,
            "This note changed. Copy your edits before reloading the note.",
        ),
        Ok(Some(revision)) => response(200, json!({"revision": revision})),
        Err(_) => internal_error(),
    }
}
