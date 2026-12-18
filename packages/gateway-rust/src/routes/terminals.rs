//! Native port of `packages/gateway/src/routes/terminals.ts`.
//!
//! The HTTP layer owns authorization, request validation, response shaping and
//! the `/execute` output post-processing. Process control (PTY allocation, the
//! byte stream, prompt detection and command framing) lives behind
//! [`TerminalControl`] / [`TerminalHandle`], so this module never fabricates
//! terminal output, never bypasses the surface registry and never weakens an
//! ownership check.
//!
//! Routes:
//! - `GET    /api/terminals`                 list terminal surfaces owned by the caller
//! - `POST   /api/terminals`                 create a terminal surface
//! - `GET    /api/terminals/shells`          available shells
//! - `GET    /api/terminals/{id}`            snapshot
//! - `POST   /api/terminals/{id}/write`      write stdin
//! - `POST   /api/terminals/{id}/resize`     resize the PTY
//! - `POST   /api/terminals/{id}/execute`    run a command and capture output
//! - `DELETE /api/terminals/{id}`            stop the terminal
use super::auth::{self, AuthState};
use crate::db::identifiers::uuidv7;
use crate::execution::command_timeout::resolve_command_timeout_ms;
use crate::security::http_auth::AuthUser;
use crate::services::audit::{AuditEntry, AuditWriter};
use crate::surfaces::registry::{SurfaceRef, SurfaceRegistry};
use axum::{
    Router,
    extract::{Path, Request, State},
    routing::{get, post},
};
mod paired;
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex},
};

/// Surface kind used by every route in this module.
pub const TERMINAL_KIND: &str = "terminal";
/// Session used when the caller does not ask for one.
pub const DEFAULT_SESSION_ID: &str = "default";
/// Default PTY width, matching the TS handler.
pub const DEFAULT_COLS: u16 = 120;
/// Default PTY height, matching the TS handler.
pub const DEFAULT_ROWS: u16 = 30;
/// Maximum number of characters returned by `/execute`.
pub const MAX_OUTPUT_CHARS: usize = 200_000;
/// Prefix prepended to truncated command output.
pub const TRUNCATION_NOTICE: &str = "…(truncated)\n";
/// Placeholder returned when a command produced no output.
pub const NO_OUTPUT: &str = "(no output)";
/// Prefix of the synthetic exit marker printed after a command.
pub const EXIT_MARKER_PREFIX: &str = "__JAIT_EXIT__";
/// Details used when a terminal id is unknown.
pub const TERMINAL_NOT_FOUND_DETAILS: &str = "Terminal not found";

pub type ControlFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Everything the control plane needs to attach a PTY for a new terminal.
pub struct TerminalSpawn<'a> {
    pub id: &'a str,
    /// The adapter must register its surface with this token before returning success.
    pub reservation: &'a Arc<()>,
    pub session_id: &'a str,
    pub project_root: &'a str,
    pub cols: u16,
    pub rows: u16,
    pub shell: Option<&'a str>,
    pub node_id: &'a str,
}

/// A single command run against an attached terminal.
pub struct TerminalRun<'a> {
    pub command: &'a str,
    /// Synthetic marker the runtime must echo after the command finishes.
    pub marker: &'a str,
    /// Resolved timeout in milliseconds (1h default, 24h cap).
    pub timeout_ms: f64,
}

/// One selectable shell reported by `GET /api/terminals/shells`.
///
/// Mirrors the reference `{ shell, label }` pair: `shell` is the executable to
/// spawn and `label` is the short name shown to the user.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct TerminalShell {
    pub shell: String,
    pub label: String,
}

impl TerminalShell {
    pub fn new(shell: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            shell: shell.into(),
            label: label.into(),
        }
    }
}

/// Raw result of [`TerminalRun`]; the route layer does the cleanup.
pub struct TerminalRunOutcome {
    pub raw_output: String,
    pub exit_code: Option<i64>,
    pub timed_out: bool,
}

/// One read of a terminal's byte stream: the bytes at or after the requested offset, the
/// offset to resume from, and whether the process has ended (with its exit code when known).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TerminalOutput {
    pub next: usize,
    pub bytes: Vec<u8>,
    pub closed: bool,
    pub exit_code: Option<i32>,
}

/// Attached, writable terminal.
pub trait TerminalHandle: Send + Sync {
    fn write(&self, data: &str) -> Result<(), String>;
    fn resize(&self, cols: u16, rows: u16);
    /// Record explicit use, such as a client's authorized output replay.
    fn touch(&self) {}
    /// Active commands and handles without an activity clock report no idle duration.
    fn idle_for(&self, _now: std::time::Instant) -> Option<std::time::Duration> {
        None
    }
    fn run(
        &self,
        request: TerminalRun<'_>,
    ) -> ControlFuture<'_, Result<TerminalRunOutcome, String>>;
    /// Output at or after the absolute byte offset `from`. A handle without an output
    /// source reports no bytes and stays open.
    fn output_since(&self, from: usize) -> TerminalOutput {
        TerminalOutput {
            next: from,
            ..TerminalOutput::default()
        }
    }
    /// Stop the command running in the foreground. The default sends Ctrl+C.
    fn interrupt(&self) -> Result<(), String> {
        self.write("\u{3}")
    }
    /// Wait until an interrupt's process-tree teardown has finished.
    ///
    /// `interrupt` stays non-blocking so a user's Ctrl+C returns at once, which
    /// means the descendants it kills die a grace period later. A caller that
    /// must not leave descendants behind — a cancelled command, or shutdown —
    /// blocks here instead. Bounded by the interrupt grace.
    fn settle(&self) {}
    /// Wait for teardown on the terminal's own host before releasing a command claim.
    fn cancel_run(self: Arc<Self>) -> ControlFuture<'static, Result<(), String>>
    where
        Self: 'static,
    {
        Box::pin(async move {
            tokio::task::spawn_blocking(move || {
                let result = self.interrupt();
                self.settle();
                result
            })
            .await
            .map_err(|error| error.to_string())?
        })
    }
}

/// Process-control plane. Implementations are expected to register a
/// terminal surface with the registry inside [`TerminalControl::spawn`] so
/// that list/get/delete see the same object the handle writes to.
pub trait TerminalControl: Send + Sync {
    fn spawn(
        &self,
        registry: &SurfaceRegistry,
        request: &TerminalSpawn<'_>,
    ) -> Result<Arc<dyn TerminalHandle>, String>;
    /// Return a handle only when it belongs to this exact surface instance.
    fn handle_for_surface(&self, surface: &SurfaceRef) -> Option<Arc<dyn TerminalHandle>>;
    fn shell_list(&self) -> Vec<TerminalShell> {
        Vec::new()
    }
    /// Owner of a remote node, or `None` when the node is unknown.
    fn node_owner(&self, node_id: &str) -> Option<String> {
        let _ = node_id;
        None
    }
}

/// Deny-by-default control plane: no terminal can be created or driven until a
/// real PTY implementation is wired in. Nothing is faked.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoTerminalControl;

impl TerminalControl for NoTerminalControl {
    fn spawn(
        &self,
        _registry: &SurfaceRegistry,
        _request: &TerminalSpawn<'_>,
    ) -> Result<Arc<dyn TerminalHandle>, String> {
        Err("Terminal runtime is not available".to_string())
    }

    fn handle_for_surface(&self, _surface: &SurfaceRef) -> Option<Arc<dyn TerminalHandle>> {
        None
    }
}

enum Lookup {
    Found(SurfaceRef),
    /// Surface exists but belongs to somebody else: TS preHandler sends a bare 404.
    Forbidden,
    /// Surface is registered but is not a terminal surface.
    NotTerminal,
    /// No such surface at all.
    Missing,
}

/// Exclusive framed-command access. Raw terminal input can still answer prompts.
pub(crate) struct TerminalCommandClaim {
    busy: Arc<Mutex<HashSet<String>>>,
    id: String,
}

impl Drop for TerminalCommandClaim {
    fn drop(&mut self) {
        if let Ok(mut busy) = self.busy.lock() {
            busy.remove(&self.id);
        }
    }
}

#[derive(Clone)]
pub struct TerminalRoutes {
    auth: AuthState,
    registry: SurfaceRegistry,
    control: Arc<dyn TerminalControl>,
    project_root: Arc<str>,
    busy: Arc<Mutex<HashSet<String>>>,
    ws_hub: Option<Arc<std::sync::Mutex<Option<Arc<crate::ws::WsHub>>>>>,
}

impl TerminalRoutes {
    pub fn new(auth: AuthState) -> Self {
        Self {
            auth,
            registry: SurfaceRegistry::default(),
            control: Arc::new(NoTerminalControl),
            project_root: Arc::from(default_project_root()),
            busy: Arc::default(),
            ws_hub: None,
        }
    }

    pub(crate) fn try_claim_command(&self, id: &str) -> Option<TerminalCommandClaim> {
        let mut busy = self.busy.lock().ok()?;
        if !busy.insert(id.to_owned()) {
            return None;
        }
        Some(TerminalCommandClaim {
            busy: self.busy.clone(),
            id: id.into(),
        })
    }

    pub fn with_ws_hub(
        mut self,
        ws_hub: Arc<std::sync::Mutex<Option<Arc<crate::ws::WsHub>>>>,
    ) -> Self {
        self.ws_hub = Some(ws_hub);
        self
    }

    pub fn with_registry(mut self, registry: SurfaceRegistry) -> Self {
        self.registry = registry;
        self
    }

    pub fn with_control(mut self, control: Arc<dyn TerminalControl>) -> Self {
        self.control = control;
        self
    }

    pub fn with_project_root(mut self, root: impl Into<Arc<str>>) -> Self {
        self.project_root = root.into();
        self
    }

    pub fn registry(&self) -> &SurfaceRegistry {
        &self.registry
    }

    /// Whether `user_id` owns the terminal `terminal_id` in the trusted registry right now.
    pub fn owns_terminal(&self, user_id: &str, terminal_id: &str) -> bool {
        matches!(self.lookup_for(user_id, terminal_id), Lookup::Found(_))
    }

    /// Attached terminal handles by registry id, for the output pump.
    pub fn terminal_handles(&self) -> Vec<(String, Arc<dyn TerminalHandle>)> {
        self.registry
            .list()
            .into_iter()
            .filter(|surface| surface.kind() == TERMINAL_KIND)
            .filter_map(|surface| {
                let handle = self.interactive_handle(&surface)?;
                Some((surface.id().to_owned(), handle))
            })
            .collect()
    }

    pub fn router(self) -> Router {
        Router::new()
            .route("/api/terminals", get(list_terminals).post(create_terminal))
            .route("/api/terminals/shells", get(terminal_shells))
            .route("/api/surfaces", get(list_surfaces))
            .route(
                "/api/terminals/{id}",
                get(get_terminal).delete(delete_terminal),
            )
            .route("/api/terminals/{id}/write", post(write_terminal))
            .route("/api/terminals/{id}/resize", post(resize_terminal))
            .route("/api/terminals/{id}/execute", post(execute_in_terminal))
            .with_state(self)
    }

    /// Spawn a terminal owned by `user_id` and register it. Callers authorize the session and the
    /// node first. The error is the `details` text of the reference `TERMINAL_ERROR` response.
    #[allow(clippy::too_many_arguments)]
    fn spawn_registered(
        &self,
        user_id: &str,
        session_id: &str,
        project_root: &str,
        cols: u16,
        rows: u16,
        shell: Option<&str>,
        node_id: &str,
    ) -> Result<(String, crate::surfaces::registry::SurfaceSnapshot), String> {
        let term_id = format!("term-{}", uuidv7());
        let Some(reservation) = self.registry.reserve_owner(&term_id, user_id) else {
            return Err("Terminal ID already in use".to_string());
        };
        let spawn = TerminalSpawn {
            id: &term_id,
            reservation: &reservation,
            session_id,
            project_root,
            cols,
            rows,
            shell,
            node_id,
        };
        if let Err(details) = self.control.spawn(&self.registry, &spawn) {
            self.registry
                .finish_reservation(&term_id, &reservation, true);
            return Err(if details.trim().is_empty() {
                "Failed to create terminal".to_string()
            } else {
                details
            });
        }
        let surface = self.registry.reserved_surface(&term_id, &reservation);
        let snapshot = match surface.as_ref().map(|surface| surface.snapshot()) {
            Some(Ok(snapshot)) => snapshot,
            Some(Err(error)) => {
                self.registry
                    .finish_reservation(&term_id, &reservation, true);
                return Err(error.to_string());
            }
            None => {
                let cleaned = self
                    .registry
                    .finish_reservation(&term_id, &reservation, true);
                return Err(if cleaned {
                    "Failed to create terminal"
                } else {
                    "Terminal registration was replaced"
                }
                .to_string());
            }
        };
        if !self
            .registry
            .finish_reservation(&term_id, &reservation, false)
        {
            return Err("Terminal registration was replaced".to_string());
        }
        Ok((term_id, snapshot))
    }

    /// Spawn a local terminal for a chat tool call. The caller has already confirmed that
    /// `user_id` owns the session and that `project_root` is that session's current root.
    pub(crate) fn spawn_for_tool(
        &self,
        user_id: &str,
        session_id: &str,
        project_root: &str,
    ) -> Result<String, String> {
        self.spawn_registered(
            user_id,
            session_id,
            project_root,
            DEFAULT_COLS,
            DEFAULT_ROWS,
            None,
            "",
        )
        .map(|(id, _)| id)
    }

    /// The attached handle of a terminal `user_id` owns right now.
    pub(crate) fn owned_handle(
        &self,
        user_id: &str,
        terminal_id: &str,
    ) -> Option<Arc<dyn TerminalHandle>> {
        match self.lookup_for(user_id, terminal_id) {
            Lookup::Found(surface) => self.control.handle_for_surface(&surface),
            _ => None,
        }
    }

    fn lookup(&self, user: &AuthUser, id: &str) -> Lookup {
        self.lookup_for(&user.id, id)
    }

    fn lookup_for(&self, user_id: &str, id: &str) -> Lookup {
        match self.registry.surface_with_owner(id) {
            Some((surface, owner)) if surface.kind() == TERMINAL_KIND => {
                if owner.as_deref() == Some(user_id) {
                    Lookup::Found(surface)
                } else {
                    Lookup::Forbidden
                }
            }
            Some(_) => Lookup::NotTerminal,
            None => Lookup::Missing,
        }
    }

    async fn audit(&self, session_id: &str, action: &'static str, inputs: Value, outputs: Value) {
        let auth = self.auth.clone();
        let session_id = session_id.to_string();
        let _ = auth
            .with_database(move |db| {
                AuditWriter::new(db)
                    .write(AuditEntry {
                        session_id: Some(session_id),
                        surface_type: Some(TERMINAL_KIND.to_string()),
                        device_id: None,
                        action_id: uuidv7().to_string(),
                        action_type: "tool".to_string(),
                        tool_name: Some(action.to_string()),
                        inputs: Some(inputs),
                        outputs: Some(outputs),
                        side_effects: None,
                        parent_action_id: None,
                        status: "success".to_string(),
                        consent_method: Some("user".to_string()),
                    })
                    .map(|_| ())
                    .map_err(|error| -> Box<dyn std::error::Error + Send + Sync> {
                        Box::new(error)
                    })
            })
            .await;
    }
}

/// WebSocket `terminal.input` / `terminal.resize` use the same owner gate as the HTTP routes:
/// the terminal must exist, be a terminal, belong to the caller and have an attached handle.
impl crate::ws::WsTerminalControl for TerminalRoutes {
    fn write(&self, user_id: &str, terminal_id: &str, data: &str) -> Result<(), String> {
        let Lookup::Found(surface) = self.lookup_for(user_id, terminal_id) else {
            return Err("terminal not found".into());
        };
        let handle = self
            .interactive_handle(&surface)
            .ok_or_else(|| "Terminal runtime is not attached".to_string())?;
        handle.write(data)
    }

    fn resize(&self, user_id: &str, terminal_id: &str, cols: u16, rows: u16) -> Result<(), String> {
        let Lookup::Found(surface) = self.lookup_for(user_id, terminal_id) else {
            return Err("terminal not found".into());
        };
        let handle = self
            .interactive_handle(&surface)
            .ok_or_else(|| "Terminal runtime is not attached".to_string())?;
        handle.resize(cols.max(1), rows.max(1));
        Ok(())
    }
}

fn default_project_root() -> String {
    std::env::current_dir()
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_else(|_| ".".to_string())
}

fn bare_not_found() -> axum::response::Response {
    auth::response(404, json!({ "error": "NOT_FOUND" }))
}

fn terminal_not_found() -> axum::response::Response {
    auth::response(
        404,
        json!({ "error": "NOT_FOUND", "details": TERMINAL_NOT_FOUND_DETAILS }),
    )
}

fn runtime_detached() -> axum::response::Response {
    auth::response(
        400,
        json!({ "error": "TERMINAL_ERROR", "details": "Terminal runtime is not attached" }),
    )
}

fn terminal_error(details: String) -> axum::response::Response {
    auth::response(
        400,
        json!({ "error": "TERMINAL_ERROR", "details": details }),
    )
}

/// Failed execute round-trip: the TS returns 500 here (unlike write/resize).
fn terminal_error_internal(details: String) -> axum::response::Response {
    auth::response(
        500,
        json!({ "error": "TERMINAL_ERROR", "details": details }),
    )
}

fn lookup_response(lookup: Lookup) -> Result<SurfaceRef, axum::response::Response> {
    match lookup {
        Lookup::Found(surface) => Ok(surface),
        Lookup::Forbidden => Err(bare_not_found()),
        Lookup::NotTerminal | Lookup::Missing => Err(terminal_not_found()),
    }
}

/// Clamp a requested PTY dimension into the representable range.
fn dimension(value: Option<&Value>, default: u16) -> u16 {
    match value.and_then(Value::as_u64) {
        Some(raw) => raw.clamp(1, u64::from(u16::MAX)) as u16,
        None => default,
    }
}

fn snapshot_body(snapshot: crate::surfaces::registry::SurfaceSnapshot) -> Value {
    serde_json::to_value(&snapshot).unwrap_or(Value::Null)
}

fn string_field(body: &Value, name: &str) -> Option<String> {
    body.get(name).and_then(Value::as_str).map(str::to_string)
}

async fn authorize(
    state: &TerminalRoutes,
    headers: &axum::http::HeaderMap,
) -> Result<AuthUser, axum::response::Response> {
    auth::require_user(&state.auth, headers)
        .await
        .map_err(|response| *response)
}

async fn authorize_with_body(
    state: &TerminalRoutes,
    request: Request,
) -> Result<(AuthUser, Value), axum::response::Response> {
    let headers = request.headers().clone();
    let user = authorize(state, &headers).await?;
    let body = auth::parse_body(request.into_body(), &headers)
        .await
        .map_err(|response| *response)?;
    Ok((user, body))
}

async fn list_terminals(
    State(state): State<TerminalRoutes>,
    request: Request,
) -> axum::response::Response {
    let user = match authorize(&state, request.headers()).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let mut terminals = Vec::new();
    for (surface, owner) in state.registry.list_with_owners() {
        if surface.kind() != TERMINAL_KIND || owner.as_deref() != Some(user.id.as_str()) {
            continue;
        }
        if let Ok(snapshot) = surface.snapshot() {
            terminals.push(snapshot_body(snapshot));
        }
    }
    auth::response(200, json!({ "terminals": terminals }))
}

/// Every surface the caller owns, of any kind, plus the kinds the registry can start.
async fn list_surfaces(
    State(state): State<TerminalRoutes>,
    request: Request,
) -> axum::response::Response {
    let user = match authorize(&state, request.headers()).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let mut surfaces = Vec::new();
    for (surface, owner) in state.registry.list_with_owners() {
        if owner.as_deref() != Some(user.id.as_str()) {
            continue;
        }
        if let Ok(snapshot) = surface.snapshot() {
            surfaces.push(snapshot_body(snapshot));
        }
    }
    auth::response(
        200,
        json!({ "surfaces": surfaces, "registeredTypes": state.registry.registered_types() }),
    )
}

async fn terminal_shells(
    State(state): State<TerminalRoutes>,
    request: Request,
) -> axum::response::Response {
    if let Err(response) = authorize(&state, request.headers()).await {
        return response;
    }
    auth::response(200, json!({ "shells": state.control.shell_list() }))
}

async fn create_terminal(
    State(state): State<TerminalRoutes>,
    request: Request,
) -> axum::response::Response {
    let (user, body) = match authorize_with_body(&state, request).await {
        Ok(parsed) => parsed,
        Err(response) => return response,
    };

    let session_id =
        string_field(&body, "sessionId").unwrap_or_else(|| DEFAULT_SESSION_ID.to_string());
    let supplied_root = string_field(&body, "projectRoot").filter(|v| !v.is_empty());
    let explicit_node = string_field(&body, "nodeId")
        .map(|v| crate::text::js_trim(&v).to_owned())
        .filter(|v| !v.is_empty());
    let shell = string_field(&body, "shell").filter(|value| !value.is_empty());
    let cols = dimension(body.get("cols"), DEFAULT_COLS);
    let rows = dimension(body.get("rows"), DEFAULT_ROWS);

    // Mirrors the TS preHandler: an explicit non-default session must be owned by the
    // caller (a chat session they own, or a thread they own); anything else is a bare 404.
    let (device, root) = if session_id != DEFAULT_SESSION_ID {
        let owner = user.id.clone();
        let wanted = session_id.clone();
        let Ok(Some(destination)) = state
            .auth
            .with_database(move |db| Ok(paired::session_device(db, &owner, &wanted)?))
            .await
        else {
            return auth::response(404, json!({"error":"Session not found"}));
        };
        destination
    } else {
        (String::new(), None)
    };
    let node_id = explicit_node.unwrap_or_else(|| device.clone());
    let node_id = if node_id == "gateway" {
        String::new()
    } else {
        node_id
    };
    let project_root = supplied_root
        .or_else(|| {
            (!device.is_empty() && device == node_id)
                .then_some(root)
                .flatten()
        })
        .unwrap_or_else(|| state.project_root.to_string());
    if !node_id.is_empty()
        && let Some(hub) = state
            .ws_hub
            .as_ref()
            .and_then(|slot| slot.lock().ok().and_then(|g| g.clone()))
    {
        let start = crate::surfaces::registry::SurfaceStartInput {
            session_id: session_id.clone(),
            project_root,
            node_id: Some(node_id.clone()),
            properties: Default::default(),
        };
        let options = crate::surfaces::remote_terminal::RemoteTerminalSurfaceOptions {
            cols: Some(cols.into()),
            rows: Some(rows.into()),
            shell: shell.clone(),
            reuse_only: false,
        };
        let snapshot = match state
            .start_paired(&hub, &user.id, start, options, None)
            .await
        {
            Ok(snapshot) => snapshot,
            Err(response) => return response,
        };
        state
            .audit(
                &session_id,
                "terminal.create",
                json!({"cols":cols,"rows":rows,"shell":shell,"nodeId":node_id}),
                json!({"terminalId":snapshot.id}),
            )
            .await;
        return auth::response(201, snapshot_body(snapshot));
    }
    if !node_id.is_empty()
        && state.control.node_owner(&node_id).as_deref() != Some(user.id.as_str())
    {
        return auth::response(404, json!({ "error": "Node not found" }));
    }

    let (term_id, snapshot) = match state.spawn_registered(
        &user.id,
        &session_id,
        &project_root,
        cols,
        rows,
        shell.as_deref(),
        &node_id,
    ) {
        Ok(spawned) => spawned,
        Err(details) => {
            return auth::response(
                500,
                json!({ "error": "TERMINAL_ERROR", "details": details }),
            );
        }
    };
    state
        .audit(
            &session_id,
            "terminal.create",
            json!({ "cols": cols, "rows": rows, "shell": shell, "nodeId": node_id }),
            json!({ "terminalId": term_id }),
        )
        .await;

    auth::response(201, snapshot_body(snapshot))
}

async fn get_terminal(
    State(state): State<TerminalRoutes>,
    Path(id): Path<String>,
    request: Request,
) -> axum::response::Response {
    let user = match authorize(&state, request.headers()).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let surface = match lookup_response(state.lookup(&user, &id)) {
        Ok(surface) => surface,
        Err(response) => return response,
    };
    match surface.snapshot() {
        Ok(snapshot) => auth::response(200, snapshot_body(snapshot)),
        Err(error) => auth::response(
            500,
            json!({ "error": "TERMINAL_ERROR", "details": error.to_string() }),
        ),
    }
}

async fn write_terminal(
    State(state): State<TerminalRoutes>,
    Path(id): Path<String>,
    request: Request,
) -> axum::response::Response {
    let (user, body) = match authorize_with_body(&state, request).await {
        Ok(parsed) => parsed,
        Err(response) => return response,
    };
    let data = body
        .get("data")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let surface = match lookup_response(state.lookup(&user, &id)) {
        Ok(surface) => surface,
        Err(response) => return response,
    };
    let Some(handle) = state.interactive_handle(&surface) else {
        return runtime_detached();
    };
    let written = if let Some(remote) = paired::remote(&surface) {
        remote.write_checked(&data).await
    } else {
        handle.write(&data)
    };
    match written {
        Ok(()) => auth::response(200, json!({ "ok": true })),
        Err(message) => {
            let details = if message.trim().is_empty() {
                "Write failed".to_string()
            } else {
                message
            };
            terminal_error(details)
        }
    }
}

async fn resize_terminal(
    State(state): State<TerminalRoutes>,
    Path(id): Path<String>,
    request: Request,
) -> axum::response::Response {
    let (user, body) = match authorize_with_body(&state, request).await {
        Ok(parsed) => parsed,
        Err(response) => return response,
    };
    let cols = dimension(body.get("cols"), DEFAULT_COLS);
    let rows = dimension(body.get("rows"), DEFAULT_ROWS);
    let surface = match lookup_response(state.lookup(&user, &id)) {
        Ok(surface) => surface,
        Err(response) => return response,
    };
    let Some(handle) = state.interactive_handle(&surface) else {
        return runtime_detached();
    };
    if let Some(remote) = paired::remote(&surface) {
        if let Err(message) = remote.resize_checked(cols, rows).await {
            return terminal_error(message);
        }
    } else {
        handle.resize(cols, rows);
    }
    auth::response(200, json!({ "ok": true, "cols": cols, "rows": rows }))
}

async fn delete_terminal(
    State(state): State<TerminalRoutes>,
    Path(id): Path<String>,
    request: Request,
) -> axum::response::Response {
    let user = match authorize(&state, request.headers()).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let surface = match lookup_response(state.lookup(&user, &id)) {
        Ok(surface) => surface,
        Err(response) => return response,
    };
    let session_id = surface
        .session_id()
        .unwrap_or_else(|| DEFAULT_SESSION_ID.to_string());
    match state
        .registry
        .stop_surface_instance(&id, surface, Some("user request".to_string()))
        .await
    {
        Ok(true) => {
            state
                .audit(
                    &session_id,
                    "terminal.stop",
                    json!({ "terminalId": id }),
                    json!({ "ok": true }),
                )
                .await;
            auth::response(200, json!({ "ok": true }))
        }
        _ => terminal_not_found(),
    }
}

async fn execute_in_terminal(
    State(state): State<TerminalRoutes>,
    Path(id): Path<String>,
    request: Request,
) -> axum::response::Response {
    let (user, body) = match authorize_with_body(&state, request).await {
        Ok(parsed) => parsed,
        Err(response) => return response,
    };
    let command = body
        .get("command")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if command.trim().is_empty() {
        return auth::response(
            400,
            json!({ "error": "VALIDATION_ERROR", "details": "command is required" }),
        );
    }
    let timeout_ms = resolve_command_timeout_ms(body.get("timeout"));
    let surface = match lookup_response(state.lookup(&user, &id)) {
        Ok(surface) => surface,
        Err(response) => return response,
    };
    let Some(handle) = state.interactive_handle(&surface) else {
        return runtime_detached();
    };

    let Some(claim) = state.try_claim_command(&id) else {
        return auth::response(
            409,
            json!({ "error": "TERMINAL_BUSY", "details": "Terminal is still running a command" }),
        );
    };
    let marker = exit_marker();
    let (run_command, run_marker) = (command.clone(), marker.clone());
    // The operation still owns the terminal if the HTTP client disconnects.
    let run = tokio::spawn(async move {
        let _claim = claim;
        let outcome = handle
            .run(TerminalRun {
                command: &run_command,
                marker: &run_marker,
                timeout_ms,
            })
            .await?;
        if outcome.timed_out {
            handle.cancel_run().await?;
        }
        Ok::<_, String>(outcome)
    });
    let outcome = match run.await {
        Ok(Ok(outcome)) => outcome,
        Ok(Err(message)) if !message.trim().is_empty() => {
            return terminal_error_internal(message);
        }
        _ => return terminal_error_internal("Command failed".to_string()),
    };

    let output = cap_output(&finish_output(&outcome.raw_output, &command, &marker));
    let output = if output.is_empty() {
        NO_OUTPUT.to_string()
    } else {
        output
    };
    let ok = !outcome.timed_out && outcome.exit_code == Some(0);
    let message = if ok {
        "Command completed (exit code 0)".to_string()
    } else if outcome.timed_out {
        format!("Command timed out after {}ms", timeout_ms)
    } else if let Some(exit_code) = outcome.exit_code {
        format!("Command failed (exit code {exit_code})")
    } else {
        "Command failed (exit status unavailable)".to_string()
    };
    auth::response(
        200,
        json!({
            "ok": ok,
            "message": message,
            "output": output,
            "exitCode": outcome.exit_code,
            "timedOut": outcome.timed_out,
        }),
    )
}

/// Frame a command so the shell reports its exit status exactly once.
///
/// The marker is assembled from two adjacent quoted literals so the echoed
/// command line never contains the complete marker; the route strips output
/// from the first occurrence, which must be the printed one.
///
/// The command runs inside a `{ … }` group whose closing line also carries the status
/// trailer, so the shell has read every byte of the frame before the command starts. A
/// command that reads the terminal (`sudo`, `ssh`, `read`) then waits for real input instead
/// of consuming the queued trailer as its answer. The group runs in the shell itself, so `cd`
/// and exported variables still carry over.
pub(crate) fn posix_frame(command: &str, marker: &str) -> String {
    let (head, tail) = split_marker(marker);
    let mut script = String::with_capacity(command.len() + marker.len() + 96);
    // Finish the shell's continuation prompt before the command prints its own output.
    script.push_str(&format!("__jait_m='{head}''{tail}'; {{ printf '\\n';\n"));
    script.push_str(command);
    if !command.ends_with('\n') {
        script.push('\n');
    }
    script.push_str("}; __jait_s=$?; printf '\\n%s%d\\n' \"$__jait_m\" \"$__jait_s\"\n");
    script
}

pub(crate) fn split_marker(marker: &str) -> (&str, &str) {
    if let Some(rest) = marker.strip_prefix(EXIT_MARKER_PREFIX)
        && !rest.is_empty()
    {
        return (EXIT_MARKER_PREFIX, rest);
    }
    let split = marker.len() / 2;
    marker.split_at(split)
}

/// Synthetic marker echoed by the shell after the command finishes. It only
/// contains an epoch millisecond stamp and a random suffix.
pub(crate) fn exit_marker() -> String {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis())
        .unwrap_or_default();
    let nonce = uuidv7().to_string().replace('-', "");
    let tail = &nonce[nonce.len().saturating_sub(12)..];
    format!("{EXIT_MARKER_PREFIX}{stamp}_{tail}__")
}

/// Remove OSC sequences, optionally keeping those whose body matches `keep`.
fn strip_osc(input: &str, keep: impl Fn(&str) -> bool) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] == 0x1b && bytes.get(index + 1) == Some(&b']') {
            let body_start = index + 2;
            let mut cursor = body_start;
            let mut end = None;
            // Payload stops at BEL or ESC (TS `[^\x07\x1b]*`): a bare ESC not
            // followed by `\` makes the sequence unterminated, leaving the
            // payload in place rather than consuming past the ESC.
            while cursor < bytes.len() && bytes[cursor] != 0x07 && bytes[cursor] != 0x1b {
                cursor += 1;
            }
            if cursor < bytes.len() && bytes[cursor] == 0x07 {
                end = Some((cursor + 1, cursor));
            } else if cursor < bytes.len()
                && bytes[cursor] == 0x1b
                && bytes.get(cursor + 1) == Some(&b'\\')
            {
                end = Some((cursor + 2, cursor));
            }
            if let Some((next, body_end)) = end {
                if keep(&input[body_start..body_end]) {
                    out.push_str(&input[index..next]);
                }
                index = next;
                continue;
            }
            index = body_start;
            continue;
        }
        let character = input[index..].chars().next().unwrap_or('\u{fffd}');
        out.push(character);
        index += character.len_utf8();
    }
    out
}

/// Drop iTerm/VS Code style `OSC 633 ; ...` prompt integration sequences.
fn strip_osc633(input: &str) -> String {
    strip_osc(input, |body| !body.starts_with("633;"))
}

/// Length of the TS-regex escape starting at `bytes[i]` (which is ESC), if
/// any: OSC `ESC ] ... (BEL|ESC \)`, CSI `ESC [ params intermediates final`,
/// or single-char `ESC [@-Z\\-_]`. Malformed/unterminated sequences do not
/// match the TS regex and are preserved verbatim.
fn ansi_escape_len(bytes: &[u8], i: usize) -> Option<usize> {
    let next = *bytes.get(i + 1)?;
    if next == b']' {
        let mut j = i + 2;
        while j < bytes.len() && bytes[j] != 0x07 && bytes[j] != 0x1b {
            j += 1;
        }
        if j < bytes.len() && bytes[j] == 0x07 {
            return Some(j + 1 - i);
        }
        if j < bytes.len() && bytes[j] == 0x1b && bytes.get(j + 1) == Some(&b'\\') {
            return Some(j + 2 - i);
        }
        // Unterminated OSC: fall through — `]` is in the single-char set, so
        // only the introducer is consumed, matching the TS regex.
    } else if next == b'[' {
        let mut j = i + 2;
        while j < bytes.len() && (0x30..=0x3f).contains(&bytes[j]) {
            j += 1;
        }
        while j < bytes.len() && (0x20..=0x2f).contains(&bytes[j]) {
            j += 1;
        }
        if j < bytes.len() && (0x40..=0x7e).contains(&bytes[j]) {
            return Some(j + 1 - i);
        }
        return None;
    }
    if (0x40..=0x5a).contains(&next) || (0x5c..=0x5f).contains(&next) {
        Some(2)
    } else {
        None
    }
}

/// Drop every ANSI/CSI/OSC escape sequence, mirroring the TS stripAnsi
/// regex (OSC branch first so title payloads do not leak).
pub(crate) fn strip_ansi(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] == 0x1b
            && let Some(len) = ansi_escape_len(bytes, index)
        {
            index += len;
            continue;
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn remove_marker(text: &str, marker: &str) -> String {
    if marker.is_empty() {
        return text.to_string();
    }
    let bytes = text.as_bytes();
    let mut last: Option<(usize, usize)> = None;
    let mut search = 0usize;
    while search < text.len() {
        let Some(found) = text[search..].find(marker) else {
            break;
        };
        let start = search + found;
        let mut end = start + marker.len();
        let mut idx = end;
        if idx < bytes.len() && bytes[idx] == b'-' {
            idx += 1;
        }
        let digits_start = idx;
        while idx < bytes.len() && bytes[idx].is_ascii_digit() {
            idx += 1;
        }
        if idx > digits_start {
            end = idx;
        }
        last = Some((start, end));
        search = end.max(start + 1);
    }
    match last {
        Some((start, end)) => format!("{}{}", &text[..start], &text[end..]),
        None => text.to_string(),
    }
}

/// Prompt heuristic: a short trailing line that ends with a shell sigil.
fn looks_like_prompt(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 200 {
        return false;
    }
    matches!(
        trimmed.chars().last(),
        Some('$') | Some('#') | Some('%') | Some('>')
    ) && !trimmed.contains(char::is_control)
}

/// Port of the TS `finish()` pipeline: strip OSC 633 + ANSI, drop `\r`, remove
/// the exit marker, drop echoed command lines, trim trailing blank lines and
/// drop the trailing prompt line, then rejoin.
pub(crate) fn finish_output(raw: &str, command: &str, marker: &str) -> String {
    let cleaned = strip_ansi(&strip_osc633(raw));
    let without_marker = remove_marker(&cleaned, marker);
    let normalized = without_marker.replace('\r', "");
    let mut echoed: Vec<String> = command
        .lines()
        .map(|line| line.trim().to_string())
        .filter(|line| !line.is_empty())
        .collect();
    let mut lines: Vec<&str> = normalized.split('\n').collect();
    // The local PTY handle frames the command as `{ ... }` with a marker
    // assignment before it and an exit-status trailer after it, so the echo
    // contains those wrapper lines (plus the shell's `>` continuation
    // prompts) around the echoed command. Drop the whole wrapper echo when
    // present; other handles that echo the bare command fall through to the
    // TS loop below.
    if lines
        .first()
        .is_some_and(|line| line.contains("__jait_m='"))
        && let Some(close_idx) = lines.iter().position(|line| line.contains("}; __jait_s="))
    {
        lines.drain(..=close_idx);
        while lines.first().is_some_and(|line| {
            let trimmed = line.trim();
            trimmed.is_empty()
                || (!trimmed.is_empty()
                    && trimmed.chars().all(|ch| ch == '>' || ch.is_whitespace()))
        }) {
            lines.remove(0);
        }
    }
    // Mirrors the TS loop: consume the echoed command head line by head line.
    while let (Some(head), Some(cmd_head)) = (lines.first(), echoed.first()) {
        let head = head.trim();
        if head == cmd_head || head.ends_with(cmd_head.as_str()) || cmd_head.starts_with(head) {
            lines.remove(0);
            echoed.remove(0);
        } else {
            break;
        }
    }
    while lines.last().is_some_and(|line| line.trim().is_empty()) {
        lines.pop();
    }
    if lines.len() > 1 && lines.last().is_some_and(|line| looks_like_prompt(line)) {
        lines.pop();
        while lines.last().is_some_and(|line| line.trim().is_empty()) {
            lines.pop();
        }
    }
    lines.join("\n").trim_end().to_string()
}

/// Keep the tail of the output, prefixed with the truncation notice.
fn cap_output(output: &str) -> String {
    let count = output.chars().count();
    if count <= MAX_OUTPUT_CHARS {
        return output.to_string();
    }
    let tail: String = output.chars().skip(count - MAX_OUTPUT_CHARS).collect();
    format!("{TRUNCATION_NOTICE}{tail}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::security::http_auth::{AuthUser, sign_auth_token};
    use crate::surfaces::registry::{
        Surface, SurfaceFuture, SurfaceRef, SurfaceResult, SurfaceSnapshot, SurfaceStartInput,
        SurfaceState,
    };
    use axum::body::{Body, to_bytes};
    use axum::http::Request as HttpRequest;
    use std::collections::HashMap;
    use std::sync::Mutex;

    const SECRET: &str = "terminals-fixture-secret";

    fn auth_state() -> AuthState {
        // A migrated, seeded database so `require_user` can resolve test tokens.
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/gateway-rust/terminals-routes")
            .join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&root).expect("fixture dir");
        let db = crate::db::open_database(&root.join("terminals.sqlite")).expect("db");
        crate::db::migrate_database(&db).expect("migrate");
        for user in ["owner", "alice", "bob", "carol"] {
            db.execute(
                "INSERT INTO users(id, username, password_hash, created_at, updated_at) \
                 VALUES (?1, ?1, 'unused', '2024-01-01T00:00:00Z', '2024-01-01T00:00:00Z')",
                rusqlite::params![user],
            )
            .expect("seed user");
        }
        AuthState::new(db, SECRET.to_string()).expect("auth state")
    }

    fn token_for(user: &str) -> String {
        let principal = AuthUser {
            id: user.to_string(),
            username: user.to_string(),
        };
        sign_auth_token(&principal, SECRET).expect("auth token")
    }

    fn request(method: &str, uri: &str, user: Option<&str>, body: Option<Value>) -> Request {
        let mut builder = HttpRequest::builder().method(method).uri(uri);
        if let Some(user) = user {
            builder = builder.header("authorization", format!("Bearer {}", token_for(user)));
        }
        let payload = match body {
            Some(value) => Body::from(serde_json::to_vec(&value).expect("json body")),
            None => Body::empty(),
        };
        builder
            .header("content-type", "application/json")
            .body(payload)
            .expect("request")
    }

    async fn decode(response: axum::response::Response) -> (u16, Value) {
        let status = response.status().as_u16();
        let bytes = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body");
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    struct FakeSurface {
        id: String,
        kind: String,
        session_id: String,
        state: SurfaceState,
    }

    impl Surface for FakeSurface {
        fn id(&self) -> &str {
            &self.id
        }

        fn kind(&self) -> &str {
            &self.kind
        }

        fn state(&self) -> SurfaceState {
            self.state
        }

        fn session_id(&self) -> Option<String> {
            Some(self.session_id.clone())
        }

        fn start(&self, _input: SurfaceStartInput) -> SurfaceFuture<'_, ()> {
            Box::pin(async { Ok(()) })
        }

        fn stop(&self, _reason: Option<String>) -> SurfaceFuture<'_, ()> {
            Box::pin(async { Ok(()) })
        }

        fn snapshot(&self) -> SurfaceResult<SurfaceSnapshot> {
            Ok(SurfaceSnapshot {
                id: self.id.clone(),
                kind: self.kind.clone(),
                state: self.state,
                session_id: self.session_id.clone(),
                started_at: None,
                metadata: Default::default(),
            })
        }
    }

    fn fake_surface(id: &str, kind: &str, session_id: &str) -> SurfaceRef {
        Arc::new(FakeSurface {
            id: id.to_string(),
            kind: kind.to_string(),
            session_id: session_id.to_string(),
            state: SurfaceState::Running,
        })
    }

    type RunFn =
        Box<dyn for<'a> Fn(&TerminalRun<'a>) -> Result<TerminalRunOutcome, String> + Send + Sync>;

    struct FakeHandle {
        writes: Mutex<Vec<String>>,
        resizes: Mutex<Vec<(u16, u16)>>,
        runs: Mutex<Vec<(String, f64)>>,
        run: RunFn,
    }

    impl FakeHandle {
        fn new() -> Self {
            Self::with_run(Box::new(|_request| {
                Ok(TerminalRunOutcome {
                    raw_output: String::new(),
                    exit_code: Some(0),
                    timed_out: false,
                })
            }))
        }

        fn with_run(run: RunFn) -> Self {
            Self {
                writes: Mutex::new(Vec::new()),
                resizes: Mutex::new(Vec::new()),
                runs: Mutex::new(Vec::new()),
                run,
            }
        }

        fn writes(&self) -> Vec<String> {
            self.writes.lock().expect("writes").clone()
        }

        fn resizes(&self) -> Vec<(u16, u16)> {
            self.resizes.lock().expect("resizes").clone()
        }

        fn runs(&self) -> Vec<(String, f64)> {
            self.runs.lock().expect("runs").clone()
        }
    }

    impl TerminalHandle for FakeHandle {
        fn write(&self, data: &str) -> Result<(), String> {
            self.writes.lock().expect("writes").push(data.to_string());
            Ok(())
        }

        fn resize(&self, cols: u16, rows: u16) {
            self.resizes.lock().expect("resizes").push((cols, rows));
        }

        fn run(
            &self,
            request: TerminalRun<'_>,
        ) -> ControlFuture<'_, Result<TerminalRunOutcome, String>> {
            self.runs
                .lock()
                .expect("runs")
                .push((request.command.to_string(), request.timeout_ms));
            let outcome = (self.run)(&request);
            Box::pin(async move { outcome })
        }
    }

    struct FakeControl {
        handles: Mutex<HashMap<String, (SurfaceRef, Arc<FakeHandle>)>>,
        spawn_error: Option<String>,
        shells: Vec<TerminalShell>,
    }

    impl FakeControl {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                handles: Mutex::new(HashMap::new()),
                spawn_error: None,
                shells: vec![
                    TerminalShell::new("/bin/bash", "bash"),
                    TerminalShell::new("/bin/zsh", "zsh"),
                ],
            })
        }

        fn handle_ref(&self, id: &str) -> Option<Arc<FakeHandle>> {
            self.handles
                .lock()
                .expect("handles")
                .get(id)
                .map(|(_, handle)| handle.clone())
        }
    }

    impl TerminalControl for FakeControl {
        fn spawn(
            &self,
            registry: &SurfaceRegistry,
            request: &TerminalSpawn<'_>,
        ) -> Result<Arc<dyn TerminalHandle>, String> {
            if let Some(message) = &self.spawn_error {
                return Err(message.clone());
            }
            let surface = fake_surface(request.id, TERMINAL_KIND, request.session_id);
            if !registry.register_reserved_instance(
                request.id,
                request.reservation,
                surface.clone(),
            ) {
                return Err("Terminal registration was replaced".into());
            }
            let handle = Arc::new(FakeHandle::new());
            self.handles
                .lock()
                .expect("handles")
                .insert(request.id.to_string(), (surface, handle.clone()));
            Ok(handle)
        }

        fn handle_for_surface(&self, surface: &SurfaceRef) -> Option<Arc<dyn TerminalHandle>> {
            self.handles
                .lock()
                .expect("handles")
                .get(surface.id())
                .filter(|(registered, _)| Arc::ptr_eq(registered, surface))
                .map(|(_, handle)| handle.clone() as Arc<dyn TerminalHandle>)
        }

        fn shell_list(&self) -> Vec<TerminalShell> {
            self.shells.clone()
        }
    }

    fn routes_with(control: Arc<FakeControl>) -> TerminalRoutes {
        TerminalRoutes::new(auth_state())
            .with_control(control)
            .with_project_root("/tmp/terminals-fixture")
    }

    async fn create(routes: &TerminalRoutes, user: &str, body: Value) -> (u16, Value) {
        let response = create_terminal(
            State(routes.clone()),
            request("POST", "/api/terminals", Some(user), Some(body)),
        )
        .await;
        decode(response).await
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn local_pty_control_backs_the_terminal_routes() {
        use crate::surfaces::local_terminal::LocalTerminalControl;

        let control = LocalTerminalControl::new();
        let routes = TerminalRoutes::new(auth_state())
            .with_control(control.clone())
            .with_project_root("/tmp");
        let (status, body) = create(
            &routes,
            "alice",
            json!({ "shell": "/bin/sh", "cols": 100, "rows": 30 }),
        )
        .await;
        assert_eq!(status, 201, "create failed: {body}");

        let id = body["id"].as_str().expect("terminal id").to_string();
        let (surface, owner) = routes
            .registry()
            .surface_with_owner(&id)
            .expect("real PTY surface is registered");
        assert_eq!(owner.as_deref(), Some("alice"));
        assert_eq!(surface.kind(), TERMINAL_KIND);
        let snapshot = surface.snapshot().expect("snapshot");
        assert_eq!(snapshot.metadata["cols"], json!(100));
        assert_eq!(snapshot.metadata["rows"], json!(30));

        let handle = control
            .handle_for_surface(&surface)
            .expect("control resolves its own surface");
        let outcome = handle
            .run(TerminalRun {
                command: "printf 'pty %s\\n' wiring",
                marker: "__JAIT_EXIT__PTY__",
                timeout_ms: 15_000.0,
            })
            .await
            .expect("command runs");
        assert_eq!(outcome.exit_code, Some(0), "{:?}", outcome.raw_output);
        assert!(!outcome.timed_out);
        assert!(outcome.raw_output.contains("pty wiring"));
    }

    #[test]
    fn strip_ansi_preserves_malformed_escapes_like_ts_regex() {
        assert_eq!(strip_ansi("\u{1b}[31mred\u{1b}[0m"), "red");
        assert_eq!(strip_ansi("\u{1b}]0;user@host: ~\u{7}prompt$ "), "prompt$ ");
        assert_eq!(strip_ansi("\u{1b}]0;title\u{1b}\\done"), "done");
        assert_eq!(strip_ansi("\u{1b}]0;unterminated"), "0;unterminated");
        assert_eq!(strip_ansi("a\u{1b}b"), "a\u{1b}b");
        assert_eq!(strip_ansi("\u{1b}(Bplain"), "\u{1b}(Bplain");
        assert_eq!(strip_ansi("\u{1b}[31"), "\u{1b}[31");
        assert_eq!(strip_ansi("plain"), "plain");
    }

    #[test]
    fn finish_output_strips_control_sequences_and_marker() {
        let marker = "__JAIT_EXIT__42__";
        let raw = format!(
            "echo hi\r\n\u{1b}[32mhello\u{1b}[0m\r\n\u{1b}]633;A\u{1b}\\done {marker}\r\n$ "
        );
        let output = finish_output(&raw, "echo hi", marker);
        assert_eq!(output, "hello\ndone");
    }

    #[test]
    fn finish_output_strips_local_pty_framing_echo() {
        // The shape the local PTY handle produces for `echo rust-smoke-ok`:
        // marker assignment, echoed command and status trailer wrapped in a
        // `{ ... }` group, then the shell's continuation prompts, the real
        // output and the printed exit marker.
        let marker = "__JAIT_EXIT__1234567890_abc123__";
        let split = marker.replacen("__JAIT_EXIT__", "__JAIT_EXIT__''", 1);
        let raw = format!(
            "__jait_m='{split}'; {{ printf '\\n';\necho rust-smoke-ok\n}}; __jait_s=$?; printf '\\n%s%d\\n' \"$__jait_m\" \"$__jait_s\"\n> > \nrust-smoke-ok\n\n{marker}0\n$ "
        );
        let output = finish_output(&raw, "echo rust-smoke-ok", marker);
        assert_eq!(output, "rust-smoke-ok");
    }

    #[tokio::test]
    async fn shell_route_reports_labeled_shell_entries() {
        let routes = routes_with(FakeControl::new());
        let response = terminal_shells(
            State(routes),
            request("GET", "/api/terminals/shells", Some("alice"), None),
        )
        .await;
        let (status, body) = decode(response).await;
        assert_eq!(status, 200);
        let shells = body["shells"].as_array().expect("shells array");
        assert_eq!(shells.len(), 2);
        assert_eq!(shells[0]["shell"], json!("/bin/bash"));
        assert_eq!(shells[0]["label"], json!("bash"));
        assert_eq!(shells[1]["shell"], json!("/bin/zsh"));
        assert_eq!(shells[1]["label"], json!("zsh"));
    }

    #[tokio::test]
    async fn pending_terminal_remains_hidden_when_owner_mutation_is_attempted() {
        struct InspectPending;
        impl TerminalControl for InspectPending {
            fn spawn(
                &self,
                registry: &SurfaceRegistry,
                request: &TerminalSpawn<'_>,
            ) -> Result<Arc<dyn TerminalHandle>, String> {
                let surface = fake_surface(request.id, TERMINAL_KIND, request.session_id);
                assert!(registry.register_reserved_instance(
                    request.id,
                    request.reservation,
                    surface
                ));
                registry.set_owner(request.id, "bob");
                assert!(registry.surface_with_owner(request.id).is_none());
                assert!(
                    registry
                        .list_with_owners()
                        .iter()
                        .all(|(surface, _)| surface.id() != request.id)
                );
                assert!(
                    crate::security::control_access::SurfaceAccess::surface(registry, request.id)
                        .unwrap()
                        .is_none()
                );
                Ok(Arc::new(FakeHandle::new()))
            }
            fn handle_for_surface(&self, _: &SurfaceRef) -> Option<Arc<dyn TerminalHandle>> {
                None
            }
        }
        let routes = routes_with(FakeControl::new()).with_control(Arc::new(InspectPending));
        let (status, body) = create(&routes, "alice", json!({})).await;
        assert_eq!(status, 201);
        let id = body["id"].as_str().unwrap();
        assert_eq!(
            routes
                .registry()
                .surface_with_owner(id)
                .unwrap()
                .1
                .as_deref(),
            Some("alice")
        );
    }

    #[tokio::test]
    async fn unrelated_first_registration_cannot_complete_terminal_creation() {
        struct UnrelatedFirst {
            surface: Mutex<Option<SurfaceRef>>,
        }
        impl TerminalControl for UnrelatedFirst {
            fn spawn(
                &self,
                registry: &SurfaceRegistry,
                request: &TerminalSpawn<'_>,
            ) -> Result<Arc<dyn TerminalHandle>, String> {
                let unrelated = fake_surface(request.id, TERMINAL_KIND, request.session_id);
                registry.register_instance(request.id, unrelated.clone());
                assert!(!registry.register_reserved_instance(
                    request.id,
                    request.reservation,
                    fake_surface(request.id, TERMINAL_KIND, request.session_id),
                ));
                *self.surface.lock().unwrap() = Some(unrelated);
                Ok(Arc::new(FakeHandle::new()))
            }
            fn handle_for_surface(&self, _: &SurfaceRef) -> Option<Arc<dyn TerminalHandle>> {
                None
            }
        }
        let control = Arc::new(UnrelatedFirst {
            surface: Mutex::new(None),
        });
        let routes = routes_with(FakeControl::new()).with_control(control.clone());
        let (status, body) = create(&routes, "alice", json!({})).await;
        assert_eq!(status, 500);
        assert_eq!(body["details"], "Terminal registration was replaced");
        let unrelated = control.surface.lock().unwrap().clone().unwrap();
        let (current, owner) = routes
            .registry()
            .surface_with_owner(unrelated.id())
            .unwrap();
        assert!(Arc::ptr_eq(&current, &unrelated));
        assert_eq!(owner, None);
    }

    #[tokio::test]
    async fn failed_spawn_does_not_remove_replacement() {
        struct ReplacingFailure {
            id: Mutex<Option<String>>,
        }
        impl TerminalControl for ReplacingFailure {
            fn spawn(
                &self,
                registry: &SurfaceRegistry,
                request: &TerminalSpawn<'_>,
            ) -> Result<Arc<dyn TerminalHandle>, String> {
                assert!(registry.register_reserved_instance(
                    request.id,
                    request.reservation,
                    fake_surface(request.id, TERMINAL_KIND, request.session_id),
                ));
                registry.register_instance(
                    request.id,
                    fake_surface(request.id, TERMINAL_KIND, request.session_id),
                );
                registry.set_owner(request.id, "bob");
                *self.id.lock().unwrap() = Some(request.id.to_string());
                Err("spawn failed".into())
            }
            fn handle_for_surface(&self, _: &SurfaceRef) -> Option<Arc<dyn TerminalHandle>> {
                None
            }
        }
        let control = Arc::new(ReplacingFailure {
            id: Mutex::new(None),
        });
        let routes = routes_with(FakeControl::new()).with_control(control.clone());
        let (status, _) = create(&routes, "alice", json!({})).await;
        assert_eq!(status, 500);
        let id = control.id.lock().unwrap().clone().unwrap();
        assert_eq!(
            routes
                .registry()
                .surface_with_owner(&id)
                .unwrap()
                .1
                .as_deref(),
            Some("bob")
        );
    }

    #[tokio::test]
    async fn successful_spawn_rejects_displaced_registration() {
        struct ReplacingSuccess {
            id: Mutex<Option<String>>,
        }
        impl TerminalControl for ReplacingSuccess {
            fn spawn(
                &self,
                registry: &SurfaceRegistry,
                request: &TerminalSpawn<'_>,
            ) -> Result<Arc<dyn TerminalHandle>, String> {
                assert!(registry.register_reserved_instance(
                    request.id,
                    request.reservation,
                    fake_surface(request.id, TERMINAL_KIND, request.session_id),
                ));
                registry.register_instance(
                    request.id,
                    fake_surface(request.id, TERMINAL_KIND, request.session_id),
                );
                registry.set_owner(request.id, "bob");
                *self.id.lock().unwrap() = Some(request.id.to_string());
                Ok(Arc::new(FakeHandle::new()))
            }
            fn handle_for_surface(&self, _: &SurfaceRef) -> Option<Arc<dyn TerminalHandle>> {
                None
            }
        }
        let control = Arc::new(ReplacingSuccess {
            id: Mutex::new(None),
        });
        let routes = routes_with(FakeControl::new()).with_control(control.clone());
        let (status, body) = create(&routes, "alice", json!({})).await;
        assert_eq!(status, 500);
        assert_eq!(body["details"], "Terminal registration was replaced");
        let id = control.id.lock().unwrap().clone().unwrap();
        assert_eq!(
            routes
                .registry()
                .surface_with_owner(&id)
                .unwrap()
                .1
                .as_deref(),
            Some("bob")
        );
    }

    #[tokio::test]
    async fn successful_spawn_without_surface_cleans_reservation() {
        struct MissingSurface {
            id: Mutex<Option<String>>,
        }
        impl TerminalControl for MissingSurface {
            fn spawn(
                &self,
                _: &SurfaceRegistry,
                request: &TerminalSpawn<'_>,
            ) -> Result<Arc<dyn TerminalHandle>, String> {
                *self.id.lock().unwrap() = Some(request.id.to_string());
                Ok(Arc::new(FakeHandle::new()))
            }
            fn handle_for_surface(&self, _: &SurfaceRef) -> Option<Arc<dyn TerminalHandle>> {
                None
            }
        }
        let control = Arc::new(MissingSurface {
            id: Mutex::new(None),
        });
        let routes = routes_with(FakeControl::new()).with_control(control.clone());
        let (status, _) = create(&routes, "alice", json!({})).await;
        assert_eq!(status, 500);
        let id = control.id.lock().unwrap().clone().unwrap();
        assert!(routes.registry().surface(&id).is_none());
        assert!(routes.registry().owner(&id).is_none());
        assert!(routes.registry().reserve_owner(&id, "bob").is_some());
    }

    #[tokio::test]
    async fn list_requires_authentication() {
        let routes = routes_with(FakeControl::new());
        let (status, body) = decode(
            list_terminals(State(routes), request("GET", "/api/terminals", None, None)).await,
        )
        .await;
        assert_eq!(status, 401);
        assert_eq!(body["detail"], "login_required");
    }

    #[tokio::test]
    async fn create_without_runtime_reports_terminal_error() {
        let routes = TerminalRoutes::new(auth_state()).with_project_root("/tmp/fixture");
        let (status, body) = create(&routes, "alice", json!({})).await;
        assert_eq!(status, 500);
        assert_eq!(body["error"], "TERMINAL_ERROR");
        assert!(routes.registry().owner("term-missing").is_none());
    }

    #[tokio::test]
    async fn create_registers_owned_terminal() {
        let control = FakeControl::new();
        let routes = routes_with(control);
        let (status, body) = create(&routes, "alice", json!({ "cols": 100, "rows": 40 })).await;
        assert_eq!(status, 201);
        assert_eq!(body["type"], TERMINAL_KIND);
        let id = body["id"].as_str().expect("terminal id").to_string();
        assert_eq!(routes.registry().owner(&id).as_deref(), Some("alice"));
        let surface = routes.registry().surface(&id).expect("registered surface");
        assert_eq!(surface.session_id().as_deref(), Some(DEFAULT_SESSION_ID));
    }

    #[tokio::test]
    async fn create_rejects_foreign_session() {
        let routes = routes_with(FakeControl::new());
        let (status, body) = create(&routes, "alice", json!({ "sessionId": "other" })).await;
        assert_eq!(status, 404);
        assert_eq!(body["error"], "Session not found");
    }

    #[tokio::test]
    async fn create_rejects_unowned_node() {
        let routes = routes_with(FakeControl::new());
        let (status, body) = create(&routes, "alice", json!({ "nodeId": "node-7" })).await;
        assert_eq!(status, 404);
        assert_eq!(body["error"], "Node not found");
    }

    #[tokio::test]
    async fn write_to_unknown_terminal_is_not_found() {
        let routes = routes_with(FakeControl::new());
        let (status, body) = decode(
            write_terminal(
                State(routes),
                Path("term-unknown".to_string()),
                request(
                    "POST",
                    "/api/terminals/term-unknown/write",
                    Some("alice"),
                    Some(json!({ "data": "ls\r" })),
                ),
            )
            .await,
        )
        .await;
        assert_eq!(status, 404);
        assert_eq!(body["error"], "NOT_FOUND");
        assert_eq!(body["details"], TERMINAL_NOT_FOUND_DETAILS);
    }

    #[tokio::test]
    async fn handle_lookup_rejects_replaced_surface() {
        let control = FakeControl::new();
        let routes = routes_with(control.clone());
        let (_, body) = create(&routes, "alice", json!({})).await;
        let id = body["id"].as_str().unwrap();
        let original = routes.registry().surface(id).unwrap();
        let replacement = fake_surface(id, TERMINAL_KIND, "default");
        routes.registry().register_instance(id, replacement.clone());
        assert!(control.handle_for_surface(&original).is_some());
        assert!(control.handle_for_surface(&replacement).is_none());
    }

    #[tokio::test]
    async fn write_rejects_handle_replaced_after_authorization() {
        struct ReplaceOnLookup {
            registry: SurfaceRegistry,
            control: Arc<FakeControl>,
            replacement_handle: Arc<FakeHandle>,
        }
        impl TerminalControl for ReplaceOnLookup {
            fn spawn(
                &self,
                registry: &SurfaceRegistry,
                request: &TerminalSpawn<'_>,
            ) -> Result<Arc<dyn TerminalHandle>, String> {
                self.control.spawn(registry, request)
            }
            fn handle_for_surface(&self, surface: &SurfaceRef) -> Option<Arc<dyn TerminalHandle>> {
                let replacement = fake_surface(surface.id(), TERMINAL_KIND, "default");
                self.registry
                    .register_instance(surface.id(), replacement.clone());
                self.registry.set_owner(surface.id(), "bob");
                self.control.handles.lock().expect("handles").insert(
                    surface.id().to_string(),
                    (replacement, self.replacement_handle.clone()),
                );
                self.control.handle_for_surface(surface)
            }
        }
        let control = FakeControl::new();
        let routes = routes_with(control.clone());
        let (_, body) = create(&routes, "alice", json!({})).await;
        let id = body["id"].as_str().unwrap().to_string();
        let original_handle = control.handle_ref(&id).unwrap();
        let replacement_handle = Arc::new(FakeHandle::new());
        let routes = routes.clone().with_control(Arc::new(ReplaceOnLookup {
            registry: routes.registry().clone(),
            control,
            replacement_handle: replacement_handle.clone(),
        }));
        let (status, _) = decode(
            write_terminal(
                State(routes),
                Path(id.clone()),
                request(
                    "POST",
                    &format!("/api/terminals/{id}/write"),
                    Some("alice"),
                    Some(json!({"data": "secret"})),
                ),
            )
            .await,
        )
        .await;
        assert_eq!(status, 400);
        assert!(original_handle.writes().is_empty());
        assert!(replacement_handle.writes().is_empty());
    }

    #[tokio::test]
    async fn write_denies_foreign_owner() {
        let control = FakeControl::new();
        let routes = routes_with(control.clone());
        routes.registry().register_instance(
            "term-owned",
            fake_surface("term-owned", TERMINAL_KIND, "default"),
        );
        routes.registry().set_owner("term-owned", "bob");
        control.handles.lock().expect("handles").insert(
            "term-owned".to_string(),
            (
                routes.registry().surface("term-owned").unwrap(),
                Arc::new(FakeHandle::new()),
            ),
        );

        let (status, body) = decode(
            write_terminal(
                State(routes.clone()),
                Path("term-owned".to_string()),
                request(
                    "POST",
                    "/api/terminals/term-owned/write",
                    Some("alice"),
                    Some(json!({ "data": "id\r" })),
                ),
            )
            .await,
        )
        .await;
        assert_eq!(status, 404);
        assert_eq!(body["error"], "NOT_FOUND");
        let handle = control.handle_ref("term-owned").expect("handle");
        assert!(handle.writes().is_empty());
    }

    #[tokio::test]
    async fn write_forwards_payload_to_handle() {
        let control = FakeControl::new();
        let routes = routes_with(control.clone());
        let (status, body) = create(&routes, "alice", json!({})).await;
        assert_eq!(status, 201);
        let id = body["id"].as_str().expect("terminal id").to_string();

        let (status, body) = decode(
            write_terminal(
                State(routes),
                Path(id.clone()),
                request(
                    "POST",
                    &format!("/api/terminals/{id}/write"),
                    Some("alice"),
                    Some(json!({ "data": "echo hi\r" })),
                ),
            )
            .await,
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(body["ok"], true);
        let handle = control.handle_ref(&id).expect("handle");
        assert_eq!(handle.writes(), vec!["echo hi\r".to_string()]);
    }

    #[tokio::test]
    async fn resize_clamps_bounds_and_reports_effective_size() {
        let control = FakeControl::new();
        let routes = routes_with(control.clone());
        let (_, body) = create(&routes, "alice", json!({})).await;
        let id = body["id"].as_str().expect("terminal id").to_string();

        let (status, body) = decode(
            resize_terminal(
                State(routes),
                Path(id.clone()),
                request(
                    "POST",
                    &format!("/api/terminals/{id}/resize"),
                    Some("alice"),
                    Some(json!({ "cols": 0, "rows": 70000 })),
                ),
            )
            .await,
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(body["cols"], 1);
        assert_eq!(body["rows"], u16::MAX);
        let handle = control.handle_ref(&id).expect("handle");
        assert_eq!(handle.resizes(), vec![(1, u16::MAX)]);
    }

    #[tokio::test]
    async fn execute_requires_command() {
        let control = FakeControl::new();
        let routes = routes_with(control);
        let (_, body) = create(&routes, "alice", json!({})).await;
        let id = body["id"].as_str().expect("terminal id").to_string();

        let (status, body) = decode(
            execute_in_terminal(
                State(routes),
                Path(id.clone()),
                request(
                    "POST",
                    &format!("/api/terminals/{id}/execute"),
                    Some("alice"),
                    Some(json!({ "command": "   " })),
                ),
            )
            .await,
        )
        .await;
        assert_eq!(status, 400);
        assert_eq!(body["error"], "VALIDATION_ERROR");
        assert_eq!(body["details"], "command is required");
    }

    #[tokio::test]
    async fn execute_returns_cleaned_output_and_exit_code() {
        let control = FakeControl::new();
        let routes = routes_with(control.clone());
        let (_, body) = create(&routes, "alice", json!({})).await;
        let id = body["id"].as_str().expect("terminal id").to_string();

        // Re-register with a handle that produces terminal-ish output.
        let handle = Arc::new(FakeHandle::with_run(Box::new(|request| {
            Ok(TerminalRunOutcome {
                raw_output: format!(
                    "{}\r\n\u{1b}[32mgreened\u{1b}[0m\r\n{}\r\n$ ",
                    request.command, request.marker
                ),
                exit_code: Some(7),
                timed_out: false,
            })
        })));
        control.handles.lock().expect("handles").insert(
            id.clone(),
            (routes.registry().surface(&id).unwrap(), handle.clone()),
        );

        let (status, body) = decode(
            execute_in_terminal(
                State(routes),
                Path(id.clone()),
                request(
                    "POST",
                    &format!("/api/terminals/{id}/execute"),
                    Some("alice"),
                    Some(json!({ "command": "printf greened" })),
                ),
            )
            .await,
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(body["ok"], false);
        assert_eq!(body["message"], "Command failed (exit code 7)");
        assert_eq!(body["output"], "greened");
        assert_eq!(body["exitCode"], 7);
        assert_eq!(body["timedOut"], false);
        let runs = handle.runs();
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].0, "printf greened");
        assert_eq!(runs[0].1, 3_600_000.0);
    }

    #[tokio::test]
    async fn execute_truncates_oversized_output_and_flags_timeouts() {
        let control = FakeControl::new();
        let routes = routes_with(control.clone());
        let (_, body) = create(&routes, "alice", json!({})).await;
        let id = body["id"].as_str().expect("terminal id").to_string();

        let handle = Arc::new(FakeHandle::with_run(Box::new(|request| {
            assert_eq!(request.timeout_ms, 5.0);
            Ok(TerminalRunOutcome {
                raw_output: format!("{}{}\r\n", "x".repeat(MAX_OUTPUT_CHARS + 5), request.marker),
                exit_code: None,
                timed_out: true,
            })
        })));
        control.handles.lock().expect("handles").insert(
            id.clone(),
            (routes.registry().surface(&id).unwrap(), handle),
        );

        let (status, body) = decode(
            execute_in_terminal(
                State(routes),
                Path(id.clone()),
                request(
                    "POST",
                    &format!("/api/terminals/{id}/execute"),
                    Some("alice"),
                    Some(json!({ "command": "yes", "timeout": 5 })),
                ),
            )
            .await,
        )
        .await;
        assert_eq!(status, 200);
        assert!(
            body["output"]
                .as_str()
                .expect("output")
                .starts_with(TRUNCATION_NOTICE)
        );
        assert_eq!(body["timedOut"], true);
        assert_eq!(body["ok"], false);
        assert!(
            body["message"]
                .as_str()
                .expect("message")
                .starts_with("Command timed out after ")
        );
        assert!(body["exitCode"].is_null());
    }

    #[tokio::test]
    async fn delete_stops_terminal_and_clears_registry() {
        let control = FakeControl::new();
        let routes = routes_with(control.clone());
        let (_, body) = create(&routes, "alice", json!({})).await;
        let id = body["id"].as_str().expect("terminal id").to_string();

        let (status, body) = decode(
            delete_terminal(
                State(routes.clone()),
                Path(id.clone()),
                request(
                    "DELETE",
                    &format!("/api/terminals/{id}"),
                    Some("alice"),
                    None,
                ),
            )
            .await,
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(body["ok"], true);
        assert!(routes.registry().surface(&id).is_none());

        let (status, _) = decode(
            delete_terminal(
                State(routes),
                Path(id),
                request("DELETE", "/api/terminals/gone", Some("alice"), None),
            )
            .await,
        )
        .await;
        assert_eq!(status, 404);
    }
}
