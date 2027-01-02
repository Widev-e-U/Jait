//! Port of `packages/gateway/src/routes/project.ts`.
//!
//! A project path belongs to its execution node. Local operations are confined
//! to the gateway project root. Paired terminal surfaces carry their own
//! owner, session and folder grant and never resolve paths on the gateway.

mod paired;

use std::collections::{HashMap, hash_map::Entry};
use std::fs::{File, OpenOptions};
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

use axum::{
    Json,
    extract::{Request, State},
    http::{StatusCode, Uri},
    response::{IntoResponse, Response},
};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::{
    routes::auth::{self, AuthState, response},
    security::project_source_restrictions::ProjectSourceRestrictions,
    services::{
        json_state::{ProjectStateService, SessionStateService},
        projects::ProjectService,
        sessions::SessionService,
    },
    surfaces::registry::{SurfaceRegistry, SurfaceStartInput, SurfaceState},
};

type Res<T> = Result<T, Box<Response>>;

/// `project.ts` error bodies are `{ error: CODE, message: MESSAGE }`.
fn fail(status: u16, code: &str, message: &str) -> Response {
    let code_status = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    (
        code_status,
        Json(json!({ "error": code, "message": message })),
    )
        .into_response()
}

fn db_err(_e: rusqlite::Error) -> Box<Response> {
    Box::new(fail(500, "INTERNAL_ERROR", "Database operation failed"))
}

/// `AuthState::with_database` requires a `std::error::Error` payload, but route
/// closures resolve to responses. Run the closure and map database failures to
/// the same 500 body `db_err` produces.
async fn run<T: Send + 'static>(
    auth: &AuthState,
    operation: impl FnOnce(&rusqlite::Connection) -> Res<T> + Send + 'static,
) -> Res<T> {
    match auth
        .with_database(move |db| {
            Ok::<Res<T>, Box<dyn std::error::Error + Send + Sync>>(operation(db))
        })
        .await
    {
        Ok(inner) => inner,
        Err(_) => Err(Box::new(fail(
            500,
            "INTERNAL_ERROR",
            "Database operation failed",
        ))),
    }
}

fn js_text(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn params(uri: &Uri) -> HashMap<String, String> {
    uri.query()
        .map(|raw| {
            url::form_urlencoded::parse(raw.as_bytes())
                .map(|(k, v)| (k.into_owned(), v.into_owned()))
                .collect()
        })
        .unwrap_or_default()
}

/// Lexically normalises `relative` under `root`, rejecting any escape.
/// True when `path` is the project root itself (after resolving it), which no mutation may target.
fn is_root(root: &Path, path: &Path) -> bool {
    root.canonicalize().is_ok_and(|r| path == r)
}

fn confine(root: &Path, relative: &str) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    let candidate = if Path::new(relative).is_absolute() {
        PathBuf::from(relative)
    } else {
        root.join(relative)
    };
    for component in candidate.components() {
        match component {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    let root = root.canonicalize().ok()?;
    if !out.starts_with(&root) {
        return None;
    }
    // The lexical check does not see symlinks: resolve the deepest existing ancestor and require
    // it to stay inside the real root, so a link inside the project cannot lead out of it.
    let mut existing = out.as_path();
    while existing.symlink_metadata().is_err() {
        existing = existing.parent()?;
    }
    // A dangling link has no canonical form; treat it as an escape rather than write through it.
    existing
        .canonicalize()
        .ok()?
        .starts_with(&root)
        .then_some(out)
}

#[derive(Debug)]
struct SourceReadDenied;

impl std::fmt::Display for SourceReadDenied {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Project source is restricted or could not be verified")
    }
}

impl std::error::Error for SourceReadDenied {}

fn source_read_denied(error: &io::Error) -> bool {
    error
        .get_ref()
        .is_some_and(|inner| inner.is::<SourceReadDenied>())
}

fn source_denied() -> Response {
    fail(403, "SOURCE_RESTRICTED", &SourceReadDenied.to_string())
}

fn with_scoped_project_entry<T>(
    root: &Path,
    target: &Path,
    sources: &ProjectSourceRestrictions,
    operation: impl FnOnce(&crate::security::scoped_file::ScopedFileRoot, &Path) -> io::Result<T>,
) -> io::Result<T> {
    let open = || {
        // Check the requested entry as well as the resolved descriptor.
        sources.check_path(target)?;
        let root = root.canonicalize()?;
        let target = target.canonicalize()?;
        let relative = target.strip_prefix(&root).map_err(io::Error::other)?;
        let scope = if sources.is_empty() {
            crate::security::scoped_file::ScopedFileRoot::open_canonical(&root)?
        } else {
            sources.open_root(&root)?
        };
        operation(&scope, relative)
    };
    open().map_err(|error: io::Error| {
        if sources.is_empty() || error.kind() == io::ErrorKind::NotFound {
            error
        } else {
            io::Error::new(io::ErrorKind::PermissionDenied, SourceReadDenied)
        }
    })
}

fn open_scoped_project_file(
    root: &Path,
    target: &Path,
    sources: &ProjectSourceRestrictions,
) -> io::Result<File> {
    with_scoped_project_entry(root, target, sources, |scope, path| {
        scope.open_regular(path)
    })
}

fn read_project_text(
    root: &Path,
    target: &Path,
    sources: &ProjectSourceRestrictions,
) -> io::Result<String> {
    if sources.is_empty() {
        return std::fs::read_to_string(target);
    }
    let mut content = String::new();
    open_scoped_project_file(root, target, sources)?.read_to_string(&mut content)?;
    Ok(content)
}

#[cfg(any(target_os = "linux", windows))]
fn read_binary_preview(
    root: &Path,
    target: &Path,
    requested_path: &str,
    sources: &ProjectSourceRestrictions,
) -> Response {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use chrono::{DateTime, SecondsFormat, Utc};
    use std::io::Read;

    const LIMIT: u64 = 20 * 1024 * 1024;
    let extension = Path::new(requested_path)
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let mime = match extension.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "svg" => "image/svg+xml",
        "avif" => "image/avif",
        "ico" => "image/x-icon",
        "pdf" => "application/pdf",
        _ => return fail(400, "UNSUPPORTED_IMAGE", "Unsupported preview type"),
    };
    let failed = || fail(400, "READ_FAILED", "Unable to read preview file");
    let too_large = || fail(413, "IMAGE_TOO_LARGE", "Previews are limited to 20 MiB");
    let file = match open_scoped_project_file(root, target, sources) {
        Ok(file) => file,
        Err(error) if source_read_denied(&error) => return source_denied(),
        Err(_) => return failed(),
    };
    let Ok(metadata) = file.metadata() else {
        return failed();
    };
    if metadata.len() > LIMIT {
        return too_large();
    }
    let mut bytes = Vec::new();
    if file.take(LIMIT + 1).read_to_end(&mut bytes).is_err() {
        return failed();
    }
    if bytes.len() as u64 > LIMIT {
        return too_large();
    }
    let Ok(modified) = metadata.modified() else {
        return failed();
    };
    let modified = DateTime::<Utc>::from(modified).to_rfc3339_opts(SecondsFormat::Millis, true);
    let content = format!("data:{mime};base64,{}", STANDARD.encode(&bytes));
    response(
        200,
        json!({ "path": requested_path, "content": content, "size": bytes.len(), "modified": modified }),
    )
}

#[cfg(not(any(target_os = "linux", windows)))]
fn read_binary_preview(
    _root: &Path,
    _target: &Path,
    _requested_path: &str,
    _sources: &ProjectSourceRestrictions,
) -> Response {
    fail(
        501,
        "PREVIEW_UNAVAILABLE",
        "Confined binary previews are unavailable on this platform",
    )
}

#[derive(Clone)]
pub struct ProjectRoutes {
    pub auth: AuthState,
    pub root: std::sync::Arc<PathBuf>,
    filesystem: crate::runtime::blocking::BlockingLane,
    scoped: crate::services::project_search::scoped::ScopedProjectSearch,
    surfaces: crate::surfaces::registry::SurfaceRegistry,
    open_locks: OpenLocks,
    pub(crate) node_hub: paired::HubSlot,
    pub(crate) project_activity: Option<crate::services::projects::ProjectActivitySink>,
}

// Weak entries avoid retaining a mutex for every historical session. The map
// lock is never held across an await; each request holds its session lock for
// the entire open operation, including validation and later lifecycle effects.
type OpenLocks =
    std::sync::Arc<std::sync::Mutex<HashMap<String, std::sync::Weak<tokio::sync::Mutex<()>>>>>;

fn session_open_lock(
    locks: &OpenLocks,
    session_id: &str,
) -> std::sync::Arc<tokio::sync::Mutex<()>> {
    let mut entries = locks.lock().expect("project open locks");
    entries.retain(|_, lock| lock.strong_count() > 0);
    if let Some(lock) = entries.get(session_id).and_then(std::sync::Weak::upgrade) {
        return lock;
    }
    let lock = std::sync::Arc::new(tokio::sync::Mutex::new(()));
    entries.insert(session_id.to_owned(), std::sync::Arc::downgrade(&lock));
    lock
}

type BackupEntries = HashMap<(String, PathBuf), FileBackup>;

struct FileBackup {
    original: Option<String>,
    last_written: FileVersion,
}

struct FileVersion {
    len: u64,
    digest: [u8; 32],
}

impl FileVersion {
    fn new(content: &str) -> Self {
        Self {
            len: content.len() as u64,
            digest: Sha256::digest(content.as_bytes()).into(),
        }
    }

    fn verify(&self, file: File) -> io::Result<()> {
        let mut digest = Sha256::new();
        let len = io::copy(&mut file.take(self.len.saturating_add(1)), &mut digest)?;
        if len != self.len || <[u8; 32]>::from(digest.finalize()) != self.digest {
            return Err(io::Error::other(CheckpointConflict));
        }
        Ok(())
    }
}

#[derive(Debug)]
struct CheckpointConflict;

impl std::fmt::Display for CheckpointConflict {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("The file changed after the last gateway edit")
    }
}

impl std::error::Error for CheckpointConflict {}

fn checkpoint_conflict(error: &io::Error) -> bool {
    error
        .get_ref()
        .is_some_and(|inner| inner.is::<CheckpointConflict>())
}

fn open_project_file(
    root: &Path,
    path: &Path,
    sources: &ProjectSourceRestrictions,
) -> io::Result<File> {
    if !sources.is_empty() {
        return open_scoped_project_file(root, path, sources);
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    options.open(path)
}

fn open_review_file(
    root: &Path,
    path: &Path,
    sources: &ProjectSourceRestrictions,
) -> io::Result<File> {
    let file = open_project_file(root, path, sources)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other(CheckpointConflict));
    }
    Ok(file)
}

/// Local project review checkpoints keyed by owner and resolved path.
#[derive(Clone, Default)]
pub(crate) struct Backups(std::sync::Arc<std::sync::Mutex<BackupEntries>>);

impl Backups {
    pub(crate) fn write<T>(
        &self,
        owner: &str,
        path: &Path,
        content: &str,
        read_original: impl FnOnce() -> io::Result<String>,
        open_current: impl FnOnce() -> io::Result<File>,
        write: impl FnOnce() -> io::Result<T>,
    ) -> io::Result<T> {
        let mut entries = self.0.lock().unwrap();
        match entries.entry((owner.to_owned(), path.to_path_buf())) {
            Entry::Vacant(entry) => {
                let original = match read_original() {
                    Ok(text) => Some(Some(text)),
                    Err(error) if error.kind() == io::ErrorKind::NotFound => Some(None),
                    Err(error) if source_read_denied(&error) => return Err(error),
                    Err(_) => None,
                };
                let result = write()?;
                if let Some(original) = original {
                    entry.insert(FileBackup {
                        original,
                        last_written: FileVersion::new(content),
                    });
                }
                Ok(result)
            }
            Entry::Occupied(mut entry) => {
                let file = match open_current() {
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {
                        return Err(io::Error::other(CheckpointConflict));
                    }
                    result => result?,
                };
                entry.get().last_written.verify(file)?;
                let result = write()?;
                entry.get_mut().last_written = FileVersion::new(content);
                Ok(result)
            }
        }
    }
}

/// Makes the gateway-local filesystem surface kind available on `surfaces`.
/// Registration is atomic, so a factory the caller already supplied wins.
fn register_filesystem_factory(
    surfaces: &SurfaceRegistry,
    lane: crate::runtime::blocking::BlockingLane,
) {
    surfaces.register_if_absent(std::sync::Arc::new(
        crate::surfaces::filesystem::FileSystemSurfaceFactory::new(
            crate::surfaces::filesystem::GuardOptions::default(),
            lane,
        ),
    ));
}

impl ProjectRoutes {
    pub fn new(auth: AuthState) -> Self {
        let filesystem = crate::runtime::blocking::BlockingLane::new(
            std::num::NonZeroU16::new(4).expect("fixed filesystem capacity"),
        );
        let surfaces = SurfaceRegistry::default();
        register_filesystem_factory(&surfaces, filesystem.clone());
        Self {
            scoped: crate::services::project_search::scoped::ScopedProjectSearch::new(
                auth.worker(),
                surfaces.clone(),
                filesystem.clone(),
            ),
            auth,
            surfaces,
            root: std::sync::Arc::new(PathBuf::new()),
            filesystem,
            open_locks: OpenLocks::default(),
            node_hub: paired::HubSlot::new(),
            project_activity: None,
        }
    }

    /// Search surfaces from the registry that owns the running surfaces, so a
    /// `surfaceId` resolves only to a live surface recorded for the caller.
    pub fn with_surfaces(mut self, surfaces: SurfaceRegistry) -> Self {
        register_filesystem_factory(&surfaces, self.filesystem.clone());
        self.surfaces = surfaces;
        self.scoped = crate::services::project_search::scoped::ScopedProjectSearch::new(
            self.auth.worker(),
            self.surfaces.clone(),
            self.filesystem.clone(),
        );
        self
    }

    pub fn router(self) -> axum::Router {
        axum::Router::new()
            .route("/api/project", axum::routing::any(any_handler))
            .route("/api/project/{*rest}", axum::routing::any(any_handler))
            .route_layer(axum::middleware::map_response(
                super::private_read::prevent_storage,
            ))
            .with_state(self)
    }
}

async fn any_handler(State(state): State<ProjectRoutes>, request: Request) -> Response {
    dispatch(State(state), request).await
}

struct Ctx {
    root: Option<PathBuf>,
    local: bool,
    sources: ProjectSourceRestrictions,
}

async fn dispatch(State(state): State<ProjectRoutes>, request: Request) -> Response {
    let headers = request.headers().clone();
    if !state.auth.origin_allowed(&headers) {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "ORIGIN_FORBIDDEN" })),
        )
            .into_response();
    }
    let method = request.method().clone();
    let uri = request.uri().clone();
    let path = uri.path().to_string();
    let query = params(&uri);

    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    let uid = user.id.clone();

    let route = match path.as_str() {
        "/api/project/info" => "info",
        "/api/project/open" => "open",
        "/api/project/list" => "list",
        "/api/project/read" => "read",
        "/api/project/download" => "download",
        "/api/project/write" => "write",
        "/api/project/stat" => "stat",
        "/api/project/undo" => "undo",
        "/api/project/backup" => "backup",
        "/api/project/apply-diff" => "apply-diff",
        "/api/project/undo-all" => "undo-all",
        "/api/project/delete" => "delete",
        "/api/project/rename" => "rename",
        "/api/project/move" => "move",
        "/api/project/create-file" => "create-file",
        "/api/project/create-directory" => "create-directory",
        "/api/project/reveal" => "reveal",
        "/api/project/search" => "search",
        _ => return fail(404, "NOT_FOUND", "Not found"),
    };

    // Body is only consumed by mutating routes.
    let body = match route {
        "write" | "undo" | "apply-diff" | "undo-all" | "delete" | "rename" | "move"
        | "create-file" | "create-directory" | "reveal" | "open" => {
            match auth::parse_body_for_method(&method, request.into_body(), &headers).await {
                Ok(body) => body,
                Err(response) => return *response,
            }
        }
        _ => Value::Null,
    };

    // The web client opens a path in a session. Validate its required fields
    // before project resolution; the legacy projectId form remains supported.
    if route == "open"
        && method == axum::http::Method::POST
        && (body.get("projectId").is_none()
            || body.get("path").is_some()
            || body.get("sessionId").is_some())
    {
        if body
            .get("path")
            .and_then(Value::as_str)
            .is_none_or(str::is_empty)
        {
            return fail(400, "VALIDATION_ERROR", "path is required");
        }
        if body
            .get("sessionId")
            .and_then(Value::as_str)
            .is_none_or(str::is_empty)
        {
            return fail(400, "VALIDATION_ERROR", "sessionId is required");
        }
        let session_id = body["sessionId"].as_str().unwrap().to_owned();
        let project_path = body["path"].as_str().unwrap().to_owned();
        // Do not let a foreign user queue work on an owned session's lock.
        let lookup_id = session_id.clone();
        let owner_id = uid.clone();
        match state
            .auth
            .with_database(move |db| {
                Ok(SessionService::new(db)
                    .get(&lookup_id, Some(&owner_id))?
                    .is_some())
            })
            .await
        {
            Ok(true) => {}
            Ok(false) => return fail(404, "NOT_FOUND", "Session not found"),
            Err(error) => return auth::database_failure(&error),
        }
        let open_lock = session_open_lock(&state.open_locks, &session_id);
        let open_guard = open_lock.lock_owned().await;
        // Ownership may have changed while waiting for the preceding open.
        let lookup_id = session_id.clone();
        let owner_id = uid.clone();
        let owned = state
            .auth
            .with_database(move |db| {
                let Some(session) = SessionService::new(db).get(&lookup_id, Some(&owner_id))?
                else {
                    return Ok((None, open_guard));
                };
                let local = session.allows_local_execution(db, &owner_id)?;
                let paired_node = if local {
                    None
                } else {
                    super::terminal_chat::terminal_session_node(db, &session, &owner_id)?
                };
                Ok((Some((session, local, paired_node)), open_guard))
            })
            .await;
        let ((session, local, paired_node), open_guard) = match owned {
            Ok((Some(target), guard)) => (target, guard),
            Ok((None, _)) => return fail(404, "NOT_FOUND", "Session not found"),
            Err(error) => return auth::database_failure(&error),
        };
        // Reject malformed node identifiers before inspecting a local path.
        // An absent or null node selects the gateway; other types must not
        // silently redirect a remote request to the gateway filesystem.
        let node = match body.get("nodeId") {
            None | Some(Value::Null) => "gateway",
            Some(Value::String(node)) => node.as_str(),
            Some(_) => return fail(400, "VALIDATION_ERROR", "nodeId must be a string"),
        };
        let explicit_panel_open = body.get("openPanel").and_then(Value::as_bool);
        // Requiring the persisted target also prevents a missing or forged
        // nodeId from turning a remote session into a local filesystem grant.
        if !local {
            if paired_node.as_deref() != Some(node)
                || session.project_path.as_deref() != Some(project_path.as_str())
                || body
                    .get("projectId")
                    .is_some_and(|id| id.as_str() != session.project_id.as_deref())
            {
                return paired::changed();
            }
            let folder = match paired::Folder::verify(&state, &uid, &session, node).await {
                Ok(folder) => folder,
                Err(response) => return *response,
            };
            return open_session_path(
                &state,
                &uid,
                &session_id,
                &project_path,
                explicit_panel_open,
                Some(folder),
            )
            .await;
        }
        if !node.is_empty() && node != "gateway" {
            return fail(
                501,
                "NOT_IMPLEMENTED",
                "Only the project's paired device can open a remote folder",
            );
        }
        let stat_path = PathBuf::from(&project_path);
        let _open_guard = match state
            .filesystem
            .run(move || (std::fs::metadata(stat_path), open_guard))
            .await
        {
            Ok((Ok(metadata), guard)) if metadata.is_dir() => guard,
            Ok((Ok(_), _guard)) => {
                return fail(
                    400,
                    "NOT_A_DIRECTORY",
                    "The specified path is not a directory",
                );
            }
            Ok((Err(_), _guard)) => {
                return fail(400, "PATH_NOT_FOUND", "The specified path does not exist");
            }
            Err(_) => return fail(503, "FILESYSTEM_UNAVAILABLE", "Filesystem is unavailable"),
        };
        // The session lock is held until the surface lifecycle has finished.
        return open_session_path(
            &state,
            &uid,
            &session_id,
            &project_path,
            explicit_panel_open,
            None,
        )
        .await;
    }

    // Resolve the project this request operates on (body or query `projectId`).
    let project_id = js_text(body.get("projectId")).or_else(|| query.get("projectId").cloned());
    // An explicit surface names the root for this request, as the web client
    // does after opening a path. Search keeps its own surface check.
    let surface_id = query
        .get("surfaceId")
        .cloned()
        .or_else(|| js_text(body.get("surfaceId")))
        .filter(|id| !id.is_empty());
    // A remote surface is never a source of local filesystem authority.
    if !matches!(route, "info" | "open")
        && let Some(id) = surface_id.as_deref()
        && let Some((surface, _)) = state.surfaces.surface_with_owner(id)
        && surface.kind() == "remote-filesystem"
    {
        return paired::dispatch(&state, &uid, surface, route, method.as_str(), &query).await;
    }
    let surface_search =
        route == "search" && query.get("surfaceId").is_some_and(|id| !id.is_empty());
    let load_sources = match (route, method.as_str()) {
        ("search", "GET") => !surface_search,
        ("list" | "stat" | "read" | "download" | "backup", "GET")
        | ("write" | "undo" | "undo-all", "POST") => true,
        _ => false,
    };
    let resolved = match surface_id.as_deref() {
        Some(id) if !matches!(route, "info" | "search" | "open") => {
            owned_surface_context(&state, &uid, id, load_sources).await
        }
        _ => resolve(&state, &uid, project_id, load_sources).await,
    };
    let ctx = match resolved {
        Ok(ctx) => ctx,
        Err(response) => return *response,
    };

    // A project ID alone cannot authorize remote access. The paired route
    // above requires a running surface for the owner's exact chat.
    // Explicit surface searches have their own owner and node checks; they do
    // not operate on the project root selected above.
    if ctx.root.is_some() && !ctx.local && route != "info" && !surface_search {
        return fail(400, "NODE_OFFLINE", "Remote filesystem is unavailable");
    }

    match (route, method.as_str()) {
        ("info", "GET") => match &ctx.root {
            Some(root) => response(
                200,
                json!({
                    "open": true,
                    "root": root.to_string_lossy(),
                    "projectId": js_text(body.get("projectId")),
                }),
            ),
            None => fail(404, "NO_PROJECT", "No filesystem surface is running"),
        },
        ("open", "POST") => {
            let Some(root) = ctx.root.clone() else {
                return fail(404, "NO_PROJECT", "No project is open");
            };
            // Filesystem metadata can block on slow mounts; keep it off the
            // async runtime and apply the same bounded lane as path-based opens.
            let check_root = root.clone();
            match state.filesystem.run(move || check_root.is_dir()).await {
                Ok(true) => {}
                Ok(false) => return fail(404, "NO_PROJECT", "Project root does not exist"),
                Err(_) => return fail(503, "FILESYSTEM_UNAVAILABLE", "Filesystem is unavailable"),
            }
            let project_id = js_text(body.get("projectId")).unwrap_or_default();
            return run(&state.auth, move |db| {
                let store = ProjectStateService::new(db);
                let mut ui = store
                    .get(&project_id, Some(&["project.ui".to_owned()]))
                    .map_err(db_err)?
                    .remove("project.ui")
                    .and_then(|value| value.as_object().cloned())
                    .unwrap_or_default();
                let mut panel = ui
                    .remove("panel")
                    .and_then(|value| value.as_object().cloned())
                    .unwrap_or_default();
                panel.insert("open".to_string(), Value::Bool(true));
                ui.insert("panel".to_string(), Value::Object(panel));
                let mut entries = Map::new();
                entries.insert("project.ui".to_string(), Value::Object(ui));
                store.set(&project_id, &entries).map_err(db_err)?;
                Ok(response(
                    200,
                    json!({ "ok": true, "root": root.to_string_lossy() }),
                ))
            })
            .await
            .unwrap_or_else(|response| *response);
        }
        ("list", "GET") => {
            let Some(root) = ctx.root.clone() else {
                return fail(404, "NO_PROJECT", "No project is open");
            };
            let relative = query.get("path").cloned().unwrap_or_default();
            let sources = ctx.sources;
            state
                .filesystem
                .run(move || {
                    let Some(target) = confine(&root, &relative) else {
                        return fail(400, "INVALID_PATH", "Path is outside the project root");
                    };
                    let entries = if sources.is_empty() {
                        std::fs::read_dir(&target).map(|read_dir| {
                            read_dir
                                .flatten()
                                .map(|entry| {
                                    let name = entry.file_name().to_string_lossy().into_owned();
                                    let directory =
                                        entry.file_type().is_ok_and(|kind| kind.is_dir());
                                    (name, directory)
                                })
                                .collect()
                        })
                    } else {
                        with_scoped_project_entry(&root, &target, &sources, |scope, path| {
                            scope.list_dir(path)
                        })
                    };
                    let entries = match entries {
                        Ok(entries) => entries,
                        Err(error) if source_read_denied(&error) => return source_denied(),
                        Err(_) => return fail(400, "LIST_FAILED", "Unable to list directory"),
                    };
                    let mut entries: Vec<_> = entries
                        .into_iter()
                        .map(|(mut name, directory)| {
                            if directory {
                                name.push('/');
                            }
                            name
                        })
                        .collect();
                    entries.sort();
                    let path = if relative.is_empty() {
                        root.to_string_lossy().into_owned()
                    } else {
                        relative
                    };
                    response(200, json!({ "path": path, "entries": entries }))
                })
                .await
                .unwrap_or_else(|_| {
                    fail(503, "FILESYSTEM_UNAVAILABLE", "Filesystem is unavailable")
                })
        }
        ("read", "GET") => {
            let Some(root) = ctx.root.clone() else {
                return fail(404, "NO_PROJECT", "No project is open");
            };
            let relative = query.get("path").cloned().unwrap_or_default();
            let preview = query.get("format").is_some_and(|format| format == "image");
            if preview && relative.is_empty() {
                return fail(400, "VALIDATION_ERROR", "path query parameter is required");
            }
            let sources = ctx.sources;
            state
                .filesystem
                .run(move || {
                    let Some(target) = confine(&root, &relative) else {
                        return fail(400, "INVALID_PATH", "Path is outside the project root");
                    };
                    if preview {
                        return read_binary_preview(&root, &target, &relative, &sources);
                    }
                    match read_project_text(&root, &target, &sources) {
                        Ok(content) => {
                            response(200, json!({ "content": content, "path": relative }))
                        }
                        Err(error) if source_read_denied(&error) => source_denied(),
                        Err(_) => fail(404, "NOT_FOUND", "File not found"),
                    }
                })
                .await
                .unwrap_or_else(|_| {
                    fail(503, "FILESYSTEM_UNAVAILABLE", "Filesystem is unavailable")
                })
        }
        ("download", "GET") => {
            const LIMIT: u64 = 50 * 1024 * 1024;
            let relative = query.get("path").cloned().unwrap_or_default();
            if relative.trim().is_empty() {
                return fail(400, "VALIDATION_ERROR", "path is required");
            }
            let Some(root) = ctx.root.clone() else {
                return fail(
                    404,
                    "NO_PROJECT",
                    "Open the file's project in this chat, then retry.",
                );
            };
            let Some(target) = confine(&root, &relative) else {
                return fail(403, "PATH_DENIED", "Path is outside the project root");
            };
            let unavailable = || {
                fail(
                    400,
                    "DOWNLOAD_FAILED",
                    "File unavailable or outside the project's allowed paths.",
                )
            };
            let not_a_file = || fail(400, "NOT_A_FILE", "Path is a directory");
            let too_large = || fail(413, "FILE_TOO_LARGE", "Downloads are limited to 50 MiB.");
            if ctx.sources.is_empty() && target.is_dir() {
                return not_a_file();
            }
            let file = match open_project_file(&root, &target, &ctx.sources) {
                Ok(file) => file,
                Err(error) if source_read_denied(&error) => return source_denied(),
                Err(_) => return unavailable(),
            };
            let Ok(metadata) = file.metadata() else {
                return unavailable();
            };
            if metadata.is_dir() {
                return not_a_file();
            }
            if !metadata.is_file() {
                return unavailable();
            }
            if metadata.len() > LIMIT {
                return too_large();
            }
            let mut bytes = Vec::new();
            if file.take(LIMIT + 1).read_to_end(&mut bytes).is_err() {
                return unavailable();
            }
            if bytes.len() as u64 > LIMIT {
                return too_large();
            }
            let name = relative.replace('\\', "/");
            let name = name
                .rsplit('/')
                .next()
                .filter(|n| !n.is_empty())
                .unwrap_or("download");
            let mut encoded = String::new();
            for byte in name.bytes() {
                if byte.is_ascii_alphanumeric() || b"-_.!~".contains(&byte) {
                    encoded.push(byte as char);
                } else {
                    encoded.push_str(&format!("%{byte:02X}"));
                }
            }
            (
                StatusCode::OK,
                [
                    ("content-type", "application/octet-stream".to_string()),
                    (
                        "content-disposition",
                        format!("attachment; filename=\"download\"; filename*=UTF-8''{encoded}"),
                    ),
                    ("cache-control", "no-store".to_string()),
                    ("x-content-type-options", "nosniff".to_string()),
                ],
                bytes,
            )
                .into_response()
        }
        ("write", "POST") => {
            let Some(root) = ctx.root.clone() else {
                return fail(404, "NO_PROJECT", "No project is open");
            };
            let relative = js_text(body.get("path")).unwrap_or_default();
            let Some(target) = confine(&root, &relative) else {
                return fail(400, "INVALID_PATH", "Path is outside the project root");
            };
            let content = js_text(body.get("content")).unwrap_or_default();
            match state.auth.file_backups.write(
                &uid,
                &target,
                &content,
                || read_project_text(&root, &target, &ctx.sources),
                || open_review_file(&root, &target, &ctx.sources),
                || {
                    if let Some(parent) = target.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    std::fs::write(&target, content.as_bytes())
                },
            ) {
                Ok(()) => response(
                    200,
                    json!({ "ok": true, "path": relative, "bytes": content.len() }),
                ),
                Err(error) if checkpoint_conflict(&error) => {
                    fail(409, "FILE_CHANGED", &error.to_string())
                }
                Err(error) if source_read_denied(&error) => source_denied(),
                Err(_) => fail(500, "WRITE_FAILED", "Failed to write file"),
            }
        }
        ("stat", "GET") => {
            let Some(root) = ctx.root.clone() else {
                return fail(404, "NO_PROJECT", "No project is open");
            };
            let relative = query.get("path").cloned().unwrap_or_default();
            let sources = ctx.sources;
            state
                .filesystem
                .run(move || {
                    let Some(target) = confine(&root, &relative) else {
                        return fail(400, "INVALID_PATH", "Path is outside the project root");
                    };
                    let metadata = if sources.is_empty() {
                        std::fs::metadata(&target)
                    } else {
                        with_scoped_project_entry(&root, &target, &sources, |scope, path| {
                            scope.metadata(path)
                        })
                    };
                    match metadata {
                        Ok(metadata) => response(
                            200,
                            json!({
                                "exists": true,
                                "isDirectory": metadata.is_dir(),
                                "isFile": metadata.is_file(),
                                "size": metadata.len(),
                                "path": relative,
                            }),
                        ),
                        Err(error) if source_read_denied(&error) => source_denied(),
                        Err(_) => fail(404, "STAT_FAILED", "Unable to stat path"),
                    }
                })
                .await
                .unwrap_or_else(|_| {
                    fail(503, "FILESYSTEM_UNAVAILABLE", "Filesystem is unavailable")
                })
        }
        ("delete", "POST") => {
            let Some(root) = ctx.root.clone() else {
                return fail(404, "NO_PROJECT", "No project is open");
            };
            let relative = js_text(body.get("path")).unwrap_or_default();
            let Some(target) = confine(&root, &relative) else {
                return fail(400, "INVALID_PATH", "Path is outside the project root");
            };
            if is_root(&root, &target) {
                return fail(400, "INVALID_PATH", "The project root cannot be changed");
            }
            let result = if target.is_dir() && !target.is_symlink() {
                std::fs::remove_dir_all(&target)
            } else {
                std::fs::remove_file(&target)
            };
            match result {
                Ok(()) => response(200, json!({ "ok": true })),
                Err(_) => fail(500, "DELETE_FAILED", "Failed to delete path"),
            }
        }
        ("rename", "POST") => {
            let Some(root) = ctx.root.clone() else {
                return fail(404, "NO_PROJECT", "No project is open");
            };
            let relative = js_text(body.get("path")).unwrap_or_default();
            let name = js_text(body.get("name")).unwrap_or_default();
            // The new name is one path component: no separators, no `..`, nothing that leaves the parent.
            let mut parts = Path::new(&name).components();
            let single = matches!(
                (parts.next(), parts.next()),
                (Some(Component::Normal(_)), None)
            ) && !name.contains(['/', '\\']);
            let Some(source) = confine(&root, &relative).filter(|p| single && !is_root(&root, p))
            else {
                return fail(400, "INVALID_PATH", "Path is outside the project root");
            };
            let Some(destination) = source.parent().map(|d| d.join(&name)) else {
                return fail(400, "INVALID_PATH", "Invalid source path");
            };
            match std::fs::rename(&source, &destination) {
                Ok(()) => response(200, json!({ "ok": true })),
                Err(_) => fail(500, "RENAME_FAILED", "Failed to rename path"),
            }
        }
        ("move", "POST") => {
            let Some(root) = ctx.root.clone() else {
                return fail(404, "NO_PROJECT", "No project is open");
            };
            let relative = js_text(body.get("path")).unwrap_or_default();
            let directory = js_text(body.get("directory")).unwrap_or_default();
            let (Some(source), Some(destination)) =
                (confine(&root, &relative), confine(&root, &directory))
            else {
                return fail(400, "INVALID_PATH", "Path is outside the project root");
            };
            if is_root(&root, &source) {
                return fail(400, "INVALID_PATH", "The project root cannot be changed");
            }
            let Some(file_name) = source.file_name() else {
                return fail(400, "INVALID_PATH", "Invalid source path");
            };
            match std::fs::rename(&source, destination.join(file_name)) {
                Ok(()) => response(200, json!({ "ok": true })),
                Err(_) => fail(500, "MOVE_FAILED", "Failed to move path"),
            }
        }
        ("create-file", "POST") | ("create-directory", "POST") => {
            let Some(root) = ctx.root.clone() else {
                return fail(404, "NO_PROJECT", "No project is open");
            };
            let relative = js_text(body.get("path")).unwrap_or_default();
            let Some(target) = confine(&root, &relative) else {
                return fail(400, "INVALID_PATH", "Path is outside the project root");
            };
            if target.exists() {
                return fail(400, "CREATE_FAILED", "Path already exists");
            }
            let created = if route == "create-directory" {
                std::fs::create_dir_all(&target)
            } else {
                if let Some(parent) = target.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let content = js_text(body.get("content")).unwrap_or_default();
                std::fs::write(&target, content.as_bytes())
            };
            match created {
                Ok(()) => response(200, json!({ "ok": true, "path": relative })),
                Err(_) => fail(500, "CREATE_FAILED", "Failed to create path"),
            }
        }
        ("search", "GET") => search_response(&state, &ctx, &uid, &query).await,
        ("reveal", "POST") => response(200, json!({ "ok": true, "revealed": false })),
        ("backup", "GET") => {
            let Some(root) = ctx.root.clone() else {
                return fail(404, "NO_PROJECT", "No project is open");
            };
            let relative = query.get("path").cloned().unwrap_or_default();
            if relative.is_empty() {
                return fail(400, "VALIDATION_ERROR", "path query parameter is required");
            }
            let Some(target) = confine(&root, &relative) else {
                return fail(400, "INVALID_PATH", "Path is outside the project root");
            };
            let backup = state
                .auth
                .file_backups
                .0
                .lock()
                .unwrap()
                .get(&(uid.clone(), target.clone()))
                .map(|entry| entry.original.clone());
            let Some(original) = backup else {
                return fail(404, "NO_BACKUP", "No backup found for this file");
            };
            let current = match read_project_text(&root, &target, &ctx.sources) {
                Ok(content) => content,
                Err(error) if source_read_denied(&error) => {
                    return response(
                        403,
                        json!({
                            "error": "SOURCE_RESTRICTED",
                            "message": SourceReadDenied.to_string(),
                            "path": relative,
                            "originalContent": original,
                            "hasBackup": true,
                        }),
                    );
                }
                Err(_) => String::new(),
            };
            response(
                200,
                json!({
                    "path": relative,
                    "originalContent": original,
                    "currentContent": current,
                    "hasBackup": true,
                }),
            )
        }
        ("undo", "POST") => {
            let Some(root) = ctx.root.clone() else {
                return fail(404, "NO_PROJECT", "No project is open");
            };
            let relative = js_text(body.get("path")).unwrap_or_default();
            if relative.is_empty() {
                return fail(400, "VALIDATION_ERROR", "path is required");
            }
            let Some(target) = confine(&root, &relative) else {
                return fail(400, "INVALID_PATH", "Path is outside the project root");
            };
            match restore_backup(&state.auth.file_backups, &uid, &root, &target, &ctx.sources) {
                Ok(true) => response(200, json!({ "ok": true, "path": relative })),
                Ok(false) => fail(404, "NO_BACKUP", "No backup found for this file"),
                Err(error) if checkpoint_conflict(&error) => {
                    fail(409, "FILE_CHANGED", &error.to_string())
                }
                Err(error) if source_read_denied(&error) => source_denied(),
                Err(_) => fail(500, "UNDO_FAILED", "Failed to undo file change"),
            }
        }
        ("undo-all", "POST") => {
            let Some(root) = ctx.root.clone() else {
                return fail(404, "NO_PROJECT", "No project is open");
            };
            let paths: Vec<String> = body
                .get("paths")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default();
            if paths.is_empty() {
                return fail(400, "VALIDATION_ERROR", "paths array is required");
            }
            let results: Vec<Value> = paths
                .iter()
                .map(|p| {
                    match confine(&root, p).map(|target| {
                        restore_backup(&state.auth.file_backups, &uid, &root, &target, &ctx.sources)
                    }) {
                        Some(Ok(restored)) => json!({ "path": p, "restored": restored }),
                        Some(Err(error)) if checkpoint_conflict(&error) => json!({
                            "path": p, "restored": false,
                            "error": "FILE_CHANGED", "message": error.to_string(),
                        }),
                        Some(Err(error)) if source_read_denied(&error) => json!({
                            "path": p, "restored": false,
                            "error": "SOURCE_RESTRICTED", "message": error.to_string(),
                        }),
                        _ => json!({ "path": p, "restored": false }),
                    }
                })
                .collect();
            response(200, json!({ "ok": true, "results": results }))
        }
        ("apply-diff", "POST") => {
            let Some(root) = ctx.root.clone() else {
                return fail(404, "NO_PROJECT", "No project is open");
            };
            let relative = js_text(body.get("path")).unwrap_or_default();
            if relative.is_empty() {
                return fail(400, "VALIDATION_ERROR", "path is required");
            }
            let Some(target) = confine(&root, &relative) else {
                return fail(400, "VALIDATION_ERROR", "Path is outside the project root");
            };
            let mut backups = state.auth.file_backups.0.lock().unwrap();
            if let Some(content) = body.get("content").and_then(Value::as_str) {
                if let Some(parent) = target.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                if std::fs::write(&target, content.as_bytes()).is_err() {
                    return fail(500, "APPLY_FAILED", "Failed to apply diff");
                }
            }
            backups.remove(&(uid, target));
            response(200, json!({ "ok": true, "path": relative }))
        }
        (_, _) => fail(405, "METHOD_NOT_ALLOWED", "Method not allowed"),
    }
}

/// Restores `target` from its backup; Ok(false) when none exists.
fn restore_backup(
    backups: &Backups,
    owner: &str,
    root: &Path,
    target: &Path,
    sources: &ProjectSourceRestrictions,
) -> io::Result<bool> {
    let mut entries = backups.0.lock().unwrap();
    let key = (owner.to_owned(), target.to_path_buf());
    let Some(backup) = entries.get(&key) else {
        return Ok(false);
    };
    match open_review_file(root, target, sources) {
        Ok(file) => backup.last_written.verify(file)?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            if backup.original.is_some() {
                return Err(io::Error::other(CheckpointConflict));
            }
            entries.remove(&key);
            return Ok(true);
        }
        Err(error) => return Err(error),
    }
    match &backup.original {
        Some(content) => std::fs::write(target, content)?,
        None => match std::fs::remove_file(target) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        },
    }
    entries.remove(&key);
    Ok(true)
}

/// Replace the session's filesystem surface and persist its panel preferences.
/// The caller holds the session open lock through validation and publication.
async fn open_session_path(
    state: &ProjectRoutes,
    uid: &str,
    session_id: &str,
    project_path: &str,
    explicit_panel_open: Option<bool>,
    folder: Option<std::sync::Arc<paired::Folder>>,
) -> Response {
    let remote = folder.as_ref().map(|folder| folder.project.clone());
    let node = remote
        .as_ref()
        .map_or("gateway", |target| target.node.as_str());
    let expected = remote.clone();
    let (lookup_id, owner_id) = (session_id.to_owned(), uid.to_owned());
    let context = state
        .auth
        .with_database(move |db| {
            // The folder probe can take several seconds. A chat may have been
            // moved or removed in the meantime, independently of its open lock.
            let Some(session) = SessionService::new(db).get(&lookup_id, Some(&owner_id))? else {
                return Ok(None);
            };
            let valid = match expected {
                Some(target) => target.matches_session(db, &session)?,
                None => session.allows_local_execution(db, &owner_id)?,
            };
            if !valid {
                return Ok(None);
            }
            let project_id = session.project_id;
            let saved_open = match project_id.as_deref() {
                Some(project) => ProjectStateService::new(db)
                    .get(project, Some(&["project.ui".to_owned()]))?
                    .get("project.ui")
                    .and_then(|ui| ui.get("panel"))
                    .and_then(|panel| panel.get("open"))
                    .and_then(Value::as_bool),
                None => None,
            };
            Ok(Some((project_id, saved_open)))
        })
        .await;
    let (project_id, saved_open) = match context {
        Ok(Some(context)) => context,
        Ok(None) => return paired::changed(),
        Err(error) => return auth::database_failure(&error),
    };
    // An explicit request wins, then the saved preference; the default is closed.
    let panel_open = explicit_panel_open.or(saved_open).unwrap_or(false);

    // The session's previous filesystem surfaces stop before the new one starts.
    for surface in state.surfaces.by_session(session_id) {
        if !matches!(surface.kind(), "filesystem" | "remote-filesystem")
            || surface.state() != SurfaceState::Running
        {
            continue;
        }
        let id = surface.id().to_owned();
        if state
            .surfaces
            .stop_surface_instance(&id, surface, Some("replaced".into()))
            .await
            .is_err()
        {
            return fail(
                500,
                "SURFACE_STOP_FAILED",
                "Failed to stop the previous filesystem surface",
            );
        }
    }

    let surface_id = format!("filesystem-{}", crate::db::identifiers::uuidv7());
    let mut input = SurfaceStartInput {
        session_id: session_id.to_owned(),
        project_root: project_path.to_owned(),
        node_id: remote.as_ref().map(|target| target.node.clone()),
        properties: Map::new(),
    };
    input
        .properties
        .insert("panelOpen".into(), Value::Bool(panel_open));
    // The owner scopes every later lookup of this surface to its caller.
    input
        .properties
        .insert("userId".into(), Value::String(uid.to_owned()));
    let started = match folder {
        Some(folder) => folder.start(state, &surface_id, input),
        None => state
            .surfaces
            .start_surface("filesystem", &surface_id, input)
            .await
            .is_ok(),
    };
    if !started {
        return fail(
            500,
            "SURFACE_START_FAILED",
            "Failed to start filesystem surface",
        );
    }

    let panel_state = json!({
        "open": panel_open,
        "remotePath": project_path,
        "surfaceId": surface_id,
        "nodeId": node,
    });
    let (lookup_id, owner_id) = (session_id.to_owned(), uid.to_owned());
    let (update_path, project_for_db) = (project_path.to_owned(), project_id.clone());
    let panel_for_db = panel_state;
    let expected = remote.clone();
    let activity = state.project_activity.clone();
    let persisted = state
        .auth
        .with_database(move |db| {
            if let Some(target) = &expected {
                let Some(live) = SessionService::new(db).get(&lookup_id, Some(&owner_id))? else {
                    return Ok(false);
                };
                if !target.matches_session(db, &live)? {
                    return Ok(false);
                }
            }
            if let Some(project) = project_for_db.as_deref() {
                // The device folder is already bound. Opening files must never
                // rewrite a remote session's project path from request data.
                if expected.is_none() {
                    let patch =
                        Map::from_iter([("projectPath".to_owned(), Value::String(update_path))]);
                    let _ = SessionService::new(db).update(&lookup_id, &patch, Some(&owner_id));
                }
                let _ = ProjectService::new(db).touch_and_publish(project, activity.as_ref());
            }
            SessionStateService::new(db).set(
                &lookup_id,
                &Map::from_iter([("project.panel".to_owned(), panel_for_db.clone())]),
            )?;
            if let Some(project) = project_for_db.as_deref() {
                let store = ProjectStateService::new(db);
                let existing = store
                    .get(project, Some(&["project.ui".to_owned()]))?
                    .remove("project.ui");
                // Tabs, layout, terminal and preview survive an open; only the panel changes.
                let kept = |key: &str| {
                    existing
                        .as_ref()
                        .and_then(|ui| ui.get(key))
                        .cloned()
                        .unwrap_or(Value::Null)
                };
                let ui = json!({
                    "panel": panel_for_db,
                    "tabs": kept("tabs"),
                    "layout": kept("layout"),
                    "terminal": kept("terminal"),
                    "preview": kept("preview"),
                });
                store.set(project, &Map::from_iter([("project.ui".to_owned(), ui)]))?;
            }
            Ok(true)
        })
        .await;
    if !matches!(persisted, Ok(true)) {
        let _ = state
            .surfaces
            .stop_surface(&surface_id, Some("project open failed".into()))
            .await;
        return match persisted {
            Err(error) => auth::database_failure(&error),
            Ok(_) => paired::changed(),
        };
    }
    response(
        200,
        json!({
            "surfaceId": surface_id,
            "projectRoot": project_path,
            "nodeId": node,
            "readOnly": remote.is_some(),
            "projectId": project_id,
            "panelOpen": panel_open,
        }),
    )
}

/// Root of a running, gateway-local filesystem surface that `uid` owns and whose
/// session `uid` still owns. Every other surface reads as missing, so foreign
/// surfaces cannot be probed by ID.
async fn owned_surface_context(
    state: &ProjectRoutes,
    uid: &str,
    surface_id: &str,
    load_sources: bool,
) -> Res<Ctx> {
    let missing = || Box::new(fail(404, "NO_PROJECT", "No filesystem surface is running"));
    let Some((surface, owner)) = state.surfaces.surface_with_owner(surface_id) else {
        return Err(missing());
    };
    if owner.as_deref() != Some(uid)
        || surface.kind() != "filesystem"
        || surface.state() != SurfaceState::Running
    {
        return Err(missing());
    }
    let Some(session_id) = surface.session_id() else {
        return Err(missing());
    };
    let owner_id = uid.to_owned();
    let sources = match state
        .auth
        .with_database(move |db| {
            let Some(session) = SessionService::new(db).get(&session_id, Some(&owner_id))? else {
                return Ok(None);
            };
            if !session.allows_local_execution(db, &owner_id)? {
                return Ok(None);
            }
            let sources = if load_sources {
                ProjectSourceRestrictions::load(db, &owner_id)?
            } else {
                ProjectSourceRestrictions::default()
            };
            Ok(Some(sources))
        })
        .await
    {
        Ok(Some(sources)) => sources,
        Ok(None) => return Err(missing()),
        Err(error) => return Err(Box::new(auth::database_failure(&error))),
    };
    if surface.state() != SurfaceState::Running {
        return Err(missing());
    }
    let root = surface
        .snapshot()
        .ok()
        .and_then(|snapshot| {
            snapshot
                .metadata
                .get("projectRoot")
                .and_then(Value::as_str)
                .map(PathBuf::from)
        })
        .ok_or_else(missing)?;
    Ok(Ctx {
        root: Some(root),
        local: true,
        sources,
    })
}

/// Resolves the project for this request and its effective root.
async fn resolve(
    state: &ProjectRoutes,
    uid: &str,
    project_id: Option<String>,
    load_sources: bool,
) -> Res<Ctx> {
    let uid = uid.to_string();
    run(&state.auth, move |db| {
        let service = ProjectService::new(db);
        let record = match project_id.as_deref() {
            Some(id) => service.get(id, Some(&uid)).map_err(db_err)?,
            None => service
                .list(Some("active"), Some(&uid), None)
                .map_err(db_err)?
                .into_iter()
                .next(),
        };
        let Some(record) = record else {
            return Ok(Ctx {
                root: None,
                local: false,
                sources: ProjectSourceRestrictions::default(),
            });
        };
        let effective = service
            .effective_root_for_record(Some(&record), Some(&uid))
            .map_err(db_err)?;
        // An inherited root belongs to the ancestor's execution node. Never
        // reinterpret a remote path as a gateway-local path.
        let mut current = record.clone();
        let mut seen = std::collections::HashSet::new();
        let mut local = false;
        for _ in 0..64 {
            if !seen.insert(current.id.clone())
                || current.node_id.as_deref().is_some_and(|id| id != "gateway")
            {
                break;
            }
            if current
                .root_path
                .as_deref()
                .is_some_and(|p| !crate::text::js_trim(p).is_empty())
            {
                local = true;
                break;
            }
            let Some(parent) = current.parent_id.as_deref() else {
                break;
            };
            let Some(next) = service.get(parent, Some(&uid)).map_err(db_err)? else {
                break;
            };
            current = next;
        }
        let sources = if local && load_sources {
            ProjectSourceRestrictions::load(db, &uid).map_err(db_err)?
        } else {
            ProjectSourceRestrictions::default()
        };
        Ok(Ctx {
            root: effective.map(PathBuf::from),
            local,
            sources,
        })
    })
    .await
}

fn search_options(
    query: &HashMap<String, String>,
) -> Result<crate::services::project_search::SearchOptions, &'static str> {
    use crate::services::project_search::{SearchMode, SearchOptions};
    let text = query
        .get("query")
        .filter(|s| !crate::text::js_trim(s).is_empty())
        .ok_or("query is required")?;
    if text.len() > 4096 {
        return Err("query exceeds byte budget");
    }
    let mode = match query.get("mode").map(String::as_str).unwrap_or("files") {
        "files" => SearchMode::Files,
        "content" => SearchMode::Content,
        _ => return Err("mode must be files or content"),
    };
    let limit = match query
        .get("limit")
        .map(|v| crate::text::js_trim(v))
        .filter(|v| !v.is_empty())
    {
        None => 50,
        Some(value) => {
            let n = value
                .parse::<f64>()
                .map_err(|_| "limit must be a positive integer")?;
            if !n.is_finite() || n < 1.0 || n.fract() != 0.0 {
                return Err("limit must be a positive integer");
            }
            n.min(200.0) as usize
        }
    };
    Ok(SearchOptions {
        query: text.clone(),
        mode,
        limit: Some(limit),
        include: None,
        is_regexp: false,
        include_ignored_files: query
            .get("includeIgnoredFiles")
            .is_some_and(|v| v == "true"),
    })
}

async fn search_response(
    state: &ProjectRoutes,
    ctx: &Ctx,
    uid: &str,
    query: &HashMap<String, String>,
) -> Response {
    use crate::services::project_search::{self, Budgets, Cancellation, ProjectRoot};
    let options = match search_options(query) {
        Ok(options) => options,
        Err(message) => return fail(400, "VALIDATION_ERROR", message),
    };
    if let Some(surface_id) = query.get("surfaceId").filter(|id| !id.is_empty()) {
        return surface_search(state, uid, surface_id, options).await;
    }
    let Some(root) = ctx.root.clone() else {
        return fail(404, "NO_PROJECT", "No project is open");
    };
    if !ctx.local {
        return fail(
            501,
            "NOT_SUPPORTED",
            "Project search is unavailable for this execution node",
        );
    }
    struct CancelOnDrop(Cancellation);
    impl Drop for CancelOnDrop {
        fn drop(&mut self) {
            self.0.cancel();
        }
    }
    let cancel = Cancellation::default();
    let _cancel_on_drop = CancelOnDrop(cancel.clone());
    let sources = ctx.sources.clone();
    let work = state
        .filesystem
        .run(move || {
            let root = ProjectRoot::open(&root)?.with_source_restrictions(sources)?;
            project_search::search_project_auto(&root, &options, &Budgets::default(), &cancel)
        })
        .await;
    search_reply(work)
}

/// Gateway-local surfaces only: the binding re-checks owner, session, running
/// state and root at open and after the walk. Surfaces on other nodes need a
/// node transport host that production does not construct yet.
async fn surface_search(
    state: &ProjectRoutes,
    uid: &str,
    surface_id: &str,
    options: crate::services::project_search::SearchOptions,
) -> Response {
    use crate::services::project_search::{Budgets, Cancellation, Error, scoped::SearchTarget};
    let binding = match state
        .scoped
        .bind(uid, SearchTarget::Surface(surface_id.to_string()))
        .await
    {
        Ok(binding) => binding,
        Err(Error::Unsupported) => {
            return fail(501, "NOT_SUPPORTED", "Surface search is unavailable");
        }
        Err(_) => return fail(404, "NO_PROJECT", "No filesystem surface is running"),
    };
    if !binding.is_local() {
        return fail(
            501,
            "NOT_SUPPORTED",
            "Project search is unavailable for this execution node",
        );
    }
    struct CancelOnDrop(Cancellation);
    impl Drop for CancelOnDrop {
        fn drop(&mut self) {
            self.0.cancel();
        }
    }
    let cancel = Cancellation::default();
    let _cancel_on_drop = CancelOnDrop(cancel.clone());
    let work = state
        .scoped
        .search_local(&binding, options, Budgets::default(), cancel)
        .await;
    search_reply(Ok(work))
}

fn search_reply(
    work: std::io::Result<
        crate::services::project_search::Result<crate::services::project_search::SearchResult>,
    >,
) -> Response {
    use crate::services::project_search::{Error, SearchResult};
    match work {
        Ok(Ok(SearchResult::Files {
            query,
            files,
            limited,
        })) => response(
            200,
            json!({
                "query": query, "mode": "files", "limited": limited,
                "files": files.into_iter().map(|f| json!({"path": f.relative_path, "name": f.name})).collect::<Vec<_>>()
            }),
        ),
        Ok(Ok(SearchResult::Content {
            query,
            matches,
            limited,
        })) => response(
            200,
            json!({
                "query": query, "mode": "content", "limited": limited,
                "matches": matches.into_iter().map(|m| json!({"file": m.relative_path, "line": m.line, "content": m.content})).collect::<Vec<_>>()
            }),
        ),
        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
            fail(503, "SEARCH_BUSY", "Project search capacity is full")
        }
        Ok(Err(Error::Input(_))) => fail(
            400,
            "VALIDATION_ERROR",
            "Invalid project search input or root",
        ),
        Ok(Err(Error::TimedOut)) => fail(504, "SEARCH_TIMEOUT", "Project search deadline exceeded"),
        Ok(Err(Error::Cancelled)) => fail(409, "SEARCH_CANCELLED", "Project search cancelled"),
        Ok(Err(Error::Unsupported)) => fail(
            501,
            "NOT_SUPPORTED",
            "Project search is unavailable on this platform",
        ),
        _ => fail(500, "SEARCH_FAILED", "Project search failed"),
    }
}

#[cfg(test)]
mod search_tests {
    use super::*;
    use crate::{
        security::http_auth::{self, AuthUser},
        services::projects::CreateProject,
    };
    use axum::body::{Body, to_bytes};

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../.jait/artifacts/gateway-rust/parallel-implementation/project-route-fixtures")
                .join(crate::db::identifiers::uuidv7().to_string());
            std::fs::create_dir_all(&path).unwrap();
            Self(path.canonicalize().unwrap())
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn setup(root: &Path) -> (ProjectRoutes, String, String, String) {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        crate::db::migrate_database(&db).unwrap();
        db.execute_batch("INSERT INTO users(id,username,password_hash,created_at,updated_at) VALUES ('owner','owner','unused','now','now'),('other','other','unused','now','now');").unwrap();
        let projects = ProjectService::new(&db);
        let own = projects
            .create(CreateProject {
                user_id: Some("owner".into()),
                root_path: Some(root.to_string_lossy().into()),
                ..Default::default()
            })
            .unwrap();
        let foreign = projects
            .create(CreateProject {
                user_id: Some("other".into()),
                root_path: Some(root.to_string_lossy().into()),
                ..Default::default()
            })
            .unwrap();
        let remote = projects
            .create(CreateProject {
                user_id: Some("owner".into()),
                root_path: Some(root.to_string_lossy().into()),
                node_id: Some("remote-node".into()),
                ..Default::default()
            })
            .unwrap();
        let child = projects
            .create(CreateProject {
                user_id: Some("owner".into()),
                parent_id: Some(remote.id),
                ..Default::default()
            })
            .unwrap();
        let state =
            ProjectRoutes::new(AuthState::new(db, "project-search-fixture-secret".into()).unwrap());
        (state, own.id, foreign.id, child.id)
    }
    async fn request(state: &ProjectRoutes, project: &str, query: &str) -> (StatusCode, Value) {
        let token = http_auth::sign_auth_token(
            &AuthUser {
                id: "owner".into(),
                username: "owner".into(),
            },
            "project-search-fixture-secret",
        )
        .unwrap();
        let request = Request::builder()
            .uri(format!("/api/project/search?projectId={project}&{query}"))
            .header("authorization", format!("Bearer {token}"))
            .body(Body::empty())
            .unwrap();
        let response = dispatch(State(state.clone()), request).await;
        let status = response.status();
        let body = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
        (status, serde_json::from_slice(&body).unwrap())
    }
    #[test]
    fn search_query_validation_and_route_defaults() {
        let parse = |pairs: &[(&str, &str)]| {
            search_options(
                &pairs
                    .iter()
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .collect(),
            )
        };
        assert!(parse(&[("q", "old")]).is_err());
        assert!(parse(&[("query", "x"), ("mode", "invalid")]).is_err());
        for limit in ["0", "-1", "1.2", "NaN", "inf"] {
            assert!(parse(&[("query", "x"), ("limit", limit)]).is_err());
        }
        assert_eq!(parse(&[("query", "x")]).unwrap().limit, Some(50));
        assert_eq!(
            parse(&[("query", "x"), ("limit", "1e3")]).unwrap().limit,
            Some(200)
        );
    }
    #[tokio::test]
    async fn authenticated_search_uses_relative_wire_paths() {
        let fixture = Fixture::new();
        std::fs::create_dir(fixture.0.join("src")).unwrap();
        std::fs::write(fixture.0.join("src/needle.rs"), "pub fn needle() {}\n").unwrap();
        std::fs::write(fixture.0.join("src/needle.unknown"), "needle\n").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("/etc", fixture.0.join("escape")).unwrap();
        let (state, own, _, _) = setup(&fixture.0);
        let (status, files) = request(&state, &own, "query=needle&mode=files").await;
        assert_eq!(status, StatusCode::OK, "{files}");
        assert_eq!(files["mode"], "files");
        assert_eq!(files["files"][0]["path"], "src/needle.rs");
        assert!(files["files"][0].get("score").is_none());
        let (status, content) = request(&state, &own, "query=needle&mode=content").await;
        assert_eq!(status, StatusCode::OK, "{content}");
        assert!(
            content["matches"]
                .as_array()
                .unwrap()
                .iter()
                .any(|m| m["file"] == "src/needle.rs" && m["line"] == 1)
        );
        assert!(!content.to_string().contains(fixture.0.to_str().unwrap()));
        state.auth.shutdown().await.unwrap();
    }
    #[tokio::test]
    async fn search_rejects_foreign_projects_remote_inherited_roots_and_unbound_surfaces() {
        let fixture = Fixture::new();
        let (state, own, foreign, remote_child) = setup(&fixture.0);
        assert_eq!(
            request(&state, &foreign, "query=x").await.0,
            StatusCode::NOT_FOUND
        );
        // An inherited root on another node refuses locally as NODE_OFFLINE, before search runs.
        let (status, body) = request(&state, &remote_child, "query=x").await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["error"], "NODE_OFFLINE", "{body}");
        assert_eq!(
            request(&state, &own, "query=x&surfaceId=arbitrary").await.0,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            request(&state, &own, "query=x&limit=-1").await.0,
            StatusCode::BAD_REQUEST
        );
        state.auth.shutdown().await.unwrap();
    }
    #[tokio::test]
    async fn project_open_rejects_foreign_session_before_inspecting_path() {
        let fixture = Fixture::new();
        let (state, _, _, _) = setup(&fixture.0);
        let session_id = state
            .auth
            .with_database(|db| {
                Ok(crate::services::sessions::SessionService::new(db)
                    .create(crate::services::sessions::CreateSession {
                        user_id: Some("other".into()),
                        ..Default::default()
                    })?
                    .id)
            })
            .await
            .unwrap();
        let token = http_auth::sign_auth_token(
            &AuthUser {
                id: "owner".into(),
                username: "owner".into(),
            },
            "project-search-fixture-secret",
        )
        .unwrap();
        let request = Request::builder()
            .method("POST")
            .uri("/api/project/open")
            .header("authorization", format!("Bearer {token}"))
            .header("content-type", "application/json")
            .body(Body::from(
                json!({"sessionId": session_id, "path": fixture.0.join("missing")}).to_string(),
            ))
            .unwrap();
        let result = dispatch(State(state.clone()), request).await;
        assert_eq!(result.status(), StatusCode::NOT_FOUND);
        let body = to_bytes(result.into_body(), 1024 * 1024).await.unwrap();
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["message"], "Session not found");
        state.auth.shutdown().await.unwrap();
    }
    #[tokio::test]
    async fn surface_search_serves_only_running_surfaces_owned_by_the_caller() {
        use crate::surfaces::registry::{SurfaceRegistry, SurfaceStartInput};
        let fixture = Fixture::new();
        let (state, own, _, remote_project) = setup(&fixture.0);
        std::fs::write(fixture.0.join("needle.txt"), "needle\n").unwrap();
        let registry = SurfaceRegistry::default();
        let state = state.with_surfaces(registry.clone());
        assert!(
            registry
                .registered_types()
                .iter()
                .any(|kind| kind == "filesystem")
        );
        let (owner_session, other_session) = state
            .auth
            .with_database(|db| {
                let sessions = crate::services::sessions::SessionService::new(db);
                let make = |user: &str| {
                    sessions
                        .create(crate::services::sessions::CreateSession {
                            user_id: Some(user.into()),
                            ..Default::default()
                        })
                        .unwrap()
                        .id
                };
                Ok((make("owner"), make("other")))
            })
            .await
            .unwrap();
        let root = fixture.0.to_string_lossy().into_owned();
        for (id, session, user) in [
            ("fs-own", owner_session, "owner"),
            ("fs-foreign", other_session, "other"),
        ] {
            let mut input = SurfaceStartInput {
                session_id: session,
                project_root: root.clone(),
                node_id: None,
                properties: Default::default(),
            };
            input.properties.insert("userId".into(), user.into());
            registry
                .start_surface("filesystem", id, input)
                .await
                .unwrap();
        }
        let (status, body) = request(&state, &own, "query=needle&surfaceId=fs-own").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(!body["files"].as_array().unwrap().is_empty(), "{body}");
        let (status, body) =
            request(&state, &remote_project, "query=needle&surfaceId=fs-own").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(!body["files"].as_array().unwrap().is_empty(), "{body}");
        assert_eq!(
            request(&state, &remote_project, "query=needle&surfaceId=fs-foreign")
                .await
                .0,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            request(&state, &own, "query=needle&surfaceId=fs-foreign")
                .await
                .0,
            StatusCode::NOT_FOUND
        );
        #[cfg(target_os = "linux")]
        {
            let denied = fixture.0.join("needle-private.txt");
            std::fs::write(&denied, "needle private text").unwrap();
            let project = own.clone();
            state
                .auth
                .with_database(move |db| {
                    Ok(
                        crate::security::project_source_restrictions::insert_fixture_source(
                            db, "owner", &project, &denied,
                        )?,
                    )
                })
                .await
                .unwrap();

            for surface in ["", "&surfaceId=fs-own"] {
                let (status, files) =
                    request(&state, &own, &format!("query=needle&mode=files{surface}")).await;
                assert_eq!(status, StatusCode::OK, "{files}");
                assert_eq!(
                    files["files"],
                    json!([{"path": "needle.txt", "name": "needle.txt"}])
                );

                let (status, content) =
                    request(&state, &own, &format!("query=needle&mode=content{surface}")).await;
                assert_eq!(status, StatusCode::OK, "{content}");
                assert_eq!(
                    content["matches"],
                    json!([{"file": "needle.txt", "line": 1, "content": "needle"}])
                );
            }
        }
        state.auth.shutdown().await.unwrap();
    }
    #[cfg(target_os = "linux")]
    mod local_source_reads {
        use super::*;
        use tower::ServiceExt;

        async fn call(
            state: &ProjectRoutes,
            user: &str,
            uri: &str,
            input: Option<Value>,
        ) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
            let token = http_auth::sign_auth_token(
                &AuthUser {
                    id: user.into(),
                    username: user.into(),
                },
                "project-search-fixture-secret",
            )
            .unwrap();
            let request = Request::builder()
                .uri(uri)
                .header("authorization", format!("Bearer {token}"));
            let request = match input {
                Some(input) => request
                    .method("POST")
                    .header("content-type", "application/json")
                    .body(Body::from(input.to_string())),
                None => request.body(Body::empty()),
            }
            .unwrap();
            let (response, body) = state
                .clone()
                .router()
                .oneshot(request)
                .await
                .unwrap()
                .into_parts();
            let body = to_bytes(body, 1024 * 1024).await.unwrap().to_vec();
            (response.status, response.headers, body)
        }

        async fn restrict(state: &ProjectRoutes, project: &str, paths: Vec<PathBuf>) {
            let project = project.to_owned();
            state
                .auth
                .with_database(move |db| {
                    for path in paths {
                        crate::security::project_source_restrictions::insert_fixture_source(
                            db, "owner", &project, &path,
                        )?;
                    }
                    Ok(())
                })
                .await
                .unwrap();
        }

        #[tokio::test]
        async fn named_source_restrictions_cover_local_text_preview_and_download() {
            let fixture = Fixture::new();
            let (state, own, foreign, _) = setup(&fixture.0);
            let session_id = state
                .auth
                .with_database(|db| {
                    Ok(SessionService::new(db)
                        .create(crate::services::sessions::CreateSession {
                            user_id: Some("owner".into()),
                            ..Default::default()
                        })?
                        .id)
                })
                .await
                .unwrap();
            let open = call(
                &state,
                "owner",
                "/api/project/open",
                Some(json!({"sessionId": session_id, "path": fixture.0})),
            )
            .await;
            assert_eq!(open.0, StatusCode::OK, "{:?}", open.2);
            let open: Value = serde_json::from_slice(&open.2).unwrap();
            let surface = open["surfaceId"].as_str().unwrap();
            let bindings = [format!("projectId={own}"), format!("surfaceId={surface}")];
            let secret = fixture.0.join("private.png");
            std::fs::write(&secret, "private-live-marker").unwrap();
            std::fs::write(fixture.0.join("neighbor.png"), "allowed-neighbor").unwrap();
            std::os::unix::fs::symlink(&secret, fixture.0.join("alias.png")).unwrap();

            let uri = |route: &str, binding: &str, file: &str, format: &str| {
                format!("/api/project/{route}?{binding}&path={file}{format}")
            };
            for binding in &bindings {
                let read = uri("read", binding, "private.png", "");
                assert_eq!(call(&state, "owner", &read, None).await.0, StatusCode::OK);
            }
            let directory = fixture.0.join("private-folder");
            std::fs::create_dir(&directory).unwrap();
            restrict(&state, &own, vec![secret.clone(), directory]).await;
            for binding in &bindings {
                let listing = uri("list", binding, "", "");
                let (status, _, body) = call(&state, "owner", &listing, None).await;
                assert_eq!(status, StatusCode::OK, "{listing}: {body:?}");
                let list: Value = serde_json::from_slice(&body).unwrap();
                let entries = list["entries"].as_array().unwrap();
                assert!(entries.contains(&json!("neighbor.png")));
                for excluded in ["private.png", "alias.png", "private-folder/"] {
                    assert!(!entries.contains(&json!(excluded)), "{list}");
                }

                for (route, path) in [
                    ("stat", "private.png"),
                    ("stat", "alias.png"),
                    ("list", "private-folder"),
                ] {
                    let query = uri(route, binding, path, "");
                    let (status, _, body) = call(&state, "owner", &query, None).await;
                    assert_eq!(status, StatusCode::FORBIDDEN, "{query}: {body:?}");
                    let error: Value = serde_json::from_slice(&body).unwrap();
                    assert_eq!(error["error"], "SOURCE_RESTRICTED");
                    assert!(error.get("entries").is_none());
                    assert!(error.get("size").is_none());
                }
                let stat = uri("stat", binding, "neighbor.png", "");
                let (status, _, body) = call(&state, "owner", &stat, None).await;
                assert_eq!(status, StatusCode::OK, "{stat}: {body:?}");
                assert_eq!(
                    serde_json::from_slice::<Value>(&body).unwrap(),
                    json!({"exists":true,"isDirectory":false,"isFile":true,"size":16,"path":"neighbor.png"}),
                );

                for (route, format) in [("read", ""), ("read", "&format=image"), ("download", "")] {
                    for file in ["private.png", "alias.png"] {
                        let query = uri(route, binding, file, format);
                        let (status, _, body) = call(&state, "owner", &query, None).await;
                        assert_eq!(status, StatusCode::FORBIDDEN, "{query}: {body:?}");
                        let body: Value = serde_json::from_slice(&body).unwrap();
                        assert_eq!(body["error"], "SOURCE_RESTRICTED");
                        assert!(body.get("content").is_none());
                    }
                    let query = uri(route, binding, "neighbor.png", format);
                    let (status, headers, body) = call(&state, "owner", &query, None).await;
                    assert_eq!(status, StatusCode::OK, "{query}: {body:?}");
                    if route == "download" {
                        assert_eq!(headers["content-type"], "application/octet-stream");
                        assert_eq!(headers["cache-control"], "no-store");
                        assert_eq!(body, b"allowed-neighbor");
                    } else {
                        let body: Value = serde_json::from_slice(&body).unwrap();
                        assert_eq!(body["path"], "neighbor.png");
                        let expected = if format.is_empty() {
                            "allowed-neighbor"
                        } else {
                            "data:image/png;base64,YWxsb3dlZC1uZWlnaGJvcg=="
                        };
                        assert_eq!(body["content"], expected);
                    }
                }
            }

            for route in ["read", "list", "stat"] {
                let absent_owner = uri(route, &bindings[1], "private.png", "");
                assert_eq!(
                    call(&state, "other", &absent_owner, None).await.0,
                    StatusCode::NOT_FOUND
                );
            }
            let foreign_project = uri("read", &format!("projectId={foreign}"), "private.png", "");
            assert_eq!(
                call(&state, "other", &foreign_project, None).await.0,
                StatusCode::OK
            );

            let moved = fixture.0.join("moved.png");
            std::fs::rename(secret, &moved).unwrap();
            for binding in &bindings {
                for route in ["download", "stat"] {
                    let query = uri(route, binding, "moved.png", "");
                    assert_eq!(
                        call(&state, "owner", &query, None).await.0,
                        StatusCode::FORBIDDEN
                    );
                }
            }
            std::fs::hard_link(moved, fixture.0.join("linked.png")).unwrap();
            let query = uri("read", &bindings[0], "linked.png", "");
            assert_eq!(
                call(&state, "owner", &query, None).await.0,
                StatusCode::FORBIDDEN
            );

            std::fs::File::create(fixture.0.join("large.png"))
                .unwrap()
                .set_len(50 * 1024 * 1024 + 1)
                .unwrap();
            for (route, format, error) in [
                ("read", "&format=image", "IMAGE_TOO_LARGE"),
                ("download", "", "FILE_TOO_LARGE"),
            ] {
                let query = uri(route, &bindings[1], "large.png", format);
                let (status, _, body) = call(&state, "owner", &query, None).await;
                assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
                let body: Value = serde_json::from_slice(&body).unwrap();
                assert_eq!(body["error"], error);
            }
            state.auth.shutdown().await.unwrap();
        }

        #[tokio::test]
        async fn named_source_restrictions_cover_local_checkpoint_reads() {
            let fixture = Fixture::new();
            let (state, own, _, _) = setup(&fixture.0);
            let target = fixture.0.join("review.txt");
            let first_write = fixture.0.join("first-write.txt");
            let neighbor = fixture.0.join("neighbor.txt");
            std::fs::write(&target, "saved-original").unwrap();
            std::fs::write(&first_write, "first-original").unwrap();
            std::fs::write(&neighbor, "allowed-original").unwrap();
            let uri = |route: &str| format!("/api/project/{route}?projectId={own}");
            let write = uri("write");
            let edit = |path: &str, content: &str| Some(json!({"path": path, "content": content}));

            assert_eq!(
                call(
                    &state,
                    "owner",
                    &write,
                    edit("review.txt", "restricted-live")
                )
                .await
                .0,
                StatusCode::OK,
            );
            restrict(&state, &own, vec![target.clone(), first_write.clone()]).await;
            let backup = format!("{}&path=review.txt", uri("backup"));
            let (status, _, body) = call(&state, "owner", &backup, None).await;
            assert_eq!(status, StatusCode::FORBIDDEN);
            let body: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(body["error"], "SOURCE_RESTRICTED");
            assert_eq!(body["originalContent"], "saved-original");
            assert_eq!(body["hasBackup"], true);
            assert!(body.get("currentContent").is_none());

            for file in ["review.txt", "first-write.txt"] {
                let (status, _, body) =
                    call(&state, "owner", &write, edit(file, "unauthorized-new-text")).await;
                assert_eq!(status, StatusCode::FORBIDDEN);
                let body: Value = serde_json::from_slice(&body).unwrap();
                assert_eq!(body["error"], "SOURCE_RESTRICTED");
            }
            let undo = uri("undo");
            let restore = || Some(json!({"path": "review.txt"}));
            assert_eq!(
                call(&state, "owner", &undo, restore()).await.0,
                StatusCode::FORBIDDEN,
            );
            assert_eq!(
                call(
                    &state,
                    "owner",
                    &write,
                    edit("neighbor.txt", "first-permitted-edit")
                )
                .await
                .0,
                StatusCode::OK,
            );
            assert_eq!(
                call(
                    &state,
                    "owner",
                    &write,
                    edit("neighbor.txt", "second-permitted-edit")
                )
                .await
                .0,
                StatusCode::OK,
            );
            let (status, _, body) = call(
                &state,
                "owner",
                &uri("undo-all"),
                Some(json!({"paths": ["review.txt", "neighbor.txt"]})),
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            let body: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(body["results"][0]["error"], "SOURCE_RESTRICTED");
            assert_eq!(body["results"][0]["restored"], false);
            assert_eq!(body["results"][1]["restored"], true);
            assert_eq!(std::fs::read_to_string(&target).unwrap(), "restricted-live");
            assert_eq!(
                std::fs::read_to_string(&first_write).unwrap(),
                "first-original"
            );
            assert_eq!(
                std::fs::read_to_string(&neighbor).unwrap(),
                "allowed-original"
            );

            state
                .auth
                .with_database(|db| {
                    db.execute(
                        "DELETE FROM project_source_restrictions WHERE user_id = 'owner'",
                        [],
                    )?;
                    Ok(())
                })
                .await
                .unwrap();
            assert_eq!(
                call(&state, "owner", &undo, restore()).await.0,
                StatusCode::OK
            );
            assert_eq!(std::fs::read_to_string(target).unwrap(), "saved-original");
            state.auth.shutdown().await.unwrap();
        }
    }

    #[tokio::test]
    async fn saturated_filesystem_lane_rejects_search_without_waiting() {
        let fixture = Fixture::new();
        let (mut state, own, _, _) = setup(&fixture.0);
        state.filesystem =
            crate::runtime::blocking::BlockingLane::new(std::num::NonZeroU16::new(1).unwrap());
        let lane = state.filesystem.clone();
        let (entered, ready) = tokio::sync::oneshot::channel();
        let (release, wait) = std::sync::mpsc::channel();
        let task = tokio::spawn(async move {
            lane.run(move || {
                let _ = entered.send(());
                let _ = wait.recv();
            })
            .await
        });
        ready.await.unwrap();
        let result = request(&state, &own, "query=x").await;
        release.send(()).unwrap();
        task.await.unwrap().unwrap();
        assert_eq!(result.0, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(result.1["error"], "SEARCH_BUSY");
        state.auth.shutdown().await.unwrap();
    }
}

#[cfg(test)]
mod project_open_lock_tests {
    use super::*;

    #[tokio::test]
    async fn cancelling_waiter_does_not_release_active_session_lock() {
        let locks = OpenLocks::default();
        let first = session_open_lock(&locks, "one");
        let guard = first.lock().await;
        let waiting = session_open_lock(&locks, "one");
        let (entered, ready) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(async move {
            let _ = entered.send(());
            let _guard = waiting.lock().await;
        });
        ready.await.unwrap();
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        let next = session_open_lock(&locks, "one");
        assert!(next.try_lock().is_err());
        drop(guard);
        assert!(next.try_lock().is_ok());
    }

    #[tokio::test]
    async fn cancelling_active_open_releases_lock_for_waiter() {
        let locks = OpenLocks::default();
        let active = session_open_lock(&locks, "one");
        let waiting = session_open_lock(&locks, "one");
        let (entered, ready) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(async move {
            let _guard = active.lock().await;
            let _ = entered.send(());
            std::future::pending::<()>().await;
        });
        ready.await.unwrap();
        assert!(waiting.try_lock().is_err());
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        assert!(waiting.try_lock().is_ok());
    }

    #[tokio::test]
    async fn cancelled_request_keeps_lock_until_blocking_validation_finishes() {
        let locks = OpenLocks::default();
        let active = session_open_lock(&locks, "one");
        let waiting = session_open_lock(&locks, "one");
        let lane =
            crate::runtime::blocking::BlockingLane::new(std::num::NonZeroU16::new(1).unwrap());
        let (entered, ready) = tokio::sync::oneshot::channel();
        let (release, resume) = std::sync::mpsc::channel();
        let task = tokio::spawn(async move {
            let guard = active.lock_owned().await;
            lane.run(move || {
                let _ = entered.send(());
                resume.recv().unwrap();
                guard
            })
            .await
            .unwrap()
        });
        ready.await.unwrap();
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        assert!(waiting.try_lock().is_err());
        release.send(()).unwrap();
        let _guard = tokio::time::timeout(std::time::Duration::from_secs(5), waiting.lock())
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn session_open_locks_serialize_without_blocking_other_sessions() {
        let locks = OpenLocks::default();
        let first = session_open_lock(&locks, "one");
        let same = session_open_lock(&locks, "one");
        let other = session_open_lock(&locks, "two");
        let guard = first.lock().await;
        assert!(same.try_lock().is_err());
        assert!(other.try_lock().is_ok());
        drop(guard);
        assert!(same.try_lock().is_ok());
        drop(first);
        drop(same);
        drop(other);
        let _new = session_open_lock(&locks, "three");
        assert_eq!(locks.lock().unwrap().len(), 1);
    }
}
