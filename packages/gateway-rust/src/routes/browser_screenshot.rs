//! Native `GET /api/browser/screenshot` (server.ts registerBrowserAssetRoutes).
//! Streams an image that lies inside the caller's own chat project. Unlike Node, authentication is
//! always required and a `sessionId` is mandatory: there is no unauthenticated gateway-cwd fallback.
use super::auth::{self, AuthState};
use crate::services::{projects::ProjectService, sessions::SessionService};
use axum::{
    Router,
    body::Body,
    extract::{RawQuery, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use rusqlite::OptionalExtension;
use serde_json::json;
use std::path::{Component, Path as FsPath, PathBuf};

const MAX_IMAGE_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Clone)]
pub struct BrowserScreenshotRoutes {
    pub auth: AuthState,
}

fn query_value(raw: &str, key: &str) -> Option<String> {
    url::form_urlencoded::parse(raw.as_bytes())
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.into_owned())
}

impl BrowserScreenshotRoutes {
    pub fn router(self) -> Router {
        Router::new()
            .route("/api/browser/screenshot", get(screenshot))
            .with_state(self)
    }
}

fn err(status: u16, code: &str, message: &str) -> Response {
    auth::response(status, json!({"error": code, "message": message}))
}

fn normalize(path: &FsPath) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

/// The working directory of the thread behind a chat key, when the key is a
/// thread id or the thread belongs to the session. Outer `None` means no
/// matching thread exists for this user.
fn thread_root(
    db: &rusqlite::Connection,
    key: &str,
    user_id: &str,
) -> rusqlite::Result<Option<Option<String>>> {
    let found: Option<Option<String>> = db
        .query_row(
            "SELECT working_directory FROM agent_threads \
             WHERE user_id=?2 AND (id=?1 OR session_id=?1) \
             ORDER BY CASE WHEN id=?1 THEN 0 ELSE 1 END LIMIT 1",
            rusqlite::params![key, user_id],
            |row| row.get::<_, Option<String>>(0),
        )
        .optional()?;
    Ok(found.map(|dir| dir.filter(|p| !p.is_empty())))
}

/// Resolve the project root that owns a chat's images. Mirrors the TS route:
/// session `projectPath`, then the session's project root, then the thread's
/// working directory. Thread chats pass the thread id as `sessionId` (TS
/// ControlAccess accepts thread ids), so they must resolve here too instead
/// of 404ing every image in the chat.
fn resolve_image_root(
    db: &rusqlite::Connection,
    session_id: &str,
    user_id: &str,
) -> rusqlite::Result<Option<Option<String>>> {
    if let Some(session) = SessionService::new(db).get(session_id, Some(user_id))? {
        if let Some(p) = session.project_path.filter(|p| !p.is_empty()) {
            return Ok(Some(Some(p)));
        }
        if let Some(pid) = &session.project_id {
            let root = ProjectService::new(db)
                .list(None, Some(user_id), None)?
                .into_iter()
                .find(|p| p.id == *pid)
                .and_then(|p| p.root_path)
                .filter(|p| !p.is_empty());
            if root.is_some() {
                return Ok(Some(root));
            }
        }
        return Ok(Some(thread_root(db, session_id, user_id)?.flatten()));
    }
    thread_root(db, session_id, user_id)
}

fn image_type(path: &FsPath) -> Option<&'static str> {
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        "gif" => Some("image/gif"),
        _ => None,
    }
}

async fn screenshot(
    State(s): State<BrowserScreenshotRoutes>,
    RawQuery(raw): RawQuery,
    headers: HeaderMap,
) -> Response {
    let user = match auth::require_user(&s.auth, &headers).await {
        Ok(u) => u,
        Err(e) => return *e,
    };
    let raw = raw.unwrap_or_default();
    let Some(path) = query_value(&raw, "path").filter(|p| !p.trim().is_empty()) else {
        return err(400, "MISSING_PATH", "path is required");
    };
    let Some(session_id) = query_value(&raw, "sessionId").filter(|v| !v.is_empty()) else {
        return err(400, "MISSING_SESSION", "sessionId is required");
    };
    if path.contains('\0') {
        return err(400, "MISSING_PATH", "path is invalid");
    }
    let uid = user.id.clone();
    let sid = session_id.clone();
    let lookup = s
        .auth
        .with_database(move |db| Ok(resolve_image_root(db, &sid, &uid)?))
        .await;
    let root = match lookup {
        Ok(None) => return err(404, "NOT_FOUND", "Chat not found"),
        Ok(Some(None)) => return err(404, "NO_PROJECT", "Chat has no project"),
        Ok(Some(Some(r))) => r,
        Err(_) => return auth::internal_error(),
    };

    let resolved_root = normalize(FsPath::new(&root));
    let resolved_path = normalize(&resolved_root.join(&path));
    let canonical_root = tokio::fs::canonicalize(&resolved_root)
        .await
        .unwrap_or_else(|_| resolved_root.clone());
    let canonical_path = tokio::fs::canonicalize(&resolved_path)
        .await
        .unwrap_or_else(|_| resolved_path.clone());
    if !resolved_path.starts_with(&resolved_root) || !canonical_path.starts_with(&canonical_root) {
        return err(
            403,
            "PATH_FORBIDDEN",
            "Screenshot path must stay within the chat project",
        );
    }
    // A project symlink must not disguise a different file type as a screenshot.
    let Some(content_type) =
        image_type(&resolved_path).filter(|kind| image_type(&canonical_path) == Some(*kind))
    else {
        return err(
            400,
            "UNSUPPORTED_FILE",
            "Only image screenshots can be served",
        );
    };
    let Ok(meta) = tokio::fs::metadata(&canonical_path).await else {
        return err(404, "NOT_FOUND", "Screenshot file not found");
    };
    if !meta.is_file() {
        return err(404, "NOT_FOUND", "Screenshot file not found");
    }
    if meta.len() > MAX_IMAGE_BYTES {
        return err(413, "FILE_TOO_LARGE", "Screenshot is too large");
    }
    match tokio::fs::read(&canonical_path).await {
        Ok(data) => (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, HeaderValue::from_static(content_type)),
                (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
            ],
            Body::from(data),
        )
            .into_response(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            err(404, "NOT_FOUND", "Screenshot file not found")
        }
        Err(_) => auth::internal_error(),
    }
}

#[cfg(test)]
mod tests {
    use super::resolve_image_root;

    fn test_db() -> rusqlite::Connection {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE sessions(id TEXT,user_id TEXT,project_id TEXT,name TEXT,project_path TEXT,created_at TEXT,last_active_at TEXT,viewed_at TEXT,status TEXT,metadata TEXT,shared_with_project INTEGER);
             CREATE TABLE projects(id TEXT,user_id TEXT,title TEXT,root_path TEXT,node_id TEXT,created_at TEXT,last_active_at TEXT,status TEXT,metadata TEXT,parent_id TEXT,instructions TEXT,description TEXT,color TEXT,kind TEXT);
             CREATE TABLE agent_threads(id TEXT,user_id TEXT,session_id TEXT,working_directory TEXT);",
        )
        .unwrap();
        db.execute("INSERT INTO projects VALUES('proj-1','alice','P','/proj/root','gateway','t','t','active',NULL,NULL,NULL,NULL,NULL,'workspace')", []).unwrap();
        // Session with an explicit project path wins over everything else.
        db.execute("INSERT INTO sessions VALUES('s-path','alice','proj-1','n','/sess/path','t','t',NULL,'active',NULL,0)", []).unwrap();
        // Session linked only to a project resolves through the project root.
        db.execute("INSERT INTO sessions VALUES('s-proj','alice','proj-1','n',NULL,'t','t',NULL,'active',NULL,0)", []).unwrap();
        // Session with neither falls back to its thread's working directory.
        db.execute("INSERT INTO sessions VALUES('s-thread','alice',NULL,'n',NULL,'t','t',NULL,'active',NULL,0)", []).unwrap();
        db.execute("INSERT INTO sessions VALUES('s-bare','alice',NULL,'n',NULL,'t','t',NULL,'active',NULL,0)", []).unwrap();
        db.execute(
            "INSERT INTO agent_threads VALUES('thread-1','alice','s-thread','/thread/work')",
            [],
        )
        .unwrap();
        db.execute(
            "INSERT INTO agent_threads VALUES('thread-bob','bob',NULL,'/bob/work')",
            [],
        )
        .unwrap();
        db
    }

    #[test]
    fn resolves_session_project_thread_and_bare_roots() {
        let db = test_db();
        let root = |key: &str| resolve_image_root(&db, key, "alice").unwrap();
        assert_eq!(root("s-path"), Some(Some("/sess/path".into())));
        assert_eq!(root("s-proj"), Some(Some("/proj/root".into())));
        assert_eq!(root("s-thread"), Some(Some("/thread/work".into())));
        // A thread id passed as the chat key resolves to its working directory.
        assert_eq!(root("thread-1"), Some(Some("/thread/work".into())));
        // Known chat without any root, and unknown keys, keep their old errors.
        assert_eq!(root("s-bare"), Some(None));
        assert_eq!(root("nosuch"), None);
        // Another user's thread is not accessible.
        assert_eq!(root("thread-bob"), None);
    }
}
