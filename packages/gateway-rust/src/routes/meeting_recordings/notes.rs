use super::{MeetingRecordingRoutes, internal_error, job_error, response, valid_id};
use axum::{
    Router,
    extract::{Path, Request, State},
    http::{HeaderMap, HeaderValue, header::CACHE_CONTROL},
    response::Response,
    routing::get,
};
use rusqlite::{OptionalExtension, params};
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
    let reply = match state.auth.worker().run(move |db| {
        let mut query = db.prepare("SELECT id, path, started_at FROM meeting_notes WHERE user_id = ? ORDER BY path DESC, id DESC")?;
        let notes = query.query_map([owner], |row| Ok(json!({
            "id": row.get::<_, String>(0)?,
            "path": row.get::<_, String>(1)?,
            "startedAt": row.get::<_, String>(2)?,
        })))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(notes)
    }).await {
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
    let reply = match state.auth.worker().run(move |db| {
        Ok(db.query_row(
            "SELECT path, started_at, markdown, revision FROM meeting_notes WHERE user_id = ? AND id = ?",
            params![owner, id], |row| Ok(json!({
                "id": id,
                "path": row.get::<_, String>(0)?,
                "startedAt": row.get::<_, String>(1)?,
                "markdown": row.get::<_, String>(2)?,
                "revision": row.get::<_, i64>(3)?,
            })),
        ).optional()?)
    }).await {
        Ok(Some(note)) => response(200, note),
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
    match state.auth.worker().run(move |db| {
        Ok(db.execute("UPDATE meeting_notes SET markdown = ?, revision = revision + 1 WHERE user_id = ? AND id = ? AND revision = ?",
            params![edit.markdown, owner, id, revision])?)
    }).await {
        Ok(0) => job_error(409, "This note changed. Copy your edits before reloading the note."),
        Ok(_) => response(200, json!({"revision": revision + 1})),
        Err(_) => internal_error(),
    }
}
