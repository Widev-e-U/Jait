//! Native port of `packages/gateway/src/routes/floorplan.ts`.
//!
//! The floorplan feature builds an interactive architecture map of a project and
//! serves a viewer for it. Two surfaces live here:
//!
//! * The panel API (`/api/floorplan/*`): status, scan/build/refresh, the flow and
//!   health stores, export, plan undo and the ask bar.
//! * The map's own API (`/api/floorplan/api/*`): the same set the built page
//!   calls, plus `status`, `cancel`, `events` and the cloud hooks the upstream
//!   viewer probes. The page reaches us through the shim that
//!   `FloorplanService::page_html` injects, which points every relative `/api`
//!   call at `/api/floorplan/api`.
//!
//! Map generation still runs the vendored skill's Node scripts; everything a
//! request touches here is native.

use std::{
    collections::HashMap,
    convert::Infallible,
    path::PathBuf,
    sync::{Arc, Mutex as StdMutex, Weak},
    time::{Duration, SystemTime},
};

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{Path as UrlPath, RawQuery, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use futures_util::stream::{self, Stream, StreamExt};
use serde_json::{Value, json};
use tokio::sync::{Mutex, mpsc};

use super::auth::{self, AuthState};
use crate::execution::process_runner::ProcessCancellation;
use crate::services::floorplan::{
    FloorplanScriptRun, FloorplanService, iso8601, resolve_project_root,
};
use crate::services::jait_llm::{
    JaitLlmConfig, ResolveJaitLlmOptions, call_jait_llm_completion, resolve_jait_llm_config,
};
use crate::services::jait_models::JaitBackend;
use crate::services::users::UserService;

/// Where the built page is told to send its API calls.
/// Node leaves the viewer shim model label at its default.
const VIEWER_MODEL: &str = "Jait";
const VIEWER_API_BASE: &str = "/api/floorplan/api";
const ASK_MAX_TOKENS: u32 = 900;
const ASK_TEMPERATURE: f64 = 0.2;
const KEEPALIVE: Duration = Duration::from_secs(25);
/// Bodies here are small JSON objects: a question, a flow, an id.
const MAX_BODY_BYTES: usize = 1024 * 1024;

type FlowWriteLocks = Arc<StdMutex<HashMap<PathBuf, Weak<Mutex<()>>>>>;

#[derive(Clone)]
pub struct FloorplanRoutes {
    pub auth: AuthState,
    pub service: Arc<FloorplanService>,
    flow_write_locks: FlowWriteLocks,
    /// The running ask stream, so `/api/cancel` can stop it.
    asking: Arc<Mutex<Option<ProcessCancellation>>>,
    /// Where `floorplan.update` goes, when the composition root wires a hub.
    ws_hub: Option<std::sync::Arc<std::sync::Mutex<Option<std::sync::Arc<crate::ws::WsHub>>>>>,
}

impl FloorplanRoutes {
    pub fn new(auth: AuthState, service: Arc<FloorplanService>) -> Self {
        Self {
            flow_write_locks: FlowWriteLocks::default(),
            asking: Arc::new(Mutex::new(None)),
            ws_hub: None,
            auth,
            service,
        }
    }

    fn flow_write_lock(&self, root: &std::path::Path) -> Arc<Mutex<()>> {
        let mut locks = self
            .flow_write_locks
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(lock) = locks.get(root).and_then(Weak::upgrade) {
            return lock;
        }
        locks.retain(|_, lock| lock.strong_count() > 0);
        let lock = Arc::new(Mutex::new(()));
        locks.insert(root.to_path_buf(), Arc::downgrade(&lock));
        lock
    }

    /// Attach the websocket hub so pipeline runs can tell the chat to refresh.
    pub fn with_ws_hub(
        mut self,
        hub: std::sync::Arc<std::sync::Mutex<Option<std::sync::Arc<crate::ws::WsHub>>>>,
    ) -> Self {
        self.ws_hub = Some(hub);
        self
    }

    pub fn router(self) -> Router {
        Router::new()
            .route("/api/floorplan", get(status))
            .route("/api/floorplan/scan", post(scan))
            .route("/api/floorplan/build", post(build))
            .route("/api/floorplan/refresh", post(refresh))
            .route("/api/floorplan/page", get(page))
            .route(
                "/api/floorplan/api/flows",
                get(flows).post(save_flow).delete(delete_flow),
            )
            .route("/api/floorplan/api/health", get(health))
            .route(
                "/api/floorplan/api/health/dismissed",
                get(dismissed)
                    .route_layer(axum::middleware::map_response(private_dismissed_response))
                    .post(save_dismissal)
                    .delete(delete_dismissal),
            )
            .route("/api/floorplan/api/status", get(viewer_status))
            .route("/api/floorplan/api/cancel", post(cancel))
            .route("/api/floorplan/api/export", post(export))
            .route("/api/floorplan/api/ask", post(ask))
            .route("/api/floorplan/api/events", get(events))
            .route("/api/floorplan/api/cloud/prompt", get(cloud_prompt))
            .route("/api/floorplan/api/cloud/{action}", post(cloud_action))
            .route("/api/floorplan/api/plan/undo", post(plan_undo))
            .with_state(self)
    }
}

async fn status(
    State(state): State<FloorplanRoutes>,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
) -> Response {
    if let Err(response) = auth::require_user(&state.auth, &headers).await {
        return *response;
    }
    let Some(root) = root_from_query(query.as_deref()) else {
        return missing_project();
    };
    json_response(
        StatusCode::OK,
        state.service.status(std::path::Path::new(&root)).await,
    )
}

async fn scan(State(state): State<FloorplanRoutes>, headers: HeaderMap, body: Bytes) -> Response {
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    let body = match parse_json(&body) {
        Ok(body) => body,
        Err(response) => return response,
    };
    let Some(root) = root_from_body(&body) else {
        return missing_project();
    };
    notify_update(&state, &user.id, &root, &body, "scan");
    let root = std::path::Path::new(&root);
    let result = run_json(state.service.scan(root).await);
    json_response(
        StatusCode::OK,
        with_status(result, state.service.status(root).await),
    )
}

async fn build(State(state): State<FloorplanRoutes>, headers: HeaderMap, body: Bytes) -> Response {
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    let body = match parse_json(&body) {
        Ok(body) => body,
        Err(response) => return response,
    };
    let Some(root) = root_from_body(&body) else {
        return missing_project();
    };
    let claude_md = flag(&body, "claudeMd");
    notify_update(&state, &user.id, &root, &body, "build");
    let root = std::path::Path::new(&root);
    let result = run_json(state.service.build(root, claude_md).await);
    json_response(
        StatusCode::OK,
        with_status(result, state.service.status(root).await),
    )
}

async fn refresh(
    State(state): State<FloorplanRoutes>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    let body = match parse_json(&body) {
        Ok(body) => body,
        Err(response) => return response,
    };
    let Some(root) = root_from_body(&body) else {
        return missing_project();
    };
    let claude_md = flag(&body, "claudeMd");
    notify_update(&state, &user.id, &root, &body, "refresh");
    let root = std::path::Path::new(&root);
    let result = run_json(state.service.refresh(root, claude_md).await);
    json_response(
        StatusCode::OK,
        with_status(result, state.service.status(root).await),
    )
}

/// Node's `notify`: no hub or no `sessionId` means no broadcast.
fn notify_update(
    state: &FloorplanRoutes,
    user_id: &str,
    project_root: &str,
    body: &Value,
    phase: &str,
) {
    let Some(session_id) = body
        .get("sessionId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())
    else {
        return;
    };
    let Some(hub) = state
        .ws_hub
        .as_ref()
        .and_then(|slot| slot.lock().ok().and_then(|guard| guard.clone()))
    else {
        return;
    };
    hub.send_ui_command(
        user_id,
        Some(session_id),
        serde_json::json!({
            "command": "floorplan.update",
            "data": { "projectRoot": project_root, "phase": phase },
        }),
    );
}

/// The built map, rewritten by the shim so its relative API calls reach us.
async fn page(
    State(state): State<FloorplanRoutes>,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
) -> Response {
    let headers = viewer_headers(headers, query.as_deref());
    if let Err(response) = auth::require_user(&state.auth, &headers).await {
        return *response;
    }
    let Some(root) = root_from_query(query.as_deref()) else {
        return missing_project();
    };
    let token = bearer_token(&headers).unwrap_or_default();
    // Node never passes a model here, so the shim label stays "Jait".
    let model = VIEWER_MODEL;
    let theme = theme_from_query(query.as_deref());
    match state
        .service
        .page_html(
            std::path::Path::new(&root),
            VIEWER_API_BASE,
            &token,
            model,
            theme.as_deref(),
        )
        .await
    {
        Some(html) => html_response(html, None),
        None => json_response(
            StatusCode::NOT_FOUND,
            json!({"error": "This project has no floor plan yet. Ask Jait to map it."}),
        ),
    }
}

async fn flows(
    State(state): State<FloorplanRoutes>,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
) -> Response {
    if let Err(response) = auth::require_user(&state.auth, &headers).await {
        return *response;
    }
    let Some(root) = root_from_query(query.as_deref()) else {
        return missing_project();
    };
    json_response(
        StatusCode::OK,
        state.service.read_flows(std::path::Path::new(&root)),
    )
}

async fn save_flow(
    State(state): State<FloorplanRoutes>,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
    body: Bytes,
) -> Response {
    store_flow(state, headers, query, body, true).await
}

async fn delete_flow(
    State(state): State<FloorplanRoutes>,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
    body: Bytes,
) -> Response {
    store_flow(state, headers, query, body, false).await
}

/// Mirrors the Node handler: the project comes from the query and the flow from
/// the body. Both verbs answer with the stored list, changed or not.
async fn store_flow(
    state: FloorplanRoutes,
    headers: HeaderMap,
    query: Option<String>,
    body: Bytes,
    keep: bool,
) -> Response {
    if let Err(response) = auth::require_user(&state.auth, &headers).await {
        return *response;
    }
    let body = match parse_json(&body) {
        Ok(body) => body,
        Err(response) => return response,
    };
    let Some(root) = root_from_query(query.as_deref()) else {
        return missing_project();
    };
    let flow = body.get("flow").filter(|flow| flow.is_object());
    let id = flow
        .and_then(|flow| flow.get("id"))
        .or_else(|| body.get("id"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let root = resolve_project_root(std::path::Path::new(&root));
    let lock = state.flow_write_lock(&root).lock_owned().await;
    let mut flows: Vec<Value> = state
        .service
        .read_flows(&root)
        .get("flows")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if let Some(id) = id.as_deref() {
        flows.retain(|entry| entry.get("id").and_then(Value::as_str) != Some(id));
    }
    if keep {
        let complete = flow
            .map(|flow| {
                flow.get("id").and_then(Value::as_str).is_some()
                    && flow.get("steps").map(Value::is_array).unwrap_or(false)
            })
            .unwrap_or(false);
        if complete && let Some(flow) = flow.and_then(Value::as_object) {
            let mut record = flow.clone();
            record.insert("createdAt".into(), json!(iso8601(SystemTime::now())));
            flows.push(Value::Object(record));
        }
    }
    let next = json!({ "flows": flows });
    // Keep the lock until the filesystem write completes if the request disconnects.
    let write = tokio::spawn(async move {
        let _lock = lock;
        state.service.write_flows(&root, &next).await.map(|()| next)
    });
    match write
        .await
        .map_err(std::io::Error::other)
        .and_then(|result| result)
    {
        Ok(next) => json_response(StatusCode::OK, next),
        Err(error) => json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            json!({"error": error.to_string()}),
        ),
    }
}

async fn health(State(state): State<FloorplanRoutes>, headers: HeaderMap) -> Response {
    if let Err(response) = auth::require_user(&state.auth, &headers).await {
        return *response;
    }
    json_response(
        StatusCode::OK,
        json!({
            "cli": true,
            "engine": "jait",
            "want": "jait",
            "version": null,
            "path": null,
        }),
    )
}

async fn dismissed(
    State(state): State<FloorplanRoutes>,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
) -> Response {
    if let Err(response) = auth::require_user(&state.auth, &headers).await {
        return *response;
    }
    let Some(root) = root_from_query(query.as_deref()) else {
        return missing_project();
    };
    json_response(
        StatusCode::OK,
        json!({ "dismissed": state.service.read_dismissed(std::path::Path::new(&root)) }),
    )
}

async fn private_dismissed_response(mut response: Response) -> Response {
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("private, no-store"),
    );
    response
}

async fn save_dismissal(
    State(state): State<FloorplanRoutes>,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
    body: Bytes,
) -> Response {
    store_dismissal(state, headers, query, body, true).await
}

async fn delete_dismissal(
    State(state): State<FloorplanRoutes>,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
    body: Bytes,
) -> Response {
    store_dismissal(state, headers, query, body, false).await
}

async fn store_dismissal(
    state: FloorplanRoutes,
    headers: HeaderMap,
    query: Option<String>,
    body: Bytes,
    keep: bool,
) -> Response {
    if let Err(response) = auth::require_user(&state.auth, &headers).await {
        return *response;
    }
    let Some(root) = root_from_query(query.as_deref()) else {
        return missing_project();
    };
    let body = match parse_json(&body) {
        Ok(body) => body,
        Err(response) => return response,
    };
    let Some(id) = body.get("id").and_then(Value::as_str) else {
        return json_response(StatusCode::BAD_REQUEST, json!({"error": "id is required"}));
    };
    let root = std::path::Path::new(&root);
    let mut dismissed: Vec<Value> = state
        .service
        .read_dismissed(root)
        .into_iter()
        .filter(|entry| entry.get("id").and_then(Value::as_str) != Some(id))
        .collect();
    if keep && let Some(record) = body.as_object() {
        let mut record = record.clone();
        record.insert("at".into(), json!(iso8601(SystemTime::now())));
        dismissed.push(Value::Object(record));
    }
    if let Err(error) = state.service.write_dismissed(root, &dismissed).await {
        return json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            json!({"error": error.to_string()}),
        );
    }
    json_response(StatusCode::OK, json!({ "dismissed": dismissed }))
}

async fn viewer_status(State(state): State<FloorplanRoutes>, headers: HeaderMap) -> Response {
    if let Err(response) = auth::require_user(&state.auth, &headers).await {
        return *response;
    }
    json_response(
        StatusCode::OK,
        json!({"engine": "jait", "asking": true, "change": false}),
    )
}

async fn cancel(State(state): State<FloorplanRoutes>, headers: HeaderMap) -> Response {
    if let Err(response) = auth::require_user(&state.auth, &headers).await {
        return *response;
    }
    if let Some(running) = state.asking.lock().await.as_ref() {
        running.cancel();
    }
    json_response(StatusCode::OK, json!({"ok": true}))
}

async fn export(
    State(state): State<FloorplanRoutes>,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
    body: Bytes,
) -> Response {
    if let Err(response) = auth::require_user(&state.auth, &headers).await {
        return *response;
    }
    let Some(root) = root_from_query(query.as_deref()) else {
        return missing_project();
    };
    let body = match parse_json(&body) {
        Ok(body) => body,
        Err(response) => return response,
    };
    let include: Vec<String> = body
        .get("include")
        .and_then(Value::as_array)
        .map(|values| {
            values
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let flows: Vec<Value> = body
        .get("flows")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    match state
        .service
        .export_page(std::path::Path::new(&root), &include, &flows)
        .await
    {
        Some(page) => html_response(page.html, Some(page.file_name)),
        None => json_response(
            StatusCode::CONFLICT,
            json!({"error": "The map has not been built yet, so there is nothing to export."}),
        ),
    }
}

/// The ask bar: answer a question about the map, streamed.
async fn ask(
    State(state): State<FloorplanRoutes>,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
    body: Bytes,
) -> Response {
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    let Some(root) = root_from_query(query.as_deref()) else {
        return missing_project();
    };
    let body = match parse_json(&body) {
        Ok(body) => body,
        Err(response) => return response,
    };
    let question = body
        .get("question")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string();
    if question.is_empty() {
        return json_response(
            StatusCode::BAD_REQUEST,
            json!({"error": "question is required"}),
        );
    }
    let mode = body
        .get("mode")
        .and_then(Value::as_str)
        .unwrap_or("ask")
        .to_string();
    let history: Vec<Value> = body
        .get("history")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let (tx, rx) = mpsc::channel::<Result<String, Infallible>>(32);
    tokio::spawn(run_ask(state, user.id, root, question, mode, history, tx));
    sse_response(stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|event| (event, rx))
    }))
}

/// Plan changes edit the project, so they belong in chat, not the viewer.
const CHANGE_IN_CHAT: &str = "Planning a change edits the project, so it runs in Jait chat. Ask there and the map is \
     rebuilt for you.";
const NO_MAP_YET: &str = "This project has no floor plan yet. Ask Jait to map it first.";
const ANSWER_SYSTEM_PROMPT: &str = "You answer questions about a codebase using only the supplied \
map overview.
Reply with JSON and nothing else, shaped like:
{\"title\":\"short title\",\"answer\":\"markdown answer\",\"items\":[\"map ids you \
referenced\"],\"followups\":[\"one or two short follow-up questions\"]}
Keep the answer under 150 words, plain and concrete. Reference map ids in double brackets, for \
example [[module:gateway]].
If the map does not contain the answer, say so plainly rather than guessing.";

async fn run_ask(
    state: FloorplanRoutes,
    user_id: String,
    root: String,
    question: String,
    mode: String,
    history: Vec<Value>,
    tx: mpsc::Sender<Result<String, Infallible>>,
) {
    let send = |event: &'static str, data: Value| {
        let tx = tx.clone();
        async move {
            let _ = tx
                .send(Ok(format!("event: {event}\ndata: {data}\n\n")))
                .await;
        }
    };

    if mode == "change" {
        send(
            "failure",
            json!({"code": "cli_error", "message": CHANGE_IN_CHAT}),
        )
        .await;
        return;
    }
    let has_map = state
        .service
        .status(std::path::Path::new(&root))
        .await
        .get("hasMap")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if !has_map {
        send(
            "failure",
            json!({"code": "cli_error", "message": NO_MAP_YET}),
        )
        .await;
        return;
    }

    send("progress", json!({"text": "Reading the map"})).await;
    let overview = state
        .service
        .query(std::path::Path::new(&root), "overview", &[])
        .await;
    send("progress", json!({"text": "Thinking"})).await;

    let llm = match resolve_llm(&state.auth, &user_id).await {
        Ok(llm) => llm,
        Err(message) => {
            send("failure", json!({"code": "cli_error", "message": message})).await;
            return;
        }
    };

    // The overview rides in the question, as the viewer's own prompt does.
    let mut messages: Vec<Value> = vec![
        json!({"role": "system", "content": ANSWER_SYSTEM_PROMPT}),
        json!({
            "role": "user",
            "content": format!("Map overview:\n{overview}\n\nQuestion: {question}"),
        }),
    ];
    for turn in history.iter().rev().take(4).rev() {
        let role = turn.get("role").and_then(Value::as_str).unwrap_or("user");
        let content = turn
            .get("content")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if content.is_empty() {
            continue;
        }
        messages.push(json!({ "role": role, "content": content }));
    }

    let cancellation = ProcessCancellation::default();
    *state.asking.lock().await = Some(cancellation.clone());
    let answer = tokio::select! {
        result = call_jait_llm_completion(
            &llm,
            messages,
            Some(ASK_MAX_TOKENS),
            Some(ASK_TEMPERATURE),
            "floorplan",
            &cancellation,
        ) => result,
        _ = async {
            loop {
                tokio::time::sleep(Duration::from_millis(120)).await;
                if cancellation.is_cancelled() { break; }
            }
        } => Err("cancelled".to_string()),
    };
    *state.asking.lock().await = None;

    match answer {
        Ok(text) => send("answer", normalise_answer(&text, &question)).await,
        Err(message) if message == "cancelled" => {
            send(
                "failure",
                json!({"code": "cli_error", "message": "cancelled", "cancelled": true}),
            )
            .await;
        }
        Err(message) => {
            let message = if message.trim().is_empty() {
                "The map could not answer that.".to_string()
            } else {
                message
            };
            send("failure", json!({"code": "cli_error", "message": message})).await;
        }
    }
}

async fn resolve_llm(
    auth_state: &AuthState,
    user_id: &str,
) -> Result<crate::services::jait_llm::ResolvedJaitLlmConfig, String> {
    let user_id = user_id.to_string();
    let settings = auth_state
        .worker()
        .run(move |db| Ok(UserService::new(db).get_settings(&user_id)?))
        .await
        .map_err(|_| "Settings are unavailable".to_string())?;
    let api_keys: HashMap<String, String> = settings.api_keys.into_iter().collect();
    let config = JaitLlmConfig::from_environment();
    // A user backend wins unless it is plain `openai`, which is the default.
    // Node: userBackend && userBackend !== "openai" ? userBackend : config.llmProvider.
    let configured = crate::app_config::load();
    let backend = settings.jait_backend.trim();
    let backend = if backend.is_empty() || backend == "openai" {
        configured.llm_provider.as_str().to_string()
    } else {
        backend.to_string()
    };
    resolve_jait_llm_config(ResolveJaitLlmOptions {
        config: &config,
        api_keys: &api_keys,
        requested_model: settings.selected_model.as_deref().map(str::trim),
        jait_backend: JaitBackend::parse(&backend),
        strict_model: false,
    })
    .map_err(|error| error.to_string())
}

/// The upstream viewer polls its cloud hooks; this build answers them itself.
async fn cloud_prompt(State(state): State<FloorplanRoutes>, headers: HeaderMap) -> Response {
    if let Err(response) = auth::require_user(&state.auth, &headers).await {
        return *response;
    }
    json_response(StatusCode::OK, json!({"show": false}))
}

async fn cloud_action(
    State(state): State<FloorplanRoutes>,
    headers: HeaderMap,
    UrlPath(action): UrlPath<String>,
) -> Response {
    if let Err(response) = auth::require_user(&state.auth, &headers).await {
        return *response;
    }
    let _ = action;
    json_response(
        StatusCode::OK,
        json!({
            "show": false,
            "ok": false,
            "error": "Planning changes runs in Jait chat, not in the map viewer.",
        }),
    )
}

async fn plan_undo(
    State(state): State<FloorplanRoutes>,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
) -> Response {
    if let Err(response) = auth::require_user(&state.auth, &headers).await {
        return *response;
    }
    let Some(root) = root_from_query(query.as_deref()) else {
        return missing_project();
    };
    let root = std::path::Path::new(&root);
    if !state.service.undo_plan(root).await {
        return json_response(
            StatusCode::CONFLICT,
            json!({"ok": false, "error": "There is no earlier plan to restore."}),
        );
    }
    let result = run_json(state.service.build(root, false).await);
    json_response(
        StatusCode::OK,
        json!({
            "ok": result.get("ok").cloned().unwrap_or_else(|| json!(false)),
            "output": result.get("output").cloned().unwrap_or_else(|| json!([])),
        }),
    )
}

/// Keeps the viewer's event stream open; it reconnects on its own otherwise.
async fn events(State(state): State<FloorplanRoutes>, headers: HeaderMap) -> Response {
    if let Err(response) = auth::require_user(&state.auth, &headers).await {
        return *response;
    }
    let ready = vec![Ok::<String, Infallible>(
        "event: ready\ndata: {}\n\n".to_string(),
    )];
    let keepalive = stream::unfold((), |_| async {
        tokio::time::sleep(KEEPALIVE).await;
        Some((Ok::<String, Infallible>(": keep-alive\n\n".to_string()), ()))
    });
    sse_response(stream::iter(ready).chain(keepalive))
}

fn parse_json(body: &Bytes) -> Result<Value, Response> {
    if body.is_empty() {
        return Ok(json!({}));
    }
    if body.len() > MAX_BODY_BYTES {
        return Err(json_response(
            StatusCode::PAYLOAD_TOO_LARGE,
            json!({"error": "request body is too large"}),
        ));
    }
    serde_json::from_slice(body).map_err(|_| {
        json_response(
            StatusCode::BAD_REQUEST,
            json!({"error": "request body must be a JSON object"}),
        )
    })
}

/// The viewer's embed theme (`?theme=dark|light` from Jait's web app); anything else is absent.
fn theme_from_query(query: Option<&str>) -> Option<String> {
    query_param(query, "theme").filter(|theme| theme == "dark" || theme == "light")
}

fn root_from_query(query: Option<&str>) -> Option<String> {
    query_param(query, "projectRoot")
        .map(|root| root.trim().to_string())
        .filter(|root| !root.is_empty())
}

/// One named query parameter, percent-decoded; empty values count as absent.
fn query_param(query: Option<&str>, wanted: &str) -> Option<String> {
    let query = query?;
    for pair in query.split('&') {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        if key == wanted {
            let value = percent_decode(value);
            if !value.is_empty() {
                return Some(value);
            }
        }
    }
    None
}

/// The viewer runs in an iframe, so its token can arrive as a query parameter.
fn viewer_headers(mut headers: HeaderMap, query: Option<&str>) -> HeaderMap {
    if bearer_token(&headers).is_none()
        && let Some(token) = query_param(query, "token")
        && let Ok(value) = header::HeaderValue::from_str(&format!("Bearer {token}"))
    {
        headers.insert(header::AUTHORIZATION, value);
    }
    headers
}

fn root_from_body(body: &Value) -> Option<String> {
    body.get("projectRoot")
        .and_then(Value::as_str)
        .map(|root| root.trim().to_string())
        .filter(|root| !root.is_empty())
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => {
                out.push(b' ');
                index += 1;
            }
            b'%' if index + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[index + 1..index + 3]).ok();
                match hex.and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
                    Some(byte) => {
                        out.push(byte);
                        index += 3;
                    }
                    None => {
                        out.push(b'%');
                        index += 1;
                    }
                }
            }
            byte => {
                out.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn flag(body: &Value, key: &str) -> bool {
    body.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn missing_project() -> Response {
    json_response(
        StatusCode::BAD_REQUEST,
        json!({"error": "projectRoot is required"}),
    )
}

fn json_response(status: StatusCode, body: Value) -> Response {
    (status, axum::Json(body)).into_response()
}

fn bearer_token(headers: &HeaderMap) -> Option<String> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let token = value
        .strip_prefix("Bearer ")
        .or_else(|| value.strip_prefix("bearer "))?;
    Some(token.trim().to_string()).filter(|token| !token.is_empty())
}

fn html_response(html: String, file_name: Option<String>) -> Response {
    let mut response = (StatusCode::OK, html).into_response();
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static("text/html; charset=utf-8"),
    );
    headers.insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    if let Some(file_name) = file_name
        && let Ok(value) =
            header::HeaderValue::from_str(&format!("attachment; filename=\"{file_name}\""))
    {
        headers.insert(header::CONTENT_DISPOSITION, value);
    }
    response
}

fn sse_response<S>(stream: S) -> Response
where
    S: Stream<Item = Result<String, Infallible>> + Send + 'static,
{
    let mut response = (StatusCode::OK, Body::from_stream(stream)).into_response();
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static("text/event-stream; charset=utf-8"),
    );
    headers.insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    headers.insert(
        header::CONNECTION,
        header::HeaderValue::from_static("keep-alive"),
    );
    headers.insert(
        header::HeaderName::from_static("x-accel-buffering"),
        header::HeaderValue::from_static("no"),
    );
    response
}

/// Node answers scan/build/refresh with the run plus the fresh status.
fn with_status(mut result: Value, status: Value) -> Value {
    if let Value::Object(map) = &mut result {
        map.insert("status".into(), status);
    }
    result
}

fn run_json(run: FloorplanScriptRun) -> Value {
    serde_json::to_value(run).unwrap_or_else(|_| json!({"ok": false, "output": []}))
}

/// The viewer reads `title`, `answer`, `items`, `steps` and `followups`, so an
/// answer is always that object, even when the model replies with prose.
fn normalise_answer(raw: &str, question: &str) -> Value {
    let text = strip_code_fence(raw);
    let parsed = serde_json::from_str::<Value>(&text).ok();
    let object = parsed.as_ref().and_then(Value::as_object);
    let answer = match object.and_then(|map| map.get("answer")) {
        Some(Value::String(answer)) if !answer.trim().is_empty() => answer.trim().to_string(),
        Some(Value::Array(lines)) => lines
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join("\n"),
        Some(Value::String(_)) | Some(_) => text.clone(),
        None => text.clone(),
    };
    let title = object
        .and_then(|map| map.get("title"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|title| !title.is_empty())
        .unwrap_or("Answer")
        .to_string();
    json!({
        "title": title,
        "answer": answer,
        "items": answer_strings(object, "items"),
        "steps": answer_strings(object, "steps"),
        "followups": answer_strings(object, "followups"),
        "question": question,
    })
}

fn answer_strings(object: Option<&serde_json::Map<String, Value>>, key: &str) -> Vec<Value> {
    object
        .and_then(|map| map.get(key))
        .and_then(Value::as_array)
        .map(|values| {
            values
                .iter()
                .filter_map(Value::as_str)
                .map(|value| json!(value.trim()))
                .filter(|value| value.as_str().map(str::is_empty) == Some(false))
                .collect()
        })
        .unwrap_or_default()
}

/// Models sometimes wrap their JSON in a fence, with or without a newline.
fn strip_code_fence(value: &str) -> String {
    let value = value.trim();
    let value = match value.strip_prefix("```") {
        Some(rest)
            if rest
                .get(..4)
                .is_some_and(|tag| tag.eq_ignore_ascii_case("json")) =>
        {
            &rest[4..]
        }
        Some(rest) => rest,
        None => value,
    };
    value
        .strip_suffix("```")
        .unwrap_or(value)
        .trim()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_root_is_read_from_the_query() {
        assert_eq!(
            root_from_query(Some("projectRoot=%2Fhome%2Fjakob%2Fjait&x=1")).as_deref(),
            Some("/home/jakob/jait")
        );
        assert_eq!(root_from_query(Some("projectRoot=")), None);
        assert_eq!(root_from_query(None), None);
        // Node trims the value before validating, so blanks are "missing".
        assert_eq!(
            root_from_query(Some("projectRoot=%20%2Ftmp%2Fp%20")).as_deref(),
            Some("/tmp/p")
        );
        assert_eq!(root_from_query(Some("projectRoot=%20%20")), None);
    }

    #[test]
    fn embed_theme_is_read_from_the_query() {
        assert_eq!(
            theme_from_query(Some("theme=dark&x=1")).as_deref(),
            Some("dark")
        );
        assert_eq!(
            theme_from_query(Some("theme=light")).as_deref(),
            Some("light")
        );
        assert_eq!(theme_from_query(Some("theme=auto")), None);
        assert_eq!(theme_from_query(Some("theme=")), None);
        assert_eq!(theme_from_query(None), None);
    }

    #[test]
    fn project_root_is_read_from_the_body() {
        assert_eq!(
            root_from_body(&json!({"projectRoot": "/tmp/p"})).as_deref(),
            Some("/tmp/p")
        );
        assert_eq!(root_from_body(&json!({"projectRoot": ""})), None);
        assert_eq!(root_from_body(&json!({})), None);
        assert_eq!(
            root_from_body(&json!({"projectRoot": "  /tmp/p "})).as_deref(),
            Some("/tmp/p")
        );
        assert_eq!(root_from_body(&json!({"projectRoot": "   "})), None);
    }

    #[test]
    fn missing_project_is_a_bad_request() {
        assert_eq!(missing_project().status(), StatusCode::BAD_REQUEST);
    }

    #[test]
    fn fenced_answers_lose_their_fence() {
        assert_eq!(strip_code_fence("```json\n{\"a\":1}\n```"), "{\"a\":1}");
        assert_eq!(strip_code_fence("```json {\"a\":1} ```"), "{\"a\":1}");
        assert_eq!(strip_code_fence("plain"), "plain");
    }

    #[test]
    fn object_answers_keep_every_field_the_viewer_reads() {
        let answer = normalise_answer(
            "{\"title\":\"Gateway\",\"answer\":\" hello \",\"items\":[\"module:gateway\",\" \"],\"followups\":[\"why?\"]}",
            "what is this?",
        );
        assert_eq!(answer["title"], json!("Gateway"));
        assert_eq!(answer["answer"], json!("hello"));
        assert_eq!(answer["items"], json!(["module:gateway"]));
        assert_eq!(answer["steps"], json!([]));
        assert_eq!(answer["followups"], json!(["why?"]));
        assert_eq!(answer["question"], json!("what is this?"));
    }

    #[test]
    fn prose_and_fenced_answers_still_shape_into_an_object() {
        let prose = normalise_answer("  just prose ", "q");
        assert_eq!(prose["title"], json!("Answer"));
        assert_eq!(prose["answer"], json!("just prose"));

        let fenced = normalise_answer("```json\n{\"answer\":\"fenced\"}\n```", "q");
        assert_eq!(fenced["answer"], json!("fenced"));
    }

    #[test]
    fn array_answers_join_their_lines() {
        let answer = normalise_answer("{\"answer\":[\"one\",\"two\"]}", "q");
        assert_eq!(answer["answer"], json!("one\ntwo"));
    }

    #[test]
    fn empty_bodies_parse_as_an_object() {
        assert!(parse_json(&Bytes::new()).unwrap().is_object());
        assert_eq!(
            parse_json(&Bytes::from_static(b"{")).unwrap_err().status(),
            StatusCode::BAD_REQUEST
        );
    }

    #[test]
    fn bearer_tokens_are_stripped() {
        let mut headers = HeaderMap::new();
        headers.insert(header::AUTHORIZATION, "Bearer abc".parse().unwrap());
        assert_eq!(bearer_token(&headers).as_deref(), Some("abc"));
        assert_eq!(bearer_token(&HeaderMap::new()), None);
    }

    #[test]
    fn flags_are_booleans_only() {
        assert!(flag(&json!({"claudeMd": true}), "claudeMd"));
        assert!(!flag(&json!({"claudeMd": "yes"}), "claudeMd"));
        assert!(!flag(&json!({}), "claudeMd"));
    }
}
