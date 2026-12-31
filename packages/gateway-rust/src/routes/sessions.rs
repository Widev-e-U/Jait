//! Authenticated session HTTP routes. Storage runs on the bounded database worker;
//! live chat, device transport, hooks and title generation use explicit adapters.
use super::auth::{self, AuthState, Error, response};
use crate::{
    security::http_auth::AuthUser,
    services::{
        audit::{AuditEntry, AuditWriter},
        chat_traces::ChatTracesService,
        json_state::{CONSUMED_QUEUE_IDS_KEY, SessionStateService},
        node_credentials::NodeCredentialsService,
        projects::{CreateProject, ProjectRecord, ProjectService},
        sessions::{
            CreateSession, SessionFilter, SessionRecord, SessionService, read_session_chat_provider,
        },
        thread_title::normalize_generated_thread_title,
        users::{UserService, UserSettings},
    },
};
use axum::{
    Router,
    extract::{Path, Request, State},
    http::{Method, header},
    response::{IntoResponse, Response},
    routing::{any, get, post},
};
use rusqlite::OptionalExtension;
use serde_json::{Map, Value, json};
use std::{collections::BTreeMap, future::Future, pin::Pin, sync::Arc};
#[derive(Clone, Debug)]
pub struct SessionNode {
    pub id: String,
    pub is_gateway: bool,
}
pub struct TitleRequest {
    pub owner: String,
    pub session: String,
    pub provider: Option<String>,
    pub prompt: String,
    pub model: Option<String>,
    pub settings: Option<UserSettings>,
}
pub type ProviderAvailabilityFuture<'a> = Pin<Box<dyn Future<Output = bool> + Send + 'a>>;
pub type TitleFuture<'a> = Pin<Box<dyn Future<Output = Result<String, String>> + Send + 'a>>;
/// Callbacks must not block. Title transport runs outside the database worker.
/// The title adapter returns a normalized title (the TypeScript API contract).
pub trait SessionRuntime: Send + Sync {
    fn turn_active(&self, _session: &str) -> bool {
        false
    }
    fn device_change_lease(&self, session: &str) -> Option<Box<dyn Send>> {
        (!self.turn_active(session)).then(|| Box::new(()) as Box<dyn Send>)
    }
    fn nodes(&self) -> Vec<SessionNode> {
        vec![]
    }
    fn can_access_node(&self, _node: &str, _user: &str) -> bool {
        false
    }
    fn broadcast(&self, _user: &str, _event: Value) {}
    fn provider_state_sync(&self, _user: &str, _session: &str, _now: &str) {}
    fn selection_changed(&self, _owner: &str, _session: &str, _selection: Option<Value>) {}
    fn project_supports_provider<'a>(
        &'a self,
        _user: &'a str,
        provider: &'a str,
        _node: Option<&'a str>,
    ) -> ProviderAvailabilityFuture<'a> {
        Box::pin(async move { provider == "jait" })
    }
    fn hook(&self, _event: &str, _data: Value) {}
    fn title(&self, _request: TitleRequest) -> TitleFuture<'_> {
        Box::pin(async { Err("Title transport unavailable".into()) })
    }
    fn title_warning(&self, _session: &str, _model: Option<&str>, _error: &str) {}
    /// The owner wrote `queued_messages` to a session. The chat runtime starts the next queued
    /// message when the session is idle; a busy session keeps it for the end of its turn.
    fn sync_queue(&self, _owner: &str, _session: &str, _value: Value) {}
    fn drain_queued_chat(&self, _owner: &str, _session: &str) {}
    /// The owner wrote `chat.providerRuntimeMode` (`"full-access"` or `"supervised"`).
    /// Synchronizes active ACP sessions and ACP MCP grants immediately.
    fn sync_active_runtime_mode(
        &self,
        _session: &str,
        _mode: crate::providers::contracts::RuntimeMode,
    ) {
    }
}
struct NoRuntime;
impl SessionRuntime for NoRuntime {}
#[derive(Clone)]
pub struct SessionRoutes {
    temporary: Option<crate::runtime::temporary_chat::Chats>,
    pub auth: AuthState,
    pub runtime: Arc<dyn SessionRuntime>,
    pub(crate) project_activity: Option<crate::services::projects::ProjectActivitySink>,
    pub projects: bool,
    pub session_state: bool,
    pub user_settings: bool,
    /// Explicit fallback; no implicit filesystem or credential discovery.
    pub project_root: String,
    pub time: Option<String>,
}
impl SessionRoutes {
    pub fn new(auth: AuthState, project_root: String) -> Self {
        Self {
            auth,
            temporary: None,
            runtime: Arc::new(NoRuntime),
            project_activity: None,
            projects: true,
            session_state: true,
            user_settings: true,
            project_root,
            time: None,
        }
    }
    pub fn router(self) -> Router {
        self.router_with_chat_trajectory(None)
    }

    pub(crate) fn router_with_chat_trajectory(
        mut self,
        chat: Option<super::chat::ChatRoutes>,
    ) -> Router {
        self.temporary = chat.as_ref().map(|chat| chat.temporary.clone());
        let state = self.session_state;
        let mut router = Router::new()
            .route("/api/sessions", get(handle).post(handle))
            .route("/api/sessions/last-active", get(handle))
            .route("/api/sessions/unread-count", get(handle))
            .route("/api/sessions/agent-chats", get(private_session_read))
            .route(
                "/api/sessions/{id}",
                get(private_session_read).patch(handle).delete(handle),
            )
            .route(
                "/api/sessions/{id}/trajectory",
                get(move |state, path, request| export_trajectory(state, path, request, chat)),
            )
            .route("/api/sessions/{id}/share", axum::routing::patch(handle))
            .route("/api/sessions/{id}/archive", post(handle))
            .route("/api/sessions/{id}/viewed", post(handle))
            .route("/api/sessions/{id}/move", post(handle))
            .route("/api/sessions/{id}/generate-title", post(handle))
            .route("/api/tools/sessions.list", get(private_session_read))
            .route("/api/tools/sessions.status", get(private_session_read));
        router = router.route(
            "/api/sessions/{id}/state",
            if state {
                get(private_session_read).patch(handle)
            } else {
                any(not_found)
            },
        );
        router
            .route("/api/sessions/{id}/{*rest}", any(not_found))
            .method_not_allowed_fallback(not_found)
            .with_state(Arc::new(self))
    }
    fn event(&self, user: &str, event: &str, data: Value, now: &str) {
        self.runtime.broadcast(
            user,
            json!({"type":event,"sessionId":"","timestamp":now,"payload":data}),
        );
    }
}
async fn export_trajectory(
    State(state): State<Arc<SessionRoutes>>,
    Path(session_id): Path<String>,
    request: Request,
    chat: Option<super::chat::ChatRoutes>,
) -> Response {
    let query = Query::parse(request.uri().query().unwrap_or(""));
    if let Some(chat) = chat
        && query.get("projectId").is_none()
    {
        return super::chat_events::trajectory(State(chat), Path(session_id), request).await;
    }
    let user = match auth::require_user(&state.auth, request.headers()).await {
        Ok(user) => user,
        Err(error) => return *error,
    };
    let Some(project_id) = truthy_id(query.get("projectId")).map(str::to_owned) else {
        return response(
            400,
            json!({"error":"VALIDATION_ERROR","details":"projectId query param required"}),
        );
    };
    if !state.projects {
        return missing("Session");
    }
    let export = state
        .auth
        .with_database(move |db| {
            Ok(ChatTracesService::new(db).export_trajectory(&user.id, &project_id, &session_id)?)
        })
        .await;
    match export {
        Ok(Some(body)) => (
            [
                (header::CONTENT_TYPE, "application/x-ndjson"),
                (
                    header::CONTENT_DISPOSITION,
                    "attachment; filename=trajectory.jsonl",
                ),
                (header::CACHE_CONTROL, "private, no-store"),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            ],
            body,
        )
            .into_response(),
        Ok(None) => missing("Session"),
        Err(error) => session_error(&error),
    }
}

async fn not_found(State(state): State<Arc<SessionRoutes>>, request: Request) -> Response {
    if let Err(error) = auth::require_user(&state.auth, request.headers()).await {
        return *error;
    }
    let headers = request.headers().clone();
    let method = request.method().clone();
    if let Err(error) = auth::parse_body_for_method(&method, request.into_body(), &headers).await {
        return *error;
    }
    response(404, json!({"error":"Not Found"}))
}
#[derive(Default)]
pub(super) struct Query(BTreeMap<String, Vec<String>>);
impl Query {
    pub(super) fn parse(raw: &str) -> Self {
        let mut result = Self::default();
        for (k, v) in url::form_urlencoded::parse(raw.as_bytes()) {
            result
                .0
                .entry(k.into_owned())
                .or_default()
                .push(v.into_owned());
        }
        result
    }
    pub(super) fn get(&self, key: &str) -> Option<&str> {
        self.0
            .get(key)
            .filter(|v| v.len() == 1)
            .map(|v| v[0].as_str())
    }
}
fn now(_db: &rusqlite::Connection, state: &SessionRoutes) -> Result<String, Error> {
    Ok(match &state.time {
        Some(now) => now.clone(),
        None => chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
    })
}
fn missing(thing: &str) -> Response {
    response(
        404,
        json!({"error":"NOT_FOUND","details":format!("{thing} not found")}),
    )
}
fn truthy_id(id: Option<&str>) -> Option<&str> {
    id.filter(|v| !v.is_empty())
}
fn value_string(body: &Value, key: &str) -> Option<String> {
    body[key].as_str().map(String::from)
}
pub(super) fn new_audit(
    db: &rusqlite::Connection,
    now: &str,
    id: &str,
    kind: &str,
) -> Result<(), Error> {
    AuditWriter::with_time(db, now).write(AuditEntry {
        session_id: Some(id.into()),
        action_id: crate::db::identifiers::uuidv7().to_string(),
        action_type: format!("session.{kind}"),
        status: "executed".into(),
        consent_method: Some("auto".into()),
        ..Default::default()
    })?;
    Ok(())
}
#[derive(serde::Deserialize)]
struct UniqueSessionRoutingFields {
    #[serde(rename = "contextMode")]
    _context_mode: Option<serde::de::IgnoredAny>,
    #[serde(rename = "temporaryContext")]
    _temporary_context: Option<serde::de::IgnoredAny>,
    #[serde(rename = "projectId")]
    _project_id: Option<serde::de::IgnoredAny>,
    #[serde(rename = "projectPath")]
    _project_path: Option<serde::de::IgnoredAny>,
    #[serde(rename = "nodeId")]
    _node_id: Option<serde::de::IgnoredAny>,
}

fn unique_session_routing_fields(text: &str) -> bool {
    serde_json::from_str::<UniqueSessionRoutingFields>(text).is_ok()
}

fn unique_move_destination(text: &str) -> bool {
    #[derive(serde::Deserialize)]
    struct Destination {
        #[serde(rename = "projectId")]
        _project_id: Option<serde::de::IgnoredAny>,
    }
    serde_json::from_str::<Destination>(text).is_ok()
}

fn unique_session_updates(text: &str) -> bool {
    #[derive(serde::Deserialize)]
    struct Update {
        #[serde(rename = "name")]
        _name: Option<serde::de::IgnoredAny>,
        #[serde(rename = "fallbackName")]
        _fallback_name: Option<serde::de::IgnoredAny>,
        #[serde(rename = "nodeId")]
        _node_id: Option<serde::de::IgnoredAny>,
        #[serde(rename = "provider")]
        _provider: Option<serde::de::IgnoredAny>,
        #[serde(rename = "model")]
        _model: Option<serde::de::IgnoredAny>,
        #[serde(rename = "reasoningEffort")]
        _reasoning_effort: Option<serde::de::IgnoredAny>,
    }
    serde_json::from_str::<Update>(text).is_ok()
}

fn unique_sharing_choice(text: &str) -> bool {
    #[derive(serde::Deserialize)]
    struct Sharing {
        #[serde(rename = "sharedWithProject")]
        _shared: Option<serde::de::IgnoredAny>,
    }
    serde_json::from_str::<Sharing>(text).is_ok()
}

async fn private_session_read(state: State<Arc<SessionRoutes>>, request: Request) -> Response {
    let mut result = handle(state, request).await;
    result.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("private, no-store"),
    );
    result
}

async fn handle(State(state): State<Arc<SessionRoutes>>, request: Request) -> Response {
    if !state.auth.origin_allowed(request.headers()) {
        return response(403, json!({"error":"ORIGIN_FORBIDDEN"}));
    }
    let Some(user) = state.auth.resolve_user(request.headers()) else {
        return auth::denied();
    };
    let method = if request.method() == Method::HEAD {
        Method::GET
    } else {
        request.method().clone()
    };
    let path = request.uri().path().to_string();
    let query = match request.uri().query() {
        Some(raw) if !raw.is_empty() => Query::parse(raw),
        _ => Query::default(),
    };
    let move_id = path
        .strip_prefix("/api/sessions/")
        .and_then(|path| path.strip_suffix("/move"))
        .filter(|_| method == Method::POST);
    let body = if method == Method::GET
        && request.headers().get(header::CONTENT_LENGTH).is_none()
        && request.headers().get(header::TRANSFER_ENCODING).is_none()
    {
        Value::Null
    } else {
        let headers = request.headers().clone();
        let check: Option<fn(&str) -> bool> = if method == Method::POST && path == "/api/sessions" {
            Some(unique_session_routing_fields)
        } else if move_id.is_some() {
            Some(unique_move_destination)
        } else if method == Method::PATCH
            && path
                .strip_prefix("/api/sessions/")
                .is_some_and(|rest| rest.ends_with("/share"))
        {
            Some(unique_sharing_choice)
        } else if method == Method::PATCH
            && path
                .strip_prefix("/api/sessions/")
                .is_some_and(|id| !id.is_empty() && !id.contains('/'))
        {
            Some(unique_session_updates)
        } else {
            None
        };
        match auth::parse_body_for_method_with_json_object_check(
            &method,
            request.into_body(),
            &headers,
            check,
        )
        .await
        {
            Ok(v) => v,
            Err(r) => {
                // Preserve 401-before-400 precedence for deleted accounts on malformed bodies.
                let owner = user.id.clone();
                match state
                    .auth
                    .with_read_database(move |db| Ok(UserService::new(db).exists(&owner)?))
                    .await
                {
                    Ok(true) => return *r,
                    Ok(false) => return auth::denied(),
                    Err(e) => return auth::database_failure(&e),
                }
            }
        }
    };
    if method == Method::POST && path == "/api/sessions" && body["contextMode"] == "temporary" {
        return super::chat::temporary::create(
            &state.auth,
            state.temporary.as_ref(),
            user,
            body,
            state.projects,
        )
        .await;
    }
    if let Some(tail) = path.strip_prefix("/api/sessions/") {
        let (encoded, action) = tail.split_once('/').unwrap_or((tail, ""));
        let id = percent_encoding::percent_decode_str(encoded).decode_utf8_lossy();
        if crate::runtime::temporary_chat::is_temporary(&id) {
            return super::chat::temporary::session_action(
                state.temporary.as_ref(),
                &user,
                &id,
                &method,
                action,
            )
            .await;
        }
    }
    if path.ends_with("/generate-title") {
        let owner = user.id.clone();
        match state
            .auth
            .with_read_database(move |db| Ok(UserService::new(db).exists(&owner)?))
            .await
        {
            Ok(true) => {}
            Ok(false) => return auth::denied(),
            Err(e) => return auth::database_failure(&e),
        }
        let encoded = path
            .trim_start_matches("/api/sessions/")
            .trim_end_matches("/generate-title");
        let id = percent_encoding::percent_decode_str(encoded)
            .decode_utf8_lossy()
            .into_owned();
        return title(state, user, id, body).await;
    }
    if let Some(encoded) = move_id {
        let owner = user.id.clone();
        match state
            .auth
            .with_read_database(move |db| Ok(UserService::new(db).exists(&owner)?))
            .await
        {
            Ok(true) => {}
            Ok(false) => return auth::denied(),
            Err(e) => return auth::database_failure(&e),
        }
        let id = percent_encoding::percent_decode_str(encoded)
            .decode_utf8_lossy()
            .into_owned();
        return move_chat(state, user, id, body).await;
    }
    if method == Method::GET {
        let worker = state.clone();
        return match state
            .auth
            .with_read_database(move |db| {
                if !UserService::new(db).exists(&user.id)? {
                    return Ok(auth::denied());
                }
                dispatch(&worker, db, &user, method, &path, query, body)
            })
            .await
        {
            Ok(r) => r,
            Err(e) => session_error(&e),
        };
    }
    let queued = queue_write_session(&method, &path, &body);
    let runtime_mode_write = runtime_mode_write_session(&method, &path, &body);
    let owner = user.id.clone();
    let worker = state.clone();
    match state
        .auth
        .with_database(move |db| {
            if !UserService::new(db).exists(&user.id)? {
                return Ok(auth::denied());
            }
            let response = dispatch(&worker, db, &user, method, &path, query, body)?;
            if response.status().is_success()
                && let Some((session, mode)) = runtime_mode_write
            {
                worker.runtime.sync_active_runtime_mode(&session, mode);
            }
            Ok(response)
        })
        .await
    {
        Ok(r) => {
            if r.status().is_success()
                && let Some(session) = queued
            {
                state.runtime.drain_queued_chat(&owner, &session);
            }
            r
        }
        Err(e) => session_error(&e),
    }
}
/// Reads `chat.runtimeMode` (the web client and TypeScript contract), falling back
/// to top-level `runtimeMode` for direct API callers.
pub(crate) fn requested_chat_runtime_mode(body: &Value) -> Option<&str> {
    body.get("chat")
        .and_then(|chat| chat.get("runtimeMode"))
        .or_else(|| body.get("runtimeMode"))
        .and_then(Value::as_str)
}
/// The session a PATCH that writes `queued_messages` names, so the chat runtime can drain it.
fn queue_write_session(method: &Method, path: &str, body: &Value) -> Option<String> {
    let writes_queue = body
        .as_object()
        .is_some_and(|entries| entries.contains_key("queued_messages"));
    if *method != Method::PATCH || !writes_queue {
        return None;
    }
    state_patch_session(path)
}
/// The session and mode a PATCH that writes `chat.providerRuntimeMode` names, so active ACP
/// sessions and ACP MCP grants stay synchronized mid-turn.
fn runtime_mode_write_session(
    method: &Method,
    path: &str,
    body: &Value,
) -> Option<(String, crate::providers::contracts::RuntimeMode)> {
    if *method != Method::PATCH {
        return None;
    }
    let mode = match body
        .as_object()?
        .get("chat.providerRuntimeMode")
        .and_then(Value::as_str)
    {
        Some("full-access") => crate::providers::contracts::RuntimeMode::FullAccess,
        Some("supervised") => crate::providers::contracts::RuntimeMode::Supervised,
        _ => return None,
    };
    Some((state_patch_session(path)?, mode))
}
fn state_patch_session(path: &str) -> Option<String> {
    let encoded = path
        .strip_prefix("/api/sessions/")?
        .strip_suffix("/state")?;
    Some(
        percent_encoding::percent_decode_str(encoded)
            .decode_utf8_lossy()
            .into_owned(),
    )
}
struct ChatMove {
    session: SessionRecord,
    project: Option<ProjectRecord>,
    stored: Map<String, Value>,
}

#[derive(PartialEq, Eq)]
struct MoveProvider {
    id: String,
    node: Option<String>,
}

impl ChatMove {
    fn provider(&self) -> Option<MoveProvider> {
        let project = self.project.as_ref()?;
        let id = self
            .stored
            .get("chat.provider")
            .and_then(Value::as_str)
            .filter(|provider| !crate::text::js_trim(provider).is_empty())
            .map(str::to_owned)
            .or_else(|| read_session_chat_provider(self.session.metadata.as_deref()))?;
        (id != "jait").then(|| MoveProvider {
            id,
            node: project.node_id.clone(),
        })
    }
}

fn load_chat_move(
    db: &rusqlite::Connection,
    state: &SessionRoutes,
    owner: &str,
    id: &str,
    target: Option<&str>,
) -> Result<Result<ChatMove, Response>, Error> {
    let Some(session) = SessionService::new(db).get(id, Some(owner))? else {
        return Ok(Err(missing("Session")));
    };
    let project = if let Some(target) = target {
        let Some(project) = (if state.projects {
            ProjectService::new(db).get(target, Some(owner))?
        } else {
            None
        }) else {
            return Ok(Err(missing("Project")));
        };
        Some(project)
    } else {
        None
    };
    if session.project_id.as_deref() == target {
        return Ok(Err(response(
            200,
            json!({
                "ok":true, "moved":false, "session":session, "fromProjectId":target, "toProjectId":target,
            }),
        )));
    }
    let stored = if state.session_state && project.is_some() {
        SessionStateService::new(db)
            .get(id, Some(&["chat.provider".into(), "chat.cliModels".into()]))?
    } else {
        Map::new()
    };
    Ok(Ok(ChatMove {
        session,
        project,
        stored,
    }))
}

async fn move_chat(state: Arc<SessionRoutes>, user: AuthUser, id: String, body: Value) -> Response {
    if !matches!(body.get("projectId"), Some(Value::Null | Value::String(_))) {
        return response(
            400,
            json!({"error":"VALIDATION_ERROR","details":"projectId must be a project id or null"}),
        );
    }
    let target = truthy_id(body["projectId"].as_str()).map(str::to_owned);
    // Provider probes and node discovery can await the database themselves.
    // Re-read the owner, project and provider before committing the move.
    for _ in 0..3 {
        let (worker, owner, session, project) =
            (state.clone(), user.id.clone(), id.clone(), target.clone());
        let pending = state
            .auth
            .with_database(move |db| {
                load_chat_move(db, &worker, &owner, &session, project.as_deref())
            })
            .await;
        let provider = match pending {
            Ok(Ok(pending)) => pending.provider(),
            Ok(Err(reply)) => return reply,
            Err(error) => return session_error(&error),
        };
        let fallback = if let Some(current) = &provider {
            !state
                .runtime
                .project_supports_provider(&user.id, &current.id, current.node.as_deref())
                .await
        } else {
            false
        };
        let (worker, owner, session, project) =
            (state.clone(), user.id.clone(), id.clone(), target.clone());
        let updated = state.auth.with_database(move |db| {
            let transaction = db.unchecked_transaction()?;
            let target = project.as_deref();
            let pending = match load_chat_move(&transaction, &worker, &owner, &session, target)? {
                Ok(pending) => pending,
                Err(reply) => return Ok(Some(reply)),
            };
            if pending.provider() != provider {
                return Ok(None);
            }
            let timestamp = now(&transaction, &worker)?;
            let sessions = SessionService::with_time(&transaction, &timestamp);
            let projects = ProjectService::with_time(&transaction, &timestamp);
            if fallback {
                apply_move_provider_fallback(&transaction, &worker, &sessions, &owner, &session, pending.stored, &timestamp)?;
            }
            let updated = sessions.move_to_project(
                &session, target, pending.project.as_ref().and_then(|project| project.root_path.as_deref()), Some(&owner),
            )?;
            if let Some(target) = target {
                projects.touch(target)?;
            }
            new_audit(&transaction, &timestamp, &session, "move")?;
            transaction.commit()?;
            if fallback {
                worker.runtime.provider_state_sync(&owner, &session, &timestamp);
            }
            if let Some(target) = target {
                ProjectService::new(db).publish_activity(target, &timestamp, worker.project_activity.as_ref());
            }
            let from = pending.session.project_id;
            worker.event(&owner, "chat.moved", json!({
                "fromProjectId":from,"toProjectId":target,"projectId":target,"sessionId":session,"session":updated,
            }), &timestamp);
            Ok(Some(response(200, json!({"ok":true,"moved":true,"session":updated,"fromProjectId":from,"toProjectId":target}))))
        }).await;
        match updated {
            Ok(Some(reply)) => return reply,
            Ok(None) => continue,
            Err(error) => return session_error(&error),
        }
    }
    response(
        409,
        json!({"error":"SESSION_CHANGED","details":"The session provider or project location changed. Try moving the session again."}),
    )
}

fn apply_move_provider_fallback(
    db: &rusqlite::Connection,
    state: &SessionRoutes,
    sessions: &SessionService<'_>,
    owner: &str,
    session: &str,
    mut stored: Map<String, Value>,
    timestamp: &str,
) -> Result<(), Error> {
    let mut models = stored
        .remove("chat.cliModels")
        .and_then(|value| match value {
            Value::Object(object) => Some(object),
            _ => None,
        })
        .unwrap_or_default();
    models.retain(|_, value| value.is_string() || value.is_null());
    // A move can retain a model chosen in this chat. A missing model must
    // stay missing so a later autonomous turn cannot inherit an account default.
    let model = models
        .get("jait")
        .and_then(Value::as_str)
        .filter(|value| !crate::text::js_trim(value).is_empty())
        .map(str::to_owned);
    if state.session_state {
        models.insert("jait".into(), json!(model));
        let entries = Map::from_iter([
            ("chat.provider".into(), json!("jait")),
            ("chat.cliModels".into(), json!(models)),
        ]);
        SessionStateService::with_time(db, timestamp).set(session, &entries)?;
    }
    let selection = Map::from_iter([
        ("provider".into(), json!("jait")),
        ("model".into(), json!(model)),
    ]);
    sessions.update_chat_selection(session, &selection, Some(owner))?;
    Ok(())
}

pub(super) fn create_session(
    state: &SessionRoutes,
    db: &rusqlite::Connection,
    user: &AuthUser,
    body: Value,
    terminal_project: Option<(&str, &str)>,
) -> Result<Response, Error> {
    let context_mode = match body.get("contextMode") {
        None => "normal",
        Some(value) => match value.as_str() {
            Some(mode @ ("normal" | "fresh" | "isolated")) => mode,
            _ => return Ok(response(400, json!({"error":"INVALID_CHAT_CONTEXT_MODE"}))),
        },
    };
    let owner = Some(user.id.as_str());
    let now = now(db, state)?;
    let tx = if terminal_project.is_some() {
        rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)?
    } else {
        db.unchecked_transaction()?
    };
    let sessions = SessionService::with_time(&tx, &now);
    let projects = ProjectService::with_time(&tx, &now);
    let mut project_id = value_string(&body, "projectId");
    if let Some((node, root)) = terminal_project {
        if NodeCredentialsService::new(Some(&tx))
            .owner(node)?
            .as_deref()
            != owner
        {
            return Ok(response(403, json!({"error":"TERMINAL_NODE_FORBIDDEN"})));
        }
        let project = match projects.find_exact_active_root(root, node, Some(&user.id))? {
            Some(project) => project,
            None => projects.create(CreateProject {
                user_id: Some(user.id.clone()),
                root_path: Some(root.into()),
                node_id: Some(node.into()),
                ..Default::default()
            })?,
        };
        project_id = Some(project.id);
    } else if let Some(id) = truthy_id(project_id.as_deref()) {
        if !state.projects || projects.get(id, owner)?.is_none() {
            return Ok(missing("Project"));
        }
    } else if state.projects
        && body["projectPath"]
            .as_str()
            .is_some_and(|v| !crate::text::js_trim(v).is_empty())
    {
        let p = projects.get_or_create_for_root(CreateProject {
            user_id: Some(user.id.clone()),
            title: value_string(&body, "projectTitle"),
            root_path: value_string(&body, "projectPath"),
            node_id: Some(value_string(&body, "nodeId").unwrap_or("gateway".into())),
            ..Default::default()
        })?;
        project_id = Some(p.id);
    }
    let s = sessions.create_with_runtime_mode(
        CreateSession {
            user_id: Some(user.id.clone()),
            project_id,
            name: value_string(&body, "name"),
            project_path: terminal_project
                .map(|(_, root)| root.to_owned())
                .or_else(|| value_string(&body, "projectPath")),
            ..Default::default()
        },
        requested_chat_runtime_mode(&body),
    )?;
    new_audit(&tx, &now, &s.id, "create")?;
    if context_mode == "fresh" {
        tx.execute(
            "INSERT INTO fresh_chat_contexts(session_id) VALUES(?)",
            [&s.id],
        )?;
        let marked = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM fresh_chat_contexts WHERE session_id=?1)",
            [&s.id],
            |row| row.get::<_, bool>(0),
        )?;
        if !marked {
            return Err(rusqlite::Error::QueryReturnedNoRows.into());
        }
    } else if context_mode == "isolated" {
        sessions.mark_context_isolated(&s.id, &user.id)?;
    }
    tx.commit()?;
    state.runtime.hook("session.start",json!({"sessionId":s.id,"projectRoot":s.project_path.as_deref().unwrap_or(&state.project_root)}));
    if let Some(id) = truthy_id(s.project_id.as_deref()).filter(|_| state.projects) {
        ProjectService::with_time(db, &now)
            .touch_and_publish(id, state.project_activity.as_ref())?;
    }
    state.event(
        &user.id,
        "chat.created",
        json!({"projectId":s.project_id,"session":s}),
        &now,
    );
    Ok((axum::http::StatusCode::CREATED, axum::Json(s)).into_response())
}

pub(super) fn publish_terminal_selection(
    state: &SessionRoutes,
    db: &rusqlite::Connection,
    user: &AuthUser,
    session: &SessionRecord,
    choice: Value,
) -> Result<(), Error> {
    let now = now(db, state)?;
    state
        .runtime
        .selection_changed(&user.id, &session.id, Some(choice));
    state.event(
        &user.id,
        "chat.updated",
        json!({"projectId":session.project_id,"session":session}),
        &now,
    );
    Ok(())
}

fn dispatch(
    state: &SessionRoutes,
    db: &rusqlite::Connection,
    user: &AuthUser,
    method: Method,
    path: &str,
    query: Query,
    body: Value,
) -> Result<Response, Error> {
    let owner = Some(user.id.as_str());
    if path == "/api/sessions" && method == Method::GET {
        #[derive(serde::Serialize)]
        struct SessionListResponse {
            sessions: Vec<SessionRecord>,
            #[serde(rename = "hasMore")]
            has_more: bool,
        }
        let limit = query.get("limit").and_then(parse_limit);
        let mut list = SessionService::new(db).list(SessionFilter {
            status: query.get("status"),
            user_id: owner,
            personal_only: query.get("personal") == Some("true"),
            limit: limit.map(|v| (v + 1) as f64),
            ..Default::default()
        })?;
        let more = limit.is_some_and(|v| list.len() > v);
        if let Some(limit) = limit {
            list.truncate(limit);
        }
        let mut buf = Vec::with_capacity(list.len().saturating_mul(256).saturating_add(64));
        serde_json::to_writer(
            &mut buf,
            &SessionListResponse {
                sessions: list,
                has_more: more,
            },
        )?;
        return Ok((
            axum::http::StatusCode::OK,
            [
                (header::CONTENT_TYPE, "application/json"),
                (header::CACHE_CONTROL, "private, no-store"),
            ],
            buf,
        )
            .into_response());
    }
    if path == "/api/sessions/unread-count" {
        #[derive(serde::Serialize)]
        struct UnreadCountResponse {
            count: u64,
        }
        return Ok((
            axum::http::StatusCode::OK,
            [(header::CACHE_CONTROL, "private, no-store")],
            axum::Json(UnreadCountResponse {
                count: SessionService::new(db).count_unread(&user.id)?,
            }),
        )
            .into_response());
    }
    if path == "/api/sessions/last-active" {
        let mut result = response(
            200,
            json!({"session":SessionService::new(db).last_active(owner)?}),
        );
        result.headers_mut().insert(
            header::CACHE_CONTROL,
            header::HeaderValue::from_static("private, no-store"),
        );
        return Ok(result);
    }
    if path == "/api/sessions/agent-chats" {
        return Ok(response(
            200,
            json!({"sessions":SessionService::new(db).list_agent_chats(&user.id)?}),
        ));
    }
    if path == "/api/tools/sessions.list" {
        return Ok(response(
            200,
            json!({"sessions":SessionService::new(db).list(SessionFilter{status:Some("active"),user_id:owner,..Default::default()})?}),
        ));
    }
    if path == "/api/tools/sessions.status" {
        let Some(id) = truthy_id(query.get("sessionId")) else {
            return Ok(response(
                400,
                json!({"error":"VALIDATION_ERROR","details":"sessionId query param required"}),
            ));
        };
        return Ok(match SessionService::new(db).get(id, owner)? {
            Some(s) => response(200, json!(s)),
            None => missing("Session"),
        });
    }
    if path == "/api/sessions" {
        return create_session(state, db, user, body, None);
    }
    let remainder = path.trim_start_matches("/api/sessions/");
    let (encoded, operation) = remainder.split_once('/').unwrap_or((remainder, ""));
    let id = percent_encoding::percent_decode_str(encoded).decode_utf8_lossy();
    if id.starts_with("thread-run-") {
        return Ok(missing("Session"));
    }
    if id == "messages" && operation.is_empty() && method == Method::GET {
        return Ok(response(404, json!({"error":"Not Found"})));
    }
    if method == Method::GET && operation.is_empty() {
        #[derive(serde::Serialize)]
        #[serde(rename_all = "camelCase")]
        struct SessionDetailResponse {
            id: String,
            user_id: Option<String>,
            project_id: Option<String>,
            shared_with_project: bool,
            name: Option<String>,
            project_path: Option<String>,
            created_at: String,
            last_active_at: String,
            viewed_at: Option<String>,
            status: Option<String>,
            metadata: Option<String>,
            is_owner: bool,
            can_manage_share: bool,
        }
        // Fetch the session and its authorization state in one SQLite snapshot.
        let details = db
            .prepare_cached(
                "SELECT s.id,s.user_id,s.project_id,s.name,s.project_path,s.created_at,s.last_active_at,s.viewed_at,s.status,s.metadata,s.shared_with_project,s.isolated_context, EXISTS(SELECT 1 FROM projects p WHERE p.id=s.project_id AND p.status='active' AND (p.user_id=?2 OR EXISTS (SELECT 1 FROM project_members m WHERE m.project_id=p.id AND m.user_id=?2))) FROM sessions s WHERE s.id=?1",
            )?
            .query_row(rusqlite::params![id.as_ref(), user.id], |row| {
                Ok((
                    crate::services::sessions::record(row)?,
                    row.get::<_, bool>(10)?,
                    row.get::<_, bool>(11)?,
                    row.get::<_, bool>(12)?,
                ))
            })
            .optional()?;
        let Some((session, shared, isolated, member)) = details else {
            return Ok(missing("Session"));
        };
        let is_owner = session.user_id.as_deref() == Some(user.id.as_str());
        if !is_owner
            && !(state.projects && shared && member && session.status.as_deref() != Some("deleted"))
        {
            return Ok(missing("Session"));
        }
        return Ok((
            axum::http::StatusCode::OK,
            axum::Json(SessionDetailResponse {
                id: session.id,
                user_id: session.user_id,
                project_id: session.project_id,
                shared_with_project: shared,
                name: session.name,
                project_path: session.project_path,
                created_at: session.created_at,
                last_active_at: session.last_active_at,
                viewed_at: session.viewed_at,
                status: session.status,
                metadata: session.metadata,
                is_owner,
                can_manage_share: is_owner && state.projects && member && !isolated,
            }),
        )
            .into_response());
    }
    let now = now(db, state)?;
    let sessions = SessionService::with_time(db, &now);
    if method == Method::PATCH && operation == "share" {
        let Some(shared) = body.get("sharedWithProject").and_then(Value::as_bool) else {
            return Ok(response(400, json!({"error":"VALIDATION_ERROR"})));
        };
        if !state.projects {
            return Ok(response(404, json!({"error":"NOT_FOUND"})));
        }
        let changed = db.execute(
            "UPDATE sessions SET shared_with_project=?1 WHERE id=?2 AND user_id=?3 AND status IS NOT 'deleted' AND (?1=0 OR isolated_context=0) AND EXISTS (SELECT 1 FROM projects p WHERE p.id=sessions.project_id AND p.status='active' AND (p.user_id=?3 OR EXISTS (SELECT 1 FROM project_members m WHERE m.project_id=p.id AND m.user_id=?3)))",
            rusqlite::params![shared, id.as_ref(), user.id],
        )?;
        return Ok(if changed == 0 {
            response(404, json!({"error":"NOT_FOUND"}))
        } else {
            response(200, json!({"sharedWithProject":shared}))
        });
    }
    let Some(session) = sessions.get(&id, owner)? else {
        return Ok(missing("Session"));
    };
    Ok(match (method.as_str(), operation) {
        ("GET", "") => response(200, json!(session)),
        ("PATCH", "") => {
            // A client with a complete history can repair a missed title locally.
            // Keep this separate from an unconditional, manual name change.
            if let Some(raw) = body["fallbackName"].as_str()
                && body.as_object().is_some_and(|fields| fields.len() == 1)
            {
                let name = prompt_title(raw);
                let (updated, _) = save_auto_title(db, state, &user.id, session, &name, &now)?;
                return Ok(response(200, json!(updated)));
            }
            if !matches!(body, Value::Null | Value::Object(_) | Value::Array(_)) {
                return Ok(response(
                    500,
                    json!({"statusCode":500,"error":"Internal Server Error","message":"body is not an Object. (evaluating '\"nodeId\" in body')"}),
                ));
            }
            if body.get("nodeId").is_some() {
                let Some(_device_change) = state.runtime.device_change_lease(&id) else {
                    return Ok(response(
                        409,
                        json!({"error":"CHAT_BUSY","details":"Wait for the current turn to finish before changing devices"}),
                    ));
                };
                if truthy_id(session.project_id.as_deref()).is_some() {
                    return Ok(response(
                        400,
                        json!({"error":"PROJECT_NODE_FIXED","details":"Project chats use the project's location"}),
                    ));
                }
                let Some(node) = body["nodeId"].as_str().filter(|v| {
                    !crate::text::js_trim(v).is_empty() && v.encode_utf16().count() <= 200
                }) else {
                    return Ok(response(400, json!({"error":"INVALID_NODE"})));
                };
                let node = crate::text::js_trim(node);
                if node != "gateway"
                    && !state
                        .runtime
                        .nodes()
                        .iter()
                        .any(|v| v.id == node && !v.is_gateway)
                {
                    return Ok(response(
                        400,
                        json!({"error":"NODE_UNAVAILABLE","details":"The selected node is not connected"}),
                    ));
                }
                if node != "gateway" && !state.runtime.can_access_node(node, &user.id) {
                    return Ok(response(
                        403,
                        json!({"error":"NODE_FORBIDDEN","details":"The selected node does not belong to this user"}),
                    ));
                }
                sessions.update_chat_selection(
                    &id,
                    json!({"nodeId":node}).as_object().unwrap(),
                    owner,
                )?;
            }
            let mut patch = Map::new();
            if let Some(name) = body["name"].as_str() {
                patch.insert("name".into(), json!(name));
            }
            sessions.update(&id, &patch, owner)?;
            if ["provider", "model", "reasoningEffort"]
                .iter()
                .any(|k| body.get(*k).is_some())
            {
                let mut selection = Map::new();
                for key in ["provider", "model", "reasoningEffort"] {
                    if let Some(v @ (Value::Null | Value::String(_))) = body.get(key) {
                        selection.insert(key.into(), v.clone());
                    }
                }
                sessions.update_chat_selection(&id, &selection, owner)?;
            }
            let updated = sessions.get(&id, owner)?;
            state.event(
                &user.id,
                "chat.updated",
                json!({"projectId":session.project_id,"session":updated}),
                &now,
            );
            response(200, json!(updated))
        }
        ("POST", "viewed") => {
            if let Some(observed) = body.get("lastActiveAt") {
                let valid = observed.as_str().is_some_and(|s| {
                    crate::services::subscription_usage_fetchers::js_date_parse(s).is_some()
                });
                if !valid {
                    return Ok(response(400, json!({"error":"INVALID_TIMESTAMP"})));
                }
            }
            sessions.mark_viewed(&id, owner, body["lastActiveAt"].as_str())?;
            let updated = sessions.get(&id, owner)?;
            if updated.as_ref().and_then(|v| v.viewed_at.as_ref()) != session.viewed_at.as_ref() {
                state.event(&user.id, "chat.updated", json!({"session":updated}), &now);
            }
            response(200, json!({"ok":true,"session":updated}))
        }
        ("DELETE", "") => {
            sessions.set_status(&id, "deleted", owner)?;
            new_audit(db, &now, &id, "delete")?;
            state.event(
                &user.id,
                "chat.deleted",
                json!({"projectId":session.project_id,"sessionId":id}),
                &now,
            );
            response(200, json!({"ok":true}))
        }
        ("POST", "archive") => {
            sessions.set_status(&id, "archived", owner)?;
            state.runtime.hook("session.end", json!({"sessionId":id}));
            state.event(
                &user.id,
                "chat.archived",
                json!({"projectId":session.project_id,"sessionId":id}),
                &now,
            );
            response(200, json!(sessions.get(&id, owner)?))
        }
        ("GET", "state") => {
            let keys = query.get("keys").filter(|v| !v.is_empty()).map(|v| {
                v.split(',')
                    .map(crate::text::js_trim)
                    .filter(|v| !v.is_empty())
                    .map(String::from)
                    .collect::<Vec<_>>()
            });
            let mut entries = SessionStateService::with_time(db, &now).get(&id, keys.as_deref())?;
            entries.remove(CONSUMED_QUEUE_IDS_KEY);
            response(200, json!(entries))
        }
        ("PATCH", "state") => {
            let mut entries = match body {
                Value::Null => Map::new(),
                Value::Object(entries) => entries,
                _ => {
                    return Ok(response(
                        400,
                        json!({"error":"VALIDATION_ERROR","details":"Body must be a JSON object of key→value pairs"}),
                    ));
                }
            };
            entries.remove(CONSUMED_QUEUE_IDS_KEY);
            let service = SessionStateService::with_time(db, &now);
            service.set(&id, &entries)?;
            if entries
                .keys()
                .any(|key| super::terminal_chat::selection::affects_selection(key))
            {
                state.runtime.selection_changed(&user.id, &id, None);
            }
            if entries.contains_key("queued_messages") {
                let mut stored = service.get(&id, Some(&["queued_messages".into()]))?;
                state.runtime.sync_queue(
                    &user.id,
                    &id,
                    stored.remove("queued_messages").unwrap_or_default(),
                );
            }
            response(200, json!({"ok":true}))
        }
        _ => response(404, json!({"error":"Not Found"})),
    })
}
fn parse_limit(value: &str) -> Option<usize> {
    let s = crate::text::js_trim(value);
    let (negative, remaining) = if let Some(s) = s.strip_prefix('-') {
        (true, s)
    } else {
        (false, s.strip_prefix('+').unwrap_or(s))
    };
    let count = remaining.bytes().take_while(u8::is_ascii_digit).count();
    if negative || count == 0 {
        return None;
    }
    let n = remaining[..count].parse::<f64>().ok()?;
    if !n.is_finite() || n < 1.0 {
        None
    } else {
        Some(n.min(100.0) as usize)
    }
}
fn usable_name(name: &str) -> bool {
    let n = crate::text::js_trim(name);
    !n.is_empty()
        && !n.eq_ignore_ascii_case("New Chat")
        && !n
            .strip_prefix("Session ")
            .is_some_and(|suffix| !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()))
}

pub(crate) fn user_named(s: &SessionRecord) -> bool {
    usable_name(s.name.as_deref().unwrap_or(""))
}

fn prompt_title(prompt: &str) -> String {
    String::from_utf16_lossy(&normalize_generated_thread_title(prompt, "").0)
}

// Compare against the original snapshot in the write itself. A manual rename,
// archive or another title request can win while the provider is running.
fn save_auto_title(
    db: &rusqlite::Connection,
    state: &SessionRoutes,
    owner: &str,
    session: SessionRecord,
    name: &str,
    now: &str,
) -> Result<(SessionRecord, bool), Error> {
    let saved = !user_named(&session) && usable_name(name) && db.execute(
        "UPDATE sessions SET name=?1 WHERE id=?2 AND user_id=?3 AND status='active' AND name IS ?4",
        rusqlite::params![name, session.id, owner, session.name],
    )? == 1;
    let updated = SessionService::new(db)
        .get(&session.id, Some(owner))?
        .unwrap_or(session);
    if saved {
        state.event(
            owner,
            "chat.updated",
            json!({"projectId":updated.project_id,"session":updated,"autoTitle":true}),
            now,
        );
    }
    Ok((updated, saved))
}

async fn title(state: Arc<SessionRoutes>, user: AuthUser, id: String, body: Value) -> Response {
    let prompt = crate::text::js_trim(body["prompt"].as_str().unwrap_or("")).to_string();
    if prompt.is_empty() {
        return response(
            400,
            json!({"error":"VALIDATION_ERROR","details":"prompt is required"}),
        );
    }
    let owner = user.id.clone();
    let key = id.clone();
    let settings_enabled = state.user_settings;
    let initial = state
        .auth
        .with_database(move |db| {
            let s = SessionService::new(db).get(&key, Some(&owner))?;
            let settings = if s.as_ref().is_some_and(|s| !user_named(s)) && settings_enabled {
                Some(UserService::new(db).get_settings(&owner)?)
            } else {
                None
            };
            Ok((s, settings))
        })
        .await;
    let (session, settings) = match initial {
        Ok((Some(s), settings)) => (s, settings),
        Ok(_) => return missing("Session"),
        Err(e) => return auth::database_failure(&e),
    };
    if user_named(&session) || session.status.as_deref() != Some("active") {
        return response(200, json!({"session":session,"generated":false}));
    }
    let model = value_string(&body, "model");
    let (name, generated) = match state
        .runtime
        .title(TitleRequest {
            owner: user.id.clone(),
            session: id.clone(),
            provider: body["provider"]
                .as_str()
                .map(crate::text::js_trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            prompt: prompt.clone(),
            model: model.clone(),
            settings,
        })
        .await
    {
        Ok(title) if usable_name(&title) => (title, true),
        Ok(_) => (prompt_title(&prompt), false),
        Err(e) => {
            state.runtime.title_warning(&id, model.as_deref(), &e);
            (prompt_title(&prompt), false)
        }
    };
    let worker = state.clone();
    match state
        .auth
        .with_database(move |db| {
            let now = now(db, &worker)?;
            let (updated, saved) = save_auto_title(db, &worker, &user.id, session, &name, &now)?;
            Ok(response(
                200,
                json!({"session":updated,"generated":generated && saved}),
            ))
        })
        .await
    {
        Ok(r) => r,
        Err(e) => session_error(&e),
    }
}

fn session_error(error: &Error) -> Response {
    use crate::db::worker::DatabaseError;
    let cause = match error.downcast_ref::<DatabaseError>() {
        Some(DatabaseError::Operation(cause)) => cause.as_ref(),
        _ => return auth::database_failure(error),
    };
    if let Some(rusqlite::Error::SqliteFailure(code, Some(message))) =
        cause.downcast_ref::<rusqlite::Error>()
    {
        let name = match code.extended_code {
            rusqlite::ffi::SQLITE_CONSTRAINT_TRIGGER => "SQLITE_CONSTRAINT_TRIGGER",
            rusqlite::ffi::SQLITE_CONSTRAINT_PRIMARYKEY => "SQLITE_CONSTRAINT_PRIMARYKEY",
            rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE => "SQLITE_CONSTRAINT_UNIQUE",
            rusqlite::ffi::SQLITE_CONSTRAINT_NOTNULL => "SQLITE_CONSTRAINT_NOTNULL",
            rusqlite::ffi::SQLITE_CONSTRAINT_FOREIGNKEY => "SQLITE_CONSTRAINT_FOREIGNKEY",
            rusqlite::ffi::SQLITE_ERROR => "SQLITE_ERROR",
            _ => return auth::internal_error(),
        };
        return response(
            500,
            json!({"statusCode":500,"code":name,"error":"Internal Server Error","message":message}),
        );
    }
    auth::database_failure(error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::contracts::RuntimeMode;

    #[test]
    fn requested_chat_runtime_mode_prefers_nested_chat_and_supports_top_level() {
        assert_eq!(
            requested_chat_runtime_mode(&json!({"chat": {"runtimeMode": "full-access"}})),
            Some("full-access")
        );
        assert_eq!(
            requested_chat_runtime_mode(&json!({"chat": {"runtimeMode": "supervised"}})),
            Some("supervised")
        );
        assert_eq!(
            requested_chat_runtime_mode(&json!({"runtimeMode": "full-access"})),
            Some("full-access")
        );
        assert_eq!(
            requested_chat_runtime_mode(
                &json!({"chat": {"runtimeMode": 123}, "runtimeMode": "full-access"})
            ),
            None
        );
        assert_eq!(requested_chat_runtime_mode(&json!({})), None);
    }

    #[test]
    fn runtime_mode_write_session_parses_patch_state_updates() {
        assert_eq!(
            runtime_mode_write_session(
                &Method::PATCH,
                "/api/sessions/sess-1/state",
                &json!({"chat.providerRuntimeMode": "full-access"})
            ),
            Some(("sess-1".into(), RuntimeMode::FullAccess))
        );
        assert_eq!(
            runtime_mode_write_session(
                &Method::PATCH,
                "/api/sessions/sess-1/state",
                &json!({"chat.providerRuntimeMode": "supervised"})
            ),
            Some(("sess-1".into(), RuntimeMode::Supervised))
        );
        assert_eq!(
            runtime_mode_write_session(
                &Method::PATCH,
                "/api/sessions/sess-1/state",
                &json!({"chat.providerRuntimeMode": "unknown"})
            ),
            None
        );
        assert_eq!(
            runtime_mode_write_session(
                &Method::GET,
                "/api/sessions/sess-1/state",
                &json!({"chat.providerRuntimeMode": "full-access"})
            ),
            None
        );
    }
}
