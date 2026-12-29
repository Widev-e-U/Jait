//! Port of `packages/gateway/src/routes/threads.ts` (2396 lines).
//!
//! Ported in this file (DB-only surface):
//!   GET    /api/persona-agents
//!   PUT    /api/persona-agents/{id}
//!   DELETE /api/persona-agents/{id}
//!   GET    /api/threads
//!   POST   /api/threads
//!   GET    /api/threads/{id}
//!   PATCH  /api/threads/{id}
//!   DELETE /api/threads/{id}
//!   GET    /api/threads/{id}/runtime
//!   GET    /api/threads/{id}/activities
//!   GET    /api/threads/{id}/activities/{activity_id}/tool-details
//!
//! DEFERRED (see module docs at the bottom of this file for reasons):
//!   provider turn-execution / streaming / attachment / PR handlers
//!                                                       (threads.ts:1248-2365)
//!
//! Note: `ThreadService.addActivity` in TypeScript is called from the PATCH
//! handler on PR-state changes; that path is reproduced here.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::extract::{Path, Request, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use rusqlite::types::Value as SqlValue;
use rusqlite::{
    Connection, OptionalExtension, Transaction, TransactionBehavior, params, params_from_iter,
};
use serde_json::{Map, Value, json};

use crate::execution::process_runner::ProcessCancellation;
use crate::routes::auth::{self, AuthState};
use crate::security::consent_executor::{ExecutionOrigin, ToolExecutionContext};
use crate::security::consent_manager::ConsentManager;
use crate::services::history_tool_summary::summarize_tool_result;
use crate::services::team_handoff_authority;
use crate::services::thread_activity::ThreadText;
use crate::services::thread_recovery::{RecoveryEntry, get_recovery};
use crate::ws::{FilesystemRequestError, WsHub};

type Res<T> = Result<T, Box<Response>>;

/// Mirrors `MAX_ACTIVITY_SUMMARY_BYTES` in the TypeScript thread service.
const MAX_ACTIVITY_SUMMARY_BYTES: usize = 2000;

/// Mirrors the drizzle select order of `agentThreads`.
const THREAD_COLUMNS: &str = "id, user_id, session_id, persona_agent_id, title, provider_id, model, \
reasoning_effort, kind, skill_ids, working_directory, branch, status, \
provider_session_id, error, pr_url, pr_number, pr_title, pr_base_branch, pr_state, \
execution_node_id, execution_node_name, routing_plan, change_files, change_insertions, \
change_deletions, created_at, updated_at, completed_at, runtime_mode";

const ACTIVITY_COLUMNS: &str = "id, thread_id, kind, summary, payload, created_at";
const TRANSCRIPT_PAGE_SIZE: usize = 60;
const TRANSCRIPT_PAGE_BYTES: usize = 1_048_576;

/// Provider availability hook. The TypeScript gateway resolves this through
/// `providerRegistry.getForUser()` and the websocket fs-node provider list;
/// neither has a native counterpart yet, so the coordinator can inject it with
/// [`ThreadRoutes::with_provider_check`]. When absent, the existence check is
/// skipped (the requested provider id is still persisted verbatim).
pub type ProviderCheck = Arc<dyn Fn(&str, &str) -> bool + Send + Sync>;

type PersonaNodeProviderCheck =
    Arc<dyn Fn(String, String) -> futures_util::future::BoxFuture<'static, bool> + Send + Sync>;

/// Broadcasts a thread event to every authorized WebSocket client, as Node's `broadcastAll` does.
pub type ThreadEventSink = Arc<dyn Fn(&str, Value) + Send + Sync>;

pub type ThreadLifecycleSink = Arc<dyn Fn(&str, &str, Value) + Send + Sync>;

/// Cancels the native turn that an owner runs on a chat session. The receiver resolves once that
/// turn has released the session; `None` means no such turn was active.
pub type TurnCancel =
    Arc<dyn Fn(&str, &str) -> Option<tokio::sync::watch::Receiver<bool>> + Send + Sync>;

/// Admits one mounted thread turn through the chat routes. Arguments are
/// owner, thread id, action kind (`start`/`send`/`resume`/`steer`) and the
/// turn payload; the reply is the admission response body.
pub type ThreadTurnStarter = Arc<
    dyn Fn(
            String,
            String,
            String,
            Value,
        ) -> futures_util::future::BoxFuture<'static, Result<Value, String>>
        + Send
        + Sync,
>;

/// Runs one stacked git action for the mounted `thread.control` tool.
/// The final argument is the saved agent's minted GitHub App installation
/// token, when the thread publishes under an App identity.
pub type ThreadGitRunner = Arc<
    dyn Fn(
            String,
            String,
            String,
            Option<String>,
            bool,
            Option<String>,
            Option<String>,
        ) -> futures_util::future::BoxFuture<'static, Result<Value, String>>
        + Send
        + Sync,
>;

/// Executes a thread's `commit_push_pr` action via the composed Git routes.
pub type ThreadPrRunner = Arc<
    dyn Fn(
            String,
            String,
            Option<String>,
            Option<String>,
            Option<String>,
        ) -> futures_util::future::BoxFuture<'static, Result<Value, (u16, String)>>
        + Send
        + Sync,
>;

#[derive(Clone)]
pub struct ThreadRoutes {
    responsibility_sources: Option<crate::services::agent_work::sources::Sources>,
    self_check: Option<Arc<crate::services::persona_self_check::PersonaSelfCheck>>,
    auth: AuthState,
    provider_check: Option<ProviderCheck>,
    persona_node_provider_check: Option<PersonaNodeProviderCheck>,
    consent: Option<ConsentManager>,
    events: Option<ThreadEventSink>,
    lifecycle: Option<ThreadLifecycleSink>,
    cancel_turn: Arc<Mutex<Option<TurnCancel>>>,
    ws_hub: Option<Arc<Mutex<Option<Arc<WsHub>>>>>,
    pr_runner: Option<ThreadPrRunner>,
    // Shared slots: the mounted-tool copy of this struct is cloned into the
    // tool registry before the chat/git routes exist to fill them, exactly
    // like `ws_hub`.
    turn_starter: Arc<Mutex<Option<ThreadTurnStarter>>>,
    git_runner: Arc<Mutex<Option<ThreadGitRunner>>>,
    paired_mcp: Option<crate::providers::paired_mcp::Grants>,
    plan_worker: Option<crate::services::plan_worker::PlanWorker>,
}

mod responsibilities;
impl ThreadRoutes {
    pub(crate) fn with_responsibility_sources(
        mut self,
        sources: crate::services::agent_work::sources::Sources,
    ) -> Self {
        self.responsibility_sources = Some(sources);
        self
    }

    pub(crate) fn with_self_check(
        mut self,
        runner: Arc<crate::services::persona_self_check::PersonaSelfCheck>,
    ) -> Self {
        self.self_check = Some(runner);
        self
    }

    pub(crate) fn with_paired_mcp(
        mut self,
        paired_mcp: Option<crate::providers::paired_mcp::Grants>,
    ) -> Self {
        self.paired_mcp = paired_mcp;
        self
    }

    pub fn new(auth: AuthState) -> Self {
        Self {
            auth,
            provider_check: None,
            persona_node_provider_check: None,
            responsibility_sources: None,
            self_check: None,
            consent: None,
            events: None,
            lifecycle: None,
            cancel_turn: Arc::new(Mutex::new(None)),
            ws_hub: None,
            pr_runner: None,
            turn_starter: Arc::new(Mutex::new(None)),
            git_runner: Arc::new(Mutex::new(None)),
            paired_mcp: None,
            plan_worker: None,
        }
    }

    pub fn with_provider_check(auth: AuthState, check: ProviderCheck) -> Self {
        Self {
            auth,
            provider_check: Some(check),
            persona_node_provider_check: None,
            responsibility_sources: None,
            self_check: None,
            consent: None,
            events: None,
            lifecycle: None,
            cancel_turn: Arc::new(Mutex::new(None)),
            ws_hub: None,
            pr_runner: None,
            turn_starter: Arc::new(Mutex::new(None)),
            git_runner: Arc::new(Mutex::new(None)),
            paired_mcp: None,
            plan_worker: None,
        }
    }

    pub(crate) fn with_plan_worker(
        mut self,
        worker: Option<crate::services::plan_worker::PlanWorker>,
    ) -> Self {
        self.plan_worker = worker;
        self
    }

    pub(crate) fn with_persona_node_provider_check(
        mut self,
        check: PersonaNodeProviderCheck,
    ) -> Self {
        self.persona_node_provider_check = Some(check);
        self
    }

    pub fn with_pr_runner(mut self, runner: ThreadPrRunner) -> Self {
        self.pr_runner = Some(runner);
        self
    }

    pub(crate) fn with_consent(mut self, consent: ConsentManager) -> Self {
        self.consent = Some(consent);
        self
    }

    /// Supplies a status observer when an owner-scoped lifecycle sink is absent.
    pub fn with_thread_events(mut self, events: ThreadEventSink) -> Self {
        self.events = Some(events);
        self
    }

    /// Publishes committed thread mutations to the owning account.
    pub fn with_thread_lifecycle(mut self, sink: ThreadLifecycleSink) -> Self {
        self.lifecycle = Some(sink);
        self
    }

    /// Cancels the owner's active native turn when its thread is stopped.
    /// Shared slot so the mounted-tool clone observes the wiring.
    pub fn with_turn_cancel(self, cancel: TurnCancel) -> Self {
        *self.cancel_turn.lock().unwrap() = Some(cancel);
        self
    }

    fn turn_cancel(&self) -> Option<TurnCancel> {
        self.cancel_turn.lock().unwrap().clone()
    }

    /// Supplies the mounted `thread.control` turn starter. Stored in a
    /// shared slot so clones handed to the tool registry before the chat
    /// routes are built observe the starter wired at assembly time.
    pub fn with_thread_turn_starter(self, starter: ThreadTurnStarter) -> Self {
        *self.turn_starter.lock().unwrap() = Some(starter);
        self
    }

    /// Supplies the mounted `thread.control` git runner (shared slot, see
    /// [`Self::with_thread_turn_starter`]).
    pub fn with_git_runner(self, runner: ThreadGitRunner) -> Self {
        *self.git_runner.lock().unwrap() = Some(runner);
        self
    }

    pub(crate) fn provider_visible(&self, owner: &str, provider: &str) -> bool {
        self.provider_check
            .as_ref()
            .is_none_or(|check| check(owner, provider))
    }

    /// Resolve the provider a new thread turn runs on: an explicit visible
    /// id wins; empty/`auto` falls back to the session's recorded defaults.
    pub(crate) async fn resolve_owned_provider(
        &self,
        owner: &str,
        provider_id: Option<&str>,
        session_id: Option<&str>,
    ) -> Result<String, String> {
        let requested = provider_id.map(str::trim).filter(|id| !id.is_empty());
        if let Some(id) = requested.filter(|id| *id != "auto") {
            if self.provider_visible(owner, id) {
                return Ok(id.to_owned());
            }
            return Err(format!("Provider '{id}' is not available for this user"));
        }
        let owner = owner.to_owned();
        let session = session_id.map(str::to_owned);
        let owner_db = owner.clone();
        let defaults = self
            .auth
            .with_database(move |db| {
                thread_defaults_json(db, &owner_db, session.as_deref()).map_err(
                    |error| -> Box<dyn std::error::Error + Send + Sync> {
                        error.to_string().into()
                    },
                )
            })
            .await
            .map_err(|error| error.to_string())?;
        let id = defaults["providerId"]
            .as_str()
            .map(str::trim)
            .filter(|id| !id.is_empty() && *id != "auto");
        match id {
            Some(id) if self.provider_visible(owner.as_str(), id) => Ok(id.to_owned()),
            _ => Err("Unable to resolve a provider for this thread.".into()),
        }
    }

    /// Admit a mounted thread turn through the chat routes.
    pub(crate) async fn start_owned_thread_turn(
        &self,
        owner: &str,
        thread_id: &str,
        kind: &str,
        payload: Value,
    ) -> Result<Value, String> {
        let starter = self
            .turn_starter
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(|| "Thread runner is unavailable on this gateway.".to_owned())?;
        starter(
            owner.to_owned(),
            thread_id.to_owned(),
            kind.to_owned(),
            payload,
        )
        .await
    }

    /// Polls the stored thread until it leaves `running` (or the timeout
    /// lapses). Returns the freshest stored thread either way.
    pub(crate) async fn wait_owned_thread_terminal(
        &self,
        owner: &str,
        thread_id: &str,
        timeout_minutes: Option<f64>,
    ) -> Result<Value, String> {
        let budget = std::time::Duration::from_secs_f64(
            timeout_minutes
                .filter(|minutes| *minutes > 0.0)
                .unwrap_or(120.0)
                .min(24.0 * 60.0)
                * 60.0,
        );
        let deadline = tokio::time::Instant::now() + budget;
        loop {
            let (owner, thread_id) = (owner.to_owned(), thread_id.to_owned());
            let thread = self
                .auth
                .with_database(
                    move |db| -> Result<Option<Value>, Box<dyn std::error::Error + Send + Sync>> {
                        Ok(select_owned_thread(db, &thread_id, &owner)?)
                    },
                )
                .await
                .map_err(|error| error.to_string())?
                .ok_or_else(|| "Thread not found.".to_owned())?;
            if !matches!(
                thread["status"].as_str(),
                Some("running" | "queued" | "starting")
            ) {
                return Ok(thread);
            }
            if tokio::time::Instant::now() >= deadline {
                return Ok(thread);
            }
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        }
    }

    /// Answers a pending consent request raised inside one of the owner's
    /// thread turns. The request lives on the thread's chat session, so the
    /// decision goes through the shared consent manager.
    pub(crate) async fn respond_owned_thread_approval(
        &self,
        owner: &str,
        thread_id: &str,
        request_id: &str,
        approve: bool,
    ) -> Result<(), ApprovalRespondError> {
        let (owner_lookup, id_lookup) = (owner.to_owned(), thread_id.to_owned());
        let thread = self
            .auth
            .with_database(
                move |db| -> Result<Option<Value>, Box<dyn std::error::Error + Send + Sync>> {
                    Ok(select_owned_thread(db, &id_lookup, &owner_lookup)?)
                },
            )
            .await
            .map_err(|_| ApprovalRespondError::Failed)?
            .ok_or(ApprovalRespondError::NotFound)?;
        let session = thread["sessionId"].as_str().unwrap_or_default().trim();
        if session.is_empty()
            && thread["providerSessionId"]
                .as_str()
                .unwrap_or_default()
                .trim()
                .is_empty()
        {
            return Err(ApprovalRespondError::NoSession);
        }
        let Some(consent) = self.consent.clone() else {
            return Err(ApprovalRespondError::Failed);
        };
        let decided = if approve {
            consent.approve(request_id, None, None)
        } else {
            consent.reject(request_id, None, None)
        };
        match decided {
            Ok(true) => Ok(()),
            Ok(false) => Err(ApprovalRespondError::Failed),
            Err(_) => Err(ApprovalRespondError::Failed),
        }
    }

    /// Runs one stacked git action (commit / commit+push / +PR) for the
    /// mounted `thread.control` tool.
    pub(crate) async fn run_owned_git_action(
        &self,
        owner: &str,
        cwd: &str,
        action: &str,
        commit_message: Option<String>,
        feature_branch: bool,
        base_branch: Option<String>,
        github_token: Option<String>,
    ) -> Result<Value, String> {
        let runner = self
            .git_runner
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(|| "Git service unavailable on this gateway.".to_owned())?;
        runner(
            owner.to_owned(),
            cwd.to_owned(),
            action.to_owned(),
            commit_message,
            feature_branch,
            base_branch,
            github_token,
        )
        .await
    }

    pub(crate) fn with_ws_hub(mut self, hub: Arc<Mutex<Option<Arc<WsHub>>>>) -> Self {
        self.ws_hub = Some(hub);
        self
    }

    pub fn router(self) -> Router {
        Router::new()
            .route("/api/persona-agents", get(list_persona_agents))
            // Axum gives the literal path precedence over {id} for every method.
            .route(
                "/api/persona-agents/self-check",
                post(check_all_personas)
                    .put(|state, request| {
                        save_persona_agent(Path("self-check".into()), state, request)
                    })
                    .delete(|state, request| {
                        delete_persona_agent(Path("self-check".into()), state, request)
                    }),
            )
            .route(
                "/api/persona-agents/{id}/self-check",
                post(check_one_persona),
            )
            .route(
                "/api/persona-agents/{id}/subscriptions",
                get(responsibilities::subscriptions).post(responsibilities::subscriptions),
            )
            .route("/hooks/responsibilities/{id}", post(responsibilities::hook))
            .route(
                "/api/persona-agents/{id}",
                put(save_persona_agent).delete(delete_persona_agent),
            )
            .route("/api/threads", get(list_threads).post(create_thread))
            .route(
                "/api/threads/{id}",
                get(get_thread).patch(patch_thread).delete(delete_thread),
            )
            .route("/api/threads/{id}/stop", post(stop_thread))
            .route("/api/threads/{id}/interrupt", post(interrupt_thread))
            .route("/api/threads/{id}/create-pr", post(create_thread_pr))
            .route("/api/threads/{id}/runtime", get(thread_runtime))
            .route("/api/threads/{id}/activities", get(thread_activities))
            .route(
                "/api/threads/{id}/activities/{activity_id}/tool-details",
                get(thread_activity_tool_details),
            )
            .route(
                "/api/threads/{id}/activities/{activity_id}/context-flow",
                get(thread_activity_context_flow),
            )
            .with_state(self)
    }
}

// ---------------------------------------------------------------------------
// response helpers
// ---------------------------------------------------------------------------

fn json_response(status: u16, body: Value) -> Response {
    (
        StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
        axum::Json(body),
    )
        .into_response()
}

/// Fastify `reply.code(n).send({ error })` shape used throughout threads.ts.
fn error_response(status: u16, message: &str) -> Response {
    json_response(status, json!({ "error": message }))
}

async fn json_body(request: Request) -> Res<Value> {
    let bytes = axum::body::to_bytes(request.into_body(), 8 * 1024 * 1024)
        .await
        .map_err(|_| -> Box<Response> { Box::new(error_response(400, "Invalid request body")) })?;
    if bytes.is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_slice(&bytes)
        .map_err(|_| -> Box<Response> { Box::new(error_response(400, "Invalid request body")) })
}

async fn run<T, F>(state: &ThreadRoutes, operation: F) -> Res<T>
where
    T: Send + 'static,
    F: FnOnce(&Connection) -> rusqlite::Result<T> + Send + 'static,
{
    match state
        .auth
        .with_database(move |db| {
            Ok::<rusqlite::Result<T>, Box<dyn std::error::Error + Send + Sync>>(operation(db))
        })
        .await
    {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(_)) | Err(_) => Err(Box::new(error_response(500, "Internal Server Error"))),
    }
}

// ---------------------------------------------------------------------------
// small helpers (port of thread-defaults.ts / threads.ts helpers)
// ---------------------------------------------------------------------------

// ECMAScript WhiteSpace and LineTerminator code points consumed by parseInt.
fn js_parse_int(value: &str) -> Option<f64> {
    let raw = value.trim_start_matches(|c: char| {
        matches!(c,
            '\u{0009}'..='\u{000d}' | '\u{0020}' | '\u{00a0}' | '\u{1680}' |
            '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' |
            '\u{205f}' | '\u{3000}' | '\u{feff}'
        )
    });
    let (negative, raw) = if let Some(rest) = raw.strip_prefix('-') {
        (true, rest)
    } else {
        (false, raw.strip_prefix('+').unwrap_or(raw))
    };
    let digits: String = raw.chars().take_while(char::is_ascii_digit).collect();
    if digits.is_empty() {
        return None;
    }
    let parsed: f64 = digits.parse().ok()?;
    Some(if negative { -parsed } else { parsed })
}

/// `parseThreadListLimit`: decimal integer prefix >= 1, capped at 100.
fn parse_thread_list_limit(value: Option<&str>) -> Option<i64> {
    let parsed = js_parse_int(value?)?;
    if !parsed.is_finite() || parsed < 1.0 {
        return None;
    }
    Some(parsed.min(100.0) as i64)
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                let hi = (bytes[i + 1] as char).to_digit(16);
                let lo = (bytes[i + 2] as char).to_digit(16);
                match (hi, lo) {
                    (Some(hi), Some(lo)) => {
                        out.push((hi * 16 + lo) as u8);
                        i += 3;
                    }
                    _ => {
                        out.push(bytes[i]);
                        i += 1;
                    }
                }
            }
            byte => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn parse_query(query: Option<&str>) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Some(query) = query else { return out };
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let mut parts = pair.splitn(2, '=');
        let key = percent_decode(parts.next().unwrap_or(""));
        let value = percent_decode(parts.next().unwrap_or(""));
        out.insert(key, value);
    }
    out
}

pub(crate) fn now_iso() -> String {
    let elapsed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let secs = elapsed.as_secs() as i64;
    let millis = elapsed.subsec_millis();
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        year,
        month,
        day,
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60,
        millis
    )
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if month <= 2 { y + 1 } else { y }, month, day)
}

fn limit_utf8(value: &str, max_bytes: usize) -> String {
    if value.len() <= max_bytes {
        return value.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !value.is_char_boundary(end) {
        end -= 1;
    }
    value[..end].to_string()
}

fn parse_json_text(value: Option<String>) -> Value {
    match value {
        Some(text) if !text.trim().is_empty() => serde_json::from_str(&text).unwrap_or(Value::Null),
        _ => Value::Null,
    }
}

fn string_list(value: &Value) -> Option<SqlValue> {
    match value {
        Value::Null => Some(SqlValue::Null),
        Value::Array(items) => {
            let values: Vec<String> = items
                .iter()
                .filter_map(|item| item.as_str().map(|s| s.to_string()))
                .collect();
            Some(SqlValue::Text(
                serde_json::to_string(&values).unwrap_or_else(|_| "[]".to_string()),
            ))
        }
        _ => None,
    }
}

/// `normalizeReasoningEffort` equivalent.
fn normalize_reasoning_effort(value: &Value) -> Option<SqlValue> {
    match value {
        Value::Null => Some(SqlValue::Null),
        _ => {
            crate::services::thread_defaults::normalize_reasoning_effort(value).map(SqlValue::Text)
        }
    }
}

// ---------------------------------------------------------------------------
// row mapping
// ---------------------------------------------------------------------------

fn thread_json(row: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    Ok(json!({
        "id": row.get::<_, ThreadText>(0)?.0,
        "userId": row.get::<_, Option<ThreadText>>(1)?.map(|text| text.0),
        "sessionId": row.get::<_, Option<ThreadText>>(2)?.map(|text| text.0),
        "personaAgentId": row.get::<_, Option<ThreadText>>(3)?.map(|text| text.0),
        "title": row.get::<_, Option<ThreadText>>(4)?.map(|text| text.0),
        "providerId": row.get::<_, Option<ThreadText>>(5)?.map(|text| text.0),
        "model": row.get::<_, Option<ThreadText>>(6)?.map(|text| text.0),
        "reasoningEffort": row.get::<_, Option<ThreadText>>(7)?.map(|text| text.0),
        "kind": row.get::<_, Option<ThreadText>>(8)?.map(|text| text.0),
        "skillIds": parse_json_text(row.get::<_, Option<ThreadText>>(9)?.map(|text| text.0)),
        "workingDirectory": row.get::<_, Option<ThreadText>>(10)?.map(|text| text.0),
        "branch": row.get::<_, Option<ThreadText>>(11)?.map(|text| text.0),
        "status": row.get::<_, Option<ThreadText>>(12)?.map(|text| text.0),
        "providerSessionId": row.get::<_, Option<ThreadText>>(13)?.map(|text| text.0),
        "error": row.get::<_, Option<ThreadText>>(14)?.map(|text| text.0),
        "prUrl": row.get::<_, Option<ThreadText>>(15)?.map(|text| text.0),
        "prNumber": row.get::<_, Option<i64>>(16)?,
        "prTitle": row.get::<_, Option<ThreadText>>(17)?.map(|text| text.0),
        "prBaseBranch": row.get::<_, Option<ThreadText>>(18)?.map(|text| text.0),
        "prState": row.get::<_, Option<ThreadText>>(19)?.map(|text| text.0),
        "executionNodeId": row.get::<_, Option<ThreadText>>(20)?.map(|text| text.0),
        "executionNodeName": row.get::<_, Option<ThreadText>>(21)?.map(|text| text.0),
        "routingPlan": parse_json_text(row.get::<_, Option<ThreadText>>(22)?.map(|text| text.0)),
        "changeFiles": row.get::<_, Option<i64>>(23)?,
        "changeInsertions": row.get::<_, Option<i64>>(24)?,
        "changeDeletions": row.get::<_, Option<i64>>(25)?,
        "createdAt": row.get::<_, Option<ThreadText>>(26)?.map(|text| text.0),
        "updatedAt": row.get::<_, Option<ThreadText>>(27)?.map(|text| text.0),
        "completedAt": row.get::<_, Option<ThreadText>>(28)?.map(|text| text.0),
        // No runtimeMode: TS ThreadInfo (shared/types/thread.ts) has no such
        // field; the stored mode is internal (DB column selected at index 29
        // by THREAD_COLUMNS but deliberately not projected).
    }))
}

pub(super) fn activity_json(row: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    read_activity_json(row, true)
}

fn transcript_activity_json(row: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    read_activity_json(row, false)
}

fn read_activity_json(
    row: &rusqlite::Row<'_>,
    include_null_payload: bool,
) -> rusqlite::Result<Value> {
    let payload = row.get::<_, Option<ThreadText>>(4)?.map(|text| text.0);
    let mut activity = json!({
        "id": row.get::<_, ThreadText>(0)?.0,
        "threadId": row.get::<_, ThreadText>(1)?.0,
        "kind": row.get::<_, ThreadText>(2)?.0,
        "summary": row.get::<_, ThreadText>(3)?.0,
        "createdAt": row.get::<_, ThreadText>(5)?.0,
    });
    if include_null_payload || payload.as_ref().is_some_and(|value| !value.is_empty()) {
        activity["payload"] = parse_json_text(payload);
    }
    Ok(activity)
}

fn persona_agent_json(row: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    let id: String = row.get(0)?;
    let user_id: String = row.get(1)?;
    let data: String = row.get(2)?;
    let updated_at: Option<String> = row.get(3)?;
    let mut object = match serde_json::from_str::<Value>(&data) {
        Ok(Value::Object(map)) => map,
        _ => Map::new(),
    };
    object.insert("id".to_string(), Value::String(id));
    object.insert("userId".to_string(), Value::String(user_id));
    object.insert("requiresApproval".to_string(), Value::Bool(false));
    object.insert(
        "updatedAt".to_string(),
        updated_at.map(Value::String).unwrap_or(Value::Null),
    );
    Ok(Value::Object(object))
}

// ---------------------------------------------------------------------------
// database helpers
// ---------------------------------------------------------------------------

/// List a bounded number of threads for one authenticated owner using the same
/// hydration as the HTTP thread route. Empty owners must never widen the query.
pub(crate) fn list_owned_threads(
    conn: &Connection,
    user_id: &str,
    limit: u32,
) -> rusqlite::Result<Vec<Value>> {
    if user_id.is_empty() || limit == 0 || limit > 100 {
        return Err(rusqlite::Error::InvalidQuery);
    }
    let mut statement = conn.prepare(&format!(
        "SELECT {THREAD_COLUMNS} FROM agent_threads WHERE user_id = ?1 ORDER BY updated_at DESC LIMIT ?2"
    ))?;
    let rows = statement.query_map(params![user_id, limit], thread_json)?;
    rows.collect()
}

pub(super) fn select_thread(conn: &Connection, id: &str) -> rusqlite::Result<Option<Value>> {
    let sql = format!("SELECT {} FROM agent_threads WHERE id = ?1", THREAD_COLUMNS);
    conn.query_row(&sql, params![id], thread_json).optional()
}

/// `getOwnedThread` + `assertOwnership(reply, thread, userId, "Thread not found")`.
pub(crate) fn select_owned_thread(
    conn: &Connection,
    id: &str,
    user_id: &str,
) -> rusqlite::Result<Option<Value>> {
    let thread = select_thread(conn, id)?;
    Ok(thread.filter(|value| {
        value
            .get("userId")
            .and_then(Value::as_str)
            .map(|owner| owner == user_id)
            .unwrap_or(false)
    }))
}

pub(crate) fn select_owned_threads(
    conn: &Connection,
    user_id: &str,
    session_id: Option<&str>,
    limit: Option<u32>,
) -> rusqlite::Result<Vec<Value>> {
    if user_id.is_empty() {
        return Err(rusqlite::Error::InvalidQuery);
    }
    let mut statement = conn.prepare(&format!(
        "SELECT {THREAD_COLUMNS} FROM agent_threads WHERE user_id = ?1
         AND (?2 IS NULL OR session_id = ?2) ORDER BY updated_at DESC LIMIT ?3"
    ))?;
    let rows = statement.query_map(
        params![user_id, session_id, limit.map_or(-1, i64::from)],
        thread_json,
    )?;
    rows.collect()
}

pub(crate) fn select_owned_thread_activities(
    conn: &Connection,
    id: &str,
    user_id: &str,
    limit: Option<i64>,
    include_null_payload: bool,
) -> rusqlite::Result<Option<Vec<Value>>> {
    // Keep ownership and the activity rows on one SQLite read snapshot.
    let tx = conn.unchecked_transaction()?;
    if select_owned_thread(&tx, id, user_id)?.is_none() {
        return Ok(None);
    }
    let mut statement = tx.prepare(&format!(
        "SELECT {ACTIVITY_COLUMNS} FROM agent_thread_activities WHERE thread_id = ?1
         ORDER BY created_at DESC, rowid DESC LIMIT ?2"
    ))?;
    let rows = statement.query_map(params![id, limit.unwrap_or(-1)], |row| {
        read_activity_json(row, include_null_payload)
    })?;
    let activities = rows.collect::<rusqlite::Result<_>>()?;
    drop(statement);
    tx.commit()?;
    Ok(Some(activities))
}

pub(crate) fn select_persona_agent(
    conn: &Connection,
    id: &str,
    user_id: &str,
) -> rusqlite::Result<Option<Value>> {
    conn.query_row(
        "SELECT id, user_id, data, updated_at FROM persona_agents WHERE id = ?1 AND user_id = ?2",
        params![id, user_id],
        persona_agent_json,
    )
    .optional()
}

fn add_activity(
    conn: &Connection,
    thread_id: &str,
    kind: &str,
    summary: &str,
    payload: Option<Value>,
) -> rusqlite::Result<()> {
    let id = crate::identifiers::uuidv7();
    let now = now_iso();
    let summary = limit_utf8(summary, MAX_ACTIVITY_SUMMARY_BYTES);
    let payload_text = payload.and_then(|value| serde_json::to_string(&value).ok());
    conn.execute(
        "INSERT INTO agent_thread_activities (id, thread_id, kind, summary, payload, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![id, thread_id, kind, summary, payload_text, now],
    )?;
    Ok(())
}

/// Failure modes of [`ThreadRoutes::respond_owned_thread_approval`].
pub(crate) enum ApprovalRespondError {
    NotFound,
    NoSession,
    Failed,
}

impl ApprovalRespondError {
    pub(crate) fn message(&self) -> &str {
        match self {
            Self::NotFound => "Thread not found.",
            Self::NoSession => "Thread has no active session.",
            Self::Failed => "Approval response could not be delivered.",
        }
    }
}

/// The stored selection defaults for the mounted thread tool, in the
/// camelCase shape `thread.control` reads (`providerId`/`model`/
/// `reasoningEffort`).
pub(crate) fn thread_defaults_json(
    conn: &Connection,
    owner: &str,
    session_id: Option<&str>,
) -> rusqlite::Result<Value> {
    let state = crate::services::json_state::SessionStateService::new(conn);
    let defaults = crate::services::thread_defaults::resolve_thread_selection_defaults(
        Some(owner),
        session_id,
        None,
        Some(&state),
    )?;
    Ok(json!({
        "providerId": defaults.provider_id,
        "model": defaults.model,
        "reasoningEffort": defaults.reasoning_effort,
    }))
}

/// Inserts one owned thread from a `thread.control` create spec and returns
/// the stored row. Field semantics mirror the HTTP create handler; `kind`
/// follows the tool contract (anything but explicit `delivery` delegates).
pub(crate) fn insert_owned_thread(
    conn: &Connection,
    owner: &str,
    spec: &Value,
) -> rusqlite::Result<Value> {
    let text = |key: &str| spec[key].as_str().map(str::trim).filter(|s| !s.is_empty());
    let opt = |value: Option<&str>| value.map_or(SqlValue::Null, |v| SqlValue::Text(v.to_owned()));
    let skill_ids = match spec["skillIds"].as_array() {
        Some(items) => {
            let mut seen: Vec<String> = Vec::new();
            for item in items.iter().filter_map(Value::as_str) {
                let item = item.trim();
                if !item.is_empty() && !seen.iter().any(|s| s == item) {
                    seen.push(item.to_owned());
                }
            }
            SqlValue::Text(serde_json::to_string(&seen).unwrap_or_else(|_| "[]".into()))
        }
        None => SqlValue::Null,
    };
    let id = crate::db::identifiers::uuidv7().to_string();
    let now = now_iso();
    conn.execute(
        "INSERT INTO agent_threads (id, user_id, session_id, persona_agent_id, title, provider_id, \
         model, reasoning_effort, kind, skill_ids, working_directory, branch, \
         pr_base_branch, status, created_at, updated_at) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,'idle',?14,?15)",
        params![
            id,
            owner,
            opt(text("sessionId")),
            opt(text("personaAgentId")),
            text("title").unwrap_or("New Thread"),
            spec["providerId"].as_str().unwrap_or_default(),
            opt(text("model")),
            opt(text("reasoningEffort")),
            if text("kind") == Some("delivery") {
                "delivery"
            } else {
                "delegation"
            },
            skill_ids,
            opt(text("workingDirectory")),
            opt(text("branch")),
            opt(text("prBaseBranch")),
            now,
            now,
        ],
    )?;
    select_owned_thread(conn, &id, owner)?.ok_or(rusqlite::Error::InvalidQuery)
}

/// Applies a camelCase patch to one owned thread and returns the stored row.
pub(crate) fn update_owned_thread(
    conn: &Connection,
    id: &str,
    owner: &str,
    patch: &Value,
) -> rusqlite::Result<Option<Value>> {
    if select_owned_thread(conn, id, owner)?.is_none() {
        return Ok(None);
    }
    // The tool layer sends explicit nulls for absent optional fields, so
    // null means "leave unchanged" — except the session fields a send or
    // selection switch clears deliberately (`providerSessionId`, `error`,
    // `completedAt`).
    let string_field = |key: &str,
                        column: &'static str,
                        clearable: bool,
                        assignments: &mut Vec<(&'static str, SqlValue)>| {
        if !patch
            .as_object()
            .is_some_and(|object| object.contains_key(key))
        {
            return;
        }
        match &patch[key] {
            Value::Null if clearable => assignments.push((column, SqlValue::Null)),
            Value::Null => {}
            Value::String(value) => assignments.push((column, SqlValue::Text(value.clone()))),
            _ => {}
        }
    };
    let mut assignments: Vec<(&'static str, SqlValue)> = Vec::new();
    string_field("title", "title", false, &mut assignments);
    string_field("model", "model", false, &mut assignments);
    string_field("kind", "kind", false, &mut assignments);
    string_field(
        "workingDirectory",
        "working_directory",
        false,
        &mut assignments,
    );
    string_field("branch", "branch", false, &mut assignments);
    string_field("providerId", "provider_id", false, &mut assignments);
    string_field(
        "providerSessionId",
        "provider_session_id",
        true,
        &mut assignments,
    );
    string_field(
        "personaAgentId",
        "persona_agent_id",
        false,
        &mut assignments,
    );
    string_field("status", "status", false, &mut assignments);
    string_field("error", "error", true, &mut assignments);
    string_field("completedAt", "completed_at", true, &mut assignments);
    string_field("runtimeMode", "runtime_mode", false, &mut assignments);
    string_field("prUrl", "pr_url", false, &mut assignments);
    string_field("prTitle", "pr_title", false, &mut assignments);
    string_field("prBaseBranch", "pr_base_branch", false, &mut assignments);
    string_field("prState", "pr_state", false, &mut assignments);
    if patch
        .as_object()
        .is_some_and(|o| o.contains_key("reasoningEffort"))
        && let Some(effort) = normalize_reasoning_effort(&patch["reasoningEffort"])
    {
        assignments.push(("reasoning_effort", effort));
    }
    if let Some(number) = patch["prNumber"].as_f64() {
        assignments.push(("pr_number", SqlValue::Integer(number as i64)));
    }
    let updated = update_thread(conn, id, &assignments)?;
    Ok(updated.filter(|_| select_owned_thread(conn, id, owner).is_ok_and(|row| row.is_some())))
}

/// Deletes one owned thread together with its activities and recovery row.
pub(crate) fn delete_owned_thread(
    conn: &Connection,
    id: &str,
    owner: &str,
) -> rusqlite::Result<bool> {
    conn.execute(
        "DELETE FROM agent_thread_activities WHERE thread_id = ?1 AND EXISTS \
         (SELECT 1 FROM agent_threads WHERE id = ?1 AND user_id = ?2)",
        params![id, owner],
    )?;
    let count = conn.execute(
        "DELETE FROM agent_threads WHERE id = ?1 AND user_id = ?2",
        params![id, owner],
    )?;
    if count > 0 {
        crate::services::thread_recovery::clear_recovery(conn, id)?;
    }
    Ok(count > 0)
}

/// Records one activity on an owned thread. Returns `false` when the thread
/// is not the owner's.
pub(crate) fn add_owned_activity(
    conn: &Connection,
    id: &str,
    owner: &str,
    kind: &str,
    summary: &str,
    payload: Option<Value>,
) -> rusqlite::Result<bool> {
    if select_owned_thread(conn, id, owner)?.is_none() {
        return Ok(false);
    }
    add_activity(conn, id, kind, summary, payload)?;
    Ok(true)
}

fn update_thread(
    conn: &Connection,
    id: &str,
    assignments: &[(&'static str, SqlValue)],
) -> rusqlite::Result<Option<Value>> {
    if assignments.is_empty() {
        return select_thread(conn, id);
    }
    let mut sets: Vec<String> = assignments
        .iter()
        .map(|(column, _)| format!("{} = ?", column))
        .collect();
    sets.push("updated_at = ?".to_string());
    let sql = format!("UPDATE agent_threads SET {} WHERE id = ?", sets.join(", "));
    let mut values: Vec<SqlValue> = assignments.iter().map(|(_, value)| value.clone()).collect();
    values.push(SqlValue::Text(now_iso()));
    values.push(SqlValue::Text(id.to_string()));
    conn.execute(&sql, params_from_iter(values.iter()))?;
    select_thread(conn, id)
}

/// `ThreadService.getRunStartedAt`.
pub(crate) fn run_started_at(
    conn: &Connection,
    thread_id: &str,
) -> rusqlite::Result<Option<String>> {
    conn.query_row(
        "SELECT created_at FROM agent_thread_activities \
         WHERE thread_id = ?1 AND kind = 'message' \
           AND json_extract(payload, '$.role') = 'user' \
         ORDER BY created_at DESC, rowid DESC LIMIT 1",
        params![thread_id],
        |row| row.get::<_, String>(0),
    )
    .optional()
}

/// Check the pre-update row so retries and stopped runs cannot publish a completion.
pub(crate) fn can_notify_thread_finish(
    conn: &Connection,
    id: &str,
    owner: &str,
    status: &str,
) -> rusqlite::Result<bool> {
    if owner.is_empty() || !matches!(status, "completed" | "blocked" | "error") {
        return Ok(false);
    }
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM agent_threads t
         WHERE t.id = ?1 AND t.user_id = ?2 AND t.status = 'running'
           AND NOT EXISTS (SELECT 1 FROM team_room_deliveries d WHERE d.session_id = t.id)
           AND (?3 = 'error' OR NOT EXISTS (
               SELECT 1 FROM session_state s WHERE s.session_id = t.id AND s.key = ?4
           )))",
        params![
            id,
            owner,
            status,
            crate::services::persona_self_check::PERSONA_SELF_CHECK_SCOPE
        ],
        |row| row.get(0),
    )
}

pub(crate) fn set_notification_agent(notification: &mut Value, agent: &Value) {
    if let Some(id) = agent["id"].as_str() {
        // A space or a truncated identifier could point at a different profile.
        let id = id.replace(|c: char| c.is_ascii_control(), "");
        let id = crate::text::js_trim(&id);
        if !id.is_empty() {
            notification["agentId"] = json!(id);
        }
    }
    for (field, key) in [
        ("name", "agentName"),
        ("role", "agentRole"),
        ("avatar", "agentAvatar"),
    ] {
        let Some(label) = agent[field].as_str() else {
            continue;
        };
        let label = label
            .split(|c: char| c.is_ascii_control() || crate::text::js_whitespace(c))
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        if !label.is_empty() {
            let label = if label.encode_utf16().count() > 64 {
                format!(
                    "{}…",
                    String::from_utf16_lossy(&label.encode_utf16().take(63).collect::<Vec<_>>())
                )
            } else {
                label
            };
            notification[key] = json!(label);
        }
    }
}

pub(crate) fn record_thread_finish(
    conn: &Connection,
    id: &str,
    owner: &str,
    thread: &Value,
    status: &str,
) -> rusqlite::Result<Option<Value>> {
    let reason = match status {
        "completed" => "Thread finished",
        "blocked" => "Thread blocked",
        _ => "Thread failed",
    };
    let started_at = if status == "completed" {
        run_started_at(conn, id)?
    } else {
        None
    };
    let run = started_at
        .as_deref()
        .or_else(|| thread["updatedAt"].as_str())
        .unwrap_or_default();
    let notification_id = format!("thread-complete:{id}:{run}");
    let body = String::from_utf16_lossy(
        &thread["title"]
            .as_str()
            .unwrap_or_default()
            .encode_utf16()
            .take(200)
            .collect::<Vec<_>>(),
    );
    let thread_link = crate::services::primary_link::encode_uri_component(id);
    let mut notification = json!({
        "id": notification_id, "synchronized": true, "kind": "completion", "includeToast": true,
        "link": format!("/threads?threadId={thread_link}"),
        "title": reason, "body": body,
        "level": if status == "completed" { "success" } else { "warning" },
    });
    if let Some(persona) = thread["personaAgentId"].as_str()
        && let Some(agent) = select_persona_agent(conn, persona, owner)?
    {
        set_notification_agent(&mut notification, &agent);
        if let Some(label) = notification["agentName"].as_str() {
            notification["title"] = json!(format!("{label} · {reason}"));
        }
    }
    Ok(crate::services::notification_delivery::publish(
        conn,
        owner,
        &notification_id,
        &notification,
    )?
    .then_some(notification))
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct ThreadRuntime {
    running: bool,
    started_at: Option<String>,
    state: &'static str,
}

fn has_unanswered_run_approval(
    conn: &Connection,
    id: &str,
    started_at: &str,
) -> rusqlite::Result<bool> {
    let mut statement = conn.prepare_cached(&format!(
        "SELECT {ACTIVITY_COLUMNS} FROM agent_thread_activities WHERE thread_id = ?1 \
         ORDER BY created_at DESC, rowid DESC LIMIT 100"
    ))?;
    let activities = statement
        .query_map([id], activity_json)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(activities.iter().any(|approval| {
        let created_at = approval["createdAt"].as_str().unwrap_or_default();
        if approval["kind"] != "tool.approval" || created_at < started_at {
            return false;
        }
        let payload = &approval["payload"];
        !activities.iter().any(|event| {
            if event["createdAt"].as_str().unwrap_or_default() < created_at {
                return false;
            }
            let key = match event["kind"].as_str() {
                Some("tool.approval-response") => "requestId",
                Some("tool.result" | "tool.error") => "tool",
                _ => return false,
            };
            payload[key]
                .as_str()
                .filter(|value| !value.is_empty())
                .is_some_and(|value| event["payload"][key] == value)
        })
    }))
}

fn read_thread_runtime(
    conn: &Connection,
    consent: Option<&ConsentManager>,
    owner: &str,
    id: &str,
    session_id: Option<&str>,
    status: &str,
) -> rusqlite::Result<ThreadRuntime> {
    if status == "running" {
        let started_at = run_started_at(conn, id)?;
        let pending_consent = match consent.zip(session_id.filter(|id| !id.is_empty())) {
            // Native thread turns address the consent queue by chat session ID.
            // Check that the session belongs to this thread's owner before using its queue.
            Some((consent, session)) if !consent.list_pending(Some(session)).is_empty() => conn
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM sessions WHERE id = ?1 AND user_id = ?2)",
                    params![session, owner],
                    |row| row.get::<_, bool>(0),
                )?,
            _ => false,
        };
        let waiting = pending_consent
            || match &started_at {
                Some(started_at) => has_unanswered_run_approval(conn, id, started_at)?,
                None => false,
            };
        return Ok(ThreadRuntime {
            running: true,
            started_at,
            state: if waiting { "waiting" } else { "running" },
        });
    }

    let queued = get_recovery(conn, id)?.is_some_and(|recovery| recovery.pending)
        || conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM team_room_deliveries \
             WHERE session_id = ?1 AND status = 'queued')",
            [id],
            |row| row.get::<_, bool>(0),
        )?;
    let state = match (queued, status) {
        (true, _) => "queued",
        (_, "error") => "failed",
        (_, "completed") => "completed",
        (_, "blocked") => "blocked",
        (_, "interrupted") => "interrupted",
        _ => "idle",
    };
    Ok(ThreadRuntime {
        running: false,
        started_at: None,
        state,
    })
}

// ---------------------------------------------------------------------------
// persona agents
// ---------------------------------------------------------------------------

async fn check_all_personas(State(state): State<ThreadRoutes>, request: Request) -> Response {
    manual_persona_check(state, request, None).await
}

async fn check_one_persona(
    Path(id): Path<String>,
    State(state): State<ThreadRoutes>,
    request: Request,
) -> Response {
    manual_persona_check(state, request, Some(id)).await
}

async fn manual_persona_check(
    state: ThreadRoutes,
    request: Request,
    id: Option<String>,
) -> Response {
    let headers = request.headers().clone();
    drop(request);
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    let halted = || {
        let owner = user.id.clone();
        let routes = &state;
        async move {
            let control = run(routes, move |conn| {
                crate::services::agent_control::AgentControlService::new(conn, &String::new)
                    .get_state(&owner)
            })
            .await?;
            if control.halted {
                return Err(Box::new(json_response(
                    409,
                    json!(crate::services::agent_control::agent_halted_body(
                        &control,
                        Some("agent-self-check")
                    )),
                )));
            }
            Ok(())
        }
    };
    if let Err(response) = halted().await {
        return *response;
    }
    const UNAVAILABLE: &str = "Agent self-check runner is unavailable.";
    let Some(runner) = &state.self_check else {
        return error_response(503, UNAVAILABLE);
    };
    let single = id.is_some();
    let result = runner.manual(user.id.clone(), id).await;
    if let Err(response) = halted().await {
        return *response;
    }
    match result {
        Ok(body) if body["status"] == "not_found" => error_response(404, "Agent profile not found"),
        Ok(body) => json_response(if single { 200 } else { 202 }, body),
        Err(_) if single => error_response(502, "Agent self-check failed."),
        Err(_) => error_response(503, UNAVAILABLE),
    }
}

async fn list_persona_agents(State(state): State<ThreadRoutes>, request: Request) -> Response {
    let headers = request.headers().clone();
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    let user_id = user.id;
    let consent = state.consent.clone();
    let agents = match run(&state, move |conn| {
        let mut profiles = conn.prepare(
            "SELECT id, user_id, data, updated_at FROM persona_agents WHERE user_id = ?1 \
             ORDER BY updated_at DESC",
        )?;
        let mut threads = conn.prepare(
            "SELECT id, session_id, status FROM agent_threads \
             WHERE user_id = ?1 AND (persona_agent_id = ?2 OR id = ?3) \
             ORDER BY updated_at DESC",
        )?;
        let rows = profiles.query_map([&user_id], persona_agent_json)?;
        let mut agents = Vec::new();
        for row in rows {
            let mut agent = row?;
            let mut associated = threads.query(params![
                user_id,
                agent["id"].as_str(),
                agent["chatThreadId"].as_str(),
            ])?;
            let mut active_tasks = 0;
            let mut newest = None;
            let mut waiting = false;
            let mut queued = false;
            while let Some(thread) = associated.next()? {
                let session_id = thread.get::<_, Option<String>>(1)?;
                let runtime = read_thread_runtime(
                    conn,
                    consent.as_ref(),
                    &user_id,
                    &thread.get::<_, String>(0)?,
                    session_id.as_deref(),
                    &thread.get::<_, String>(2)?,
                )?;
                newest.get_or_insert(runtime.state);
                active_tasks += usize::from(runtime.running);
                waiting |= runtime.state == "waiting";
                queued |= runtime.state == "queued";
            }
            agent["checkHistory"] = json!(crate::services::persona_self_check::history(
                conn,
                &user_id,
                agent["id"].as_str().unwrap_or_default()
            )?);
            agent["activeTasks"] = json!(active_tasks);
            agent["liveState"] = json!(match (waiting, active_tasks, queued) {
                (true, _, _) => "waiting",
                (_, 1.., _) => "running",
                (_, _, true) => "queued",
                _ => newest.unwrap_or("idle"),
            });
            agents.push(agent);
        }
        Ok(agents)
    })
    .await
    {
        Ok(agents) => agents,
        Err(response) => return *response,
    };

    json_response(200, json!({ "agents": agents }))
}

fn save_persona_profile(
    conn: &Connection,
    owner: &str,
    id: &str,
    profile: Value,
    worker: Option<&crate::services::plan_worker::PlanWorker>,
) -> rusqlite::Result<crate::services::persona_profiles::SaveOutcome> {
    use crate::services::persona_profiles::{SaveOutcome, save};
    let saved = save(conn, owner, id, profile, now_iso())?;
    if let (SaveOutcome::Saved { pause, .. }, Some(worker)) = (&saved, worker) {
        worker.profile_saved(owner, pause);
    }
    Ok(saved)
}

async fn save_persona_agent(
    Path(id): Path<String>,
    State(state): State<ThreadRoutes>,
    request: Request,
) -> Response {
    let headers = request.headers().clone();
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    let mut body = match auth::parse_body(request.into_body(), &headers).await {
        Ok(body) => body,
        Err(response) => return *response,
    };
    if let Some(fields) = body.as_object_mut() {
        fields.insert("id".into(), json!(id));
    }
    let Ok(profile) = crate::tools::persona_agents::parse_profile(&body) else {
        return error_response(400, "Invalid agent profile");
    };
    let provider = profile["providerId"]
        .as_str()
        .expect("validated provider id");
    if state
        .provider_check
        .as_ref()
        .is_some_and(|check| !check(&user.id, provider))
    {
        let available_on_node = match &state.persona_node_provider_check {
            Some(check) => check(user.id.clone(), provider.to_owned()).await,
            None => false,
        };
        if !available_on_node {
            return error_response(400, "Invalid agent profile");
        }
    }

    use crate::services::persona_profiles::SaveOutcome;
    let user_id = user.id.clone();
    let plan_worker = state.plan_worker.clone();
    let saved = run(&state, move |conn| {
        save_persona_profile(conn, &user_id, &id, profile, plan_worker.as_ref())
    })
    .await;
    match saved {
        Ok(SaveOutcome::Saved { profile, .. }) => {
            if let Some(lifecycle) = &state.lifecycle {
                lifecycle(&user.id, "agent.profile.changed", json!({}));
            }
            json_response(200, profile)
        }
        Ok(SaveOutcome::NotFound) => error_response(404, "Agent profile not found"),
        Ok(SaveOutcome::InvalidReportingLine) => error_response(400, "Invalid reporting line"),
        Err(response) => *response,
    }
}

async fn delete_persona_agent(
    Path(id): Path<String>,
    State(state): State<ThreadRoutes>,
    request: Request,
) -> Response {
    let headers = request.headers().clone();
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    let user_id = user.id.clone();
    let deleted = run(&state, move |conn| {
        let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
        let changed = tx.execute(
            "DELETE FROM persona_agents WHERE id = ?1 AND user_id = ?2",
            params![id, user_id],
        )?;
        if changed == 0 {
            return Ok(false);
        }
        let now = now_iso();
        tx.execute(
            "UPDATE persona_agents SET data = json_set(data, '$.reportsToId', NULL, '$.updatedAt', ?3), \
             updated_at = ?3 WHERE user_id = ?2 \
             AND CASE WHEN json_valid(data) THEN json_extract(data, '$.reportsToId') END = ?1",
            params![id, user_id, now],
        )?;
        tx.execute(
            "UPDATE agent_threads SET persona_agent_id = NULL WHERE persona_agent_id = ?1 AND user_id = ?2",
            params![id, user_id],
        )?;
        tx.commit()?;
        Ok(true)
    })
    .await;
    match deleted {
        Ok(true) => {
            if let Some(lifecycle) = &state.lifecycle {
                lifecycle(&user.id, "agent.profile.changed", json!({}));
            }
            json_response(200, json!({ "ok": true }))
        }
        Ok(false) => error_response(404, "Agent profile not found"),
        Err(response) => *response,
    }
}

// ---------------------------------------------------------------------------
// threads
// ---------------------------------------------------------------------------

async fn list_threads(State(state): State<ThreadRoutes>, request: Request) -> Response {
    let headers = request.headers().clone();
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    let query = parse_query(request.uri().query());
    // Fastify supplies repeated sessionId keys as an array. The TypeScript
    // SQLite query cannot bind it and returns an internal error.
    let session_values = request
        .uri()
        .query()
        .unwrap_or("")
        .split('&')
        .filter(|pair| percent_decode(pair.split('=').next().unwrap_or("")) == "sessionId")
        .count();
    if session_values > 1 {
        return error_response(500, "Internal Server Error");
    }
    let limit_values = request
        .uri()
        .query()
        .unwrap_or("")
        .split('&')
        .filter(|pair| percent_decode(pair.split('=').next().unwrap_or("")) == "limit")
        .count();
    let limit = if limit_values == 1 {
        parse_thread_list_limit(query.get("limit").map(String::as_str))
    } else {
        None
    };
    let session_id = query
        .get("sessionId")
        .filter(|value| !value.is_empty())
        .cloned();
    let user_id = user.id.clone();
    let filter_user_id = user_id.clone();
    let session_filter = session_id.is_some();
    let fetch_limit = limit.map(|value| value + 1);

    let mut threads = match run(&state, move |conn| match session_id {
        Some(session) => {
            let sql = format!(
                "SELECT {} FROM agent_threads WHERE session_id = ?1 \
                     ORDER BY updated_at DESC{}",
                THREAD_COLUMNS,
                if fetch_limit.is_some() {
                    " LIMIT ?2"
                } else {
                    ""
                }
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = match fetch_limit {
                Some(limit) => stmt.query_map(params![session, limit], thread_json)?,
                None => stmt.query_map(params![session], thread_json)?,
            };
            let mut threads = Vec::new();
            for row in rows {
                threads.push(row?);
            }
            Ok(threads)
        }
        None => {
            let sql = format!(
                "SELECT {} FROM agent_threads WHERE user_id = ?1 \
                     ORDER BY updated_at DESC{}",
                THREAD_COLUMNS,
                if fetch_limit.is_some() {
                    " LIMIT ?2"
                } else {
                    ""
                }
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = match fetch_limit {
                Some(limit) => stmt.query_map(params![user_id, limit], thread_json)?,
                None => stmt.query_map(params![user_id], thread_json)?,
            };
            let mut threads = Vec::new();
            for row in rows {
                threads.push(row?);
            }
            Ok(threads)
        }
    })
    .await
    {
        Ok(threads) => threads,
        Err(response) => return *response,
    };

    // TypeScript applies the session query limit before filtering by owner.
    if session_filter {
        threads
            .retain(|thread| thread.get("userId").and_then(Value::as_str) == Some(&filter_user_id));
    }
    let has_more = limit.is_some_and(|limit| threads.len() > limit as usize);
    if let Some(limit) = limit {
        threads.truncate(limit as usize);
    }
    json_response(200, json!({ "threads": threads, "hasMore": has_more }))
}

/// `POST /api/threads`. The provider is the requested one, else the one chosen on the origin chat;
/// it is never guessed. A thread may only inherit from, or attach to, a session the caller owns.
async fn create_thread(State(state): State<ThreadRoutes>, request: Request) -> Response {
    let headers = request.headers().clone();
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    let owner = user.id.clone();
    let control = match run(&state, move |conn| {
        crate::services::agent_control::AgentControlService::new(conn, &String::new)
            .get_state(&owner)
    })
    .await
    {
        Ok(control) => control,
        Err(response) => return *response,
    };
    if control.halted {
        return json_response(
            409,
            json!(crate::services::agent_control::agent_halted_body(
                &control,
                Some("create-thread")
            )),
        );
    }
    let body = match json_body(request).await {
        Ok(body) => body,
        Err(response) => return *response,
    };
    let body = body.as_object().cloned().unwrap_or_default();
    let user_id = user.id.clone();
    let text = |key: &str| body.get(key).and_then(Value::as_str).map(str::to_owned);

    let persona = match body.get("personaAgentId") {
        None => None,
        Some(Value::String(id)) => {
            let (id, owner) = (id.clone(), user_id.clone());
            let lookup = id.clone();
            let found = run(&state, move |conn| {
                conn.query_row(
                    "SELECT 1 FROM persona_agents WHERE id = ?1 AND user_id = ?2",
                    params![&lookup, &owner],
                    |_| Ok(()),
                )
                .optional()
            })
            .await;
            match found {
                Ok(Some(())) => Some(id),
                Ok(None) => return error_response(400, "Agent profile not found"),
                Err(response) => return *response,
            }
        }
        Some(_) => return error_response(400, "Agent profile not found"),
    };

    let session_id = text("sessionId").filter(|s| !s.trim().is_empty());
    let defaults = match session_id.clone() {
        None => crate::services::thread_defaults::ThreadSelectionDefaults::default(),
        Some(session) => {
            let owner = user_id.clone();
            let loaded = run(&state, move |conn| {
                let owned = crate::services::sessions::SessionService::new(conn)
                    .get(&session, Some(&owner))
                    .map_err(|_| rusqlite::Error::InvalidQuery)?
                    .is_some();
                if !owned {
                    return Ok(None);
                }
                let state = crate::services::json_state::SessionStateService::new(conn);
                crate::services::thread_defaults::resolve_thread_selection_defaults(
                    Some(&owner),
                    Some(&session),
                    None,
                    Some(&state),
                )
                .map(Some)
            })
            .await;
            match loaded {
                Ok(Some(defaults)) => defaults,
                Ok(None) => return error_response(404, "Session not found"),
                Err(response) => return *response,
            }
        }
    };

    let requested = text("providerId")
        .map(|p| p.trim().to_owned())
        .filter(|p| !p.is_empty());
    let Some(provider_id) = requested.or(defaults.provider_id.clone()) else {
        return error_response(400, "No selected provider is configured for this user.");
    };
    if provider_id != "auto"
        && let Some(check) = state.provider_check.as_ref()
        && !check(&user_id, &provider_id)
    {
        let available_on_node = match &state.persona_node_provider_check {
            Some(check) => check(user_id.clone(), provider_id.clone()).await,
            None => false,
        };
        if !available_on_node {
            return error_response(
                400,
                &format!("Provider '{provider_id}' is not available for this user"),
            );
        }
    }

    let reasoning = match body.get("reasoningEffort") {
        Some(Value::Null) => None,
        Some(value) => crate::services::thread_defaults::normalize_reasoning_effort(value)
            .or(defaults.reasoning_effort.clone()),
        None => defaults.reasoning_effort.clone(),
    };
    // Keep the database's supervised default for legacy consumers. The
    // normal thread API cannot write the mode of an agent or team handoff.
    let kind = if body.get("kind").and_then(Value::as_str) == Some("delegation") {
        "delegation"
    } else {
        "delivery"
    };
    let skill_ids = match body.get("skillIds") {
        Some(Value::Array(items)) => {
            let mut seen = Vec::<String>::new();
            for item in items.iter().filter_map(Value::as_str) {
                let item = item.trim();
                if !item.is_empty() && !seen.iter().any(|s| s == item) {
                    seen.push(item.to_owned());
                }
            }
            SqlValue::Text(serde_json::to_string(&seen).unwrap_or_else(|_| "[]".into()))
        }
        _ => SqlValue::Null,
    };
    let pr_base = match body.get("prBaseBranch") {
        Some(Value::String(branch)) => SqlValue::Text(branch.clone()),
        _ => SqlValue::Null,
    };
    let opt = |value: Option<String>| value.map_or(SqlValue::Null, SqlValue::Text);
    let id = crate::db::identifiers::uuidv7().to_string();
    let now = now_iso();
    let row = vec![
        SqlValue::Text(id.clone()),
        SqlValue::Text(user_id.clone()),
        opt(session_id),
        opt(persona),
        SqlValue::Text(text("title").unwrap_or_else(|| "New Thread".into())),
        SqlValue::Text(provider_id),
        opt(text("model").or(defaults.model.clone())),
        opt(reasoning),
        SqlValue::Text(kind.into()),
        skill_ids,
        opt(text("workingDirectory")),
        opt(text("branch")),
        pr_base,
        SqlValue::Text(now.clone()),
        SqlValue::Text(now),
    ];
    let lookup = id.clone();
    let lifecycle = state.lifecycle.clone();
    let created = run(&state, move |conn| {
        let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;
        let control = crate::services::agent_control::AgentControlService::new(&tx, &String::new)
            .get_state(&user_id)?;
        if control.halted {
            return Ok(Err(control));
        }
        tx.execute(
            "INSERT INTO agent_threads (id, user_id, session_id, persona_agent_id, title, provider_id, \
             model, reasoning_effort, kind, skill_ids, working_directory, branch, \
             pr_base_branch, status, created_at, updated_at) \
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,'idle',?14,?15)",
            params_from_iter(row.iter()),
        )?;
        let thread = tx.query_row(
            &format!("SELECT {THREAD_COLUMNS} FROM agent_threads WHERE id = ?1"),
            params![&lookup],
            thread_json,
        )?;
        tx.commit()?;
        if let Some(publish) = lifecycle {
            publish(&user_id, "thread.created", json!({"threadId": lookup, "thread": thread}));
        }
        Ok(Ok(thread))
    })
    .await;
    match created {
        Ok(Ok(thread)) => json_response(201, thread),
        Ok(Err(control)) => json_response(
            409,
            json!(crate::services::agent_control::agent_halted_body(
                &control,
                Some("create-thread")
            )),
        ),
        Err(response) => *response,
    }
}

async fn get_thread(
    Path(id): Path<String>,
    State(state): State<ThreadRoutes>,
    request: Request,
) -> Response {
    let headers = request.headers().clone();
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    let user_id = user.id.clone();
    let thread = match run(&state, move |conn| select_owned_thread(conn, &id, &user_id)).await {
        Ok(thread) => thread,
        Err(response) => return *response,
    };
    match thread {
        Some(thread) => json_response(200, thread),
        None => error_response(404, "Thread not found"),
    }
}

/// The `thread.status` payload Node broadcasts: `{threadId, status, thread?, error?}`, where the
/// thread is the stored row after the write.
pub(crate) fn thread_status_event(
    conn: &Connection,
    id: &str,
    status: &str,
    error: Option<&str>,
) -> rusqlite::Result<Value> {
    let mut payload = json!({"threadId": id, "status": status});
    if let Some(thread) = select_thread(conn, id)? {
        payload["thread"] = thread;
    }
    if let Some(error) = error {
        payload["error"] = json!(error);
    }
    Ok(payload)
}

fn provider_stop_failure(
    result: Result<Value, FilesystemRequestError>,
    node: &str,
    session: &str,
    require_tracked_session: bool,
) -> Option<String> {
    match result {
        Ok(value) if require_tracked_session && value["stopped"] == false => Some(format!(
            "Remote session {session} is no longer tracked on device {node}"
        )),
        Ok(_) => None,
        Err(FilesystemRequestError::Permission) => {
            Some(format!("permission_denied: node {node} not granted agent"))
        }
        Err(FilesystemRequestError::Busy) => {
            Some("Remote provider operation queue is full".to_owned())
        }
        Err(FilesystemRequestError::Unavailable) => Some(format!("Unknown node: {node}")),
        Err(error) => Some(error.message(node)),
    }
}

#[derive(Clone)]
struct PairedHaltTarget {
    id: String,
    chat_session: Option<String>,
    node: String,
    provider_session: String,
}

impl PairedHaltTarget {
    fn binding_matches(&self, thread: &Value) -> bool {
        thread["sessionId"].as_str() == self.chat_session.as_deref()
            && thread["executionNodeId"] == self.node
            && thread["providerSessionId"] == self.provider_session
    }
}

pub(crate) async fn halt_paired_threads(
    auth: &AuthState,
    hub: Option<Arc<WsHub>>,
    owner: &str,
    lifecycle: &ThreadLifecycleSink,
) -> Result<(u64, Vec<String>), String> {
    use futures_util::{StreamExt, stream};

    let lookup = owner.to_owned();
    let targets = auth
        .with_database(move |db| {
            let mut query = db.prepare(
                "SELECT id, session_id, execution_node_id, provider_session_id FROM agent_threads
                 WHERE user_id = ?1 AND status IN ('running', 'blocked')
                   AND execution_node_id NOT IN ('', 'gateway') AND provider_session_id <> ''
                 ORDER BY id",
            )?;
            Ok(query
                .query_map([lookup], |row| {
                    Ok(PairedHaltTarget {
                        id: row.get(0)?,
                        chat_session: row.get(1)?,
                        node: row.get(2)?,
                        provider_session: row.get(3)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?)
        })
        .await
        .map_err(|error| error.to_string())?;
    let mut stops = stream::iter(targets.into_iter().map(|target| {
        let hub = hub.clone();
        async move {
            let id = target.id.clone();
            let outcome = match hub {
                Some(hub) => halt_paired_thread(auth, &hub, owner, target, lifecycle).await,
                None => Err("Provider session control is unavailable in this gateway".into()),
            };
            (id, outcome)
        }
    }))
    .buffer_unordered(8);
    let mut stopped = 0;
    let mut errors = Vec::new();
    while let Some((id, outcome)) = stops.next().await {
        match outcome {
            Ok(()) => stopped += 1,
            Err(error) => errors.push(format!("{id}: {error}")),
        }
    }
    errors.sort();
    Ok((stopped, errors))
}

async fn halt_paired_thread(
    auth: &AuthState,
    hub: &WsHub,
    owner: &str,
    target: PairedHaltTarget,
    lifecycle: &ThreadLifecycleSink,
) -> Result<(), String> {
    let dispatch_check: crate::ws::ProviderDispatchCheck = Arc::new({
        let auth = auth.clone();
        let owner = owner.to_owned();
        let target = target.clone();
        move || {
            let (auth, owner, target) = (auth.clone(), owner.clone(), target.clone());
            Box::pin(async move {
                auth.with_database(move |db| {
                    let tx = Transaction::new_unchecked(db, TransactionBehavior::Deferred)?;
                    let halted = crate::services::agent_control::AgentControlService::new(&tx, &String::new)
                        .get_state(&owner)?
                        .halted;
                    if !halted || !select_owned_thread(&tx, &target.id, &owner)?
                        .is_some_and(|thread| target.binding_matches(&thread)
                            && matches!(thread["status"].as_str(), Some("running" | "blocked")))
                    {
                        return Ok(false);
                    }
                    Ok(!tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM agent_threads
                          WHERE user_id = ?1 AND execution_node_id = ?2 AND provider_session_id = ?3 AND id <> ?4)",
                        params![owner, target.node, target.provider_session, target.id],
                        |row| row.get::<_, bool>(0),
                    )?)
                })
                .await
                .unwrap_or(false)
            })
        }
    });
    let result = hub
        .request_bound_provider_stop(
            owner,
            &target.node,
            &target.provider_session,
            dispatch_check,
        )
        .await;
    if let Some(error) = provider_stop_failure(result, &target.node, &target.provider_session, true)
    {
        return Err(error);
    }
    hub.clear_paired_steers(&target.id);

    // The worker can exit or the thread can be rebound while the acknowledgement is in flight.
    let lookup = owner.to_owned();
    let payload = auth
        .with_database(move |db| {
            let tx = Transaction::new_unchecked(db, TransactionBehavior::Immediate)?;
            if !select_owned_thread(&tx, &target.id, &lookup)?
                .is_some_and(|thread| target.binding_matches(&thread))
            {
                return Ok(None);
            }
            crate::services::thread_recovery::mark_interrupted(
                &tx,
                &target.id,
                &lookup,
                &now_iso(),
            )?;
            let payload = thread_status_event(&tx, &target.id, "interrupted", None)?;
            tx.commit()?;
            Ok(Some(payload))
        })
        .await
        .map_err(|error| error.to_string())?;
    if let Some(payload) = payload {
        lifecycle(owner, "thread.status", payload);
    }
    Ok(())
}

fn stop_provider_sessions<'a>(
    thread: &'a Value,
    recovery: Option<&'a RecoveryEntry>,
) -> (Option<&'a str>, Option<&'a str>) {
    let provider_session = thread["providerSessionId"]
        .as_str()
        .filter(|id| !id.is_empty());
    let stale_session = recovery
        .and_then(|entry| entry.stale_provider_session_id.as_deref())
        .filter(|id| !id.is_empty());
    // Restart recovery keeps the paired handle for the supervisor. When both
    // records name that handle, Stop must cancel recovery even if the device
    // has disconnected or no longer tracks the session.
    if thread["status"] == "interrupted"
        && thread["executionNodeId"]
            .as_str()
            .is_some_and(|node| !node.is_empty() && node != "gateway")
        && provider_session.is_some()
        && provider_session == stale_session
    {
        (None, stale_session)
    } else {
        (provider_session, stale_session)
    }
}

fn stop_binding_is_current(
    db: &Connection,
    owner: &str,
    thread_id: &str,
    snapshot: &Value,
    recovery: Option<&RecoveryEntry>,
) -> rusqlite::Result<bool> {
    let Some(current) = select_owned_thread(db, thread_id, owner)? else {
        return Ok(false);
    };
    Ok(["sessionId", "providerSessionId", "executionNodeId"]
        .iter()
        .all(|&field| current[field] == snapshot[field])
        && get_recovery(db, thread_id)?.as_ref() == recovery
        && stop_provider_sessions(&current, recovery) == stop_provider_sessions(snapshot, recovery))
}

fn paired_handle_is_unique(
    db: &Connection,
    owner: &str,
    thread_id: &str,
    node: &str,
    session: &str,
) -> rusqlite::Result<bool> {
    Ok(!db.query_row(
        "SELECT EXISTS(SELECT 1 FROM agent_threads AS other
         LEFT JOIN thread_recovery AS recovery ON recovery.thread_id = other.id
         WHERE other.user_id = ?1 AND other.execution_node_id = ?2 AND other.id <> ?4
           AND (other.provider_session_id = ?3 OR recovery.stale_provider_session_id = ?3))",
        params![owner, node, session, thread_id],
        |row| row.get::<_, bool>(0),
    )?)
}

fn persist_thread_stop(
    tx: &Transaction<'_>,
    owner: &str,
    thread: &str,
    notice: &str,
) -> rusqlite::Result<Value> {
    let now = now_iso();
    crate::runtime::team_chat_mount::record_thread_stop(tx, owner, thread, notice, &now)?;
    crate::services::thread_recovery::mark_interrupted(tx, thread, owner, &now)?;
    // Interruption fences off a late team answer before we release its claim.
    tx.execute(
        "UPDATE team_room_deliveries SET status='cancelled', error='Thread stopped.'
         WHERE session_id=?1 AND status='running' AND room_id IN
           (SELECT id FROM team_rooms WHERE user_id=?2)",
        params![thread, owner],
    )?;
    thread_status_event(tx, thread, "interrupted", None)
}

pub(crate) enum StopThreadError {
    NotFound,
    Unavailable,
    Provider(String),
    Rebound,
    DrainTimeout,
    Cancelled,
    Internal,
}

impl StopThreadError {
    pub(crate) fn message(&self) -> &str {
        match self {
            Self::NotFound => "Thread not found",
            Self::Unavailable => "Provider session control is unavailable in this gateway",
            Self::Provider(details) => details,
            Self::Rebound => "Thread session changed while stopping",
            Self::DrainTimeout => "Running turn did not stop",
            Self::Cancelled => "Thread stop was cancelled",
            Self::Internal => "Internal Server Error",
        }
    }

    fn response(&self) -> Response {
        let status = match self {
            Self::NotFound => return error_response(404, self.message()),
            Self::Internal => return error_response(500, self.message()),
            Self::Unavailable | Self::Rebound | Self::Cancelled => 409,
            Self::Provider(_) => 502,
            Self::DrainTimeout => 500,
        };
        json_response(
            status,
            json!({"error":"STOP_FAILED","details":self.message()}),
        )
    }
}

impl ThreadRoutes {
    pub(crate) async fn stop_owned_thread(
        &self,
        id: &str,
        owner: &str,
        caller: Option<&ToolExecutionContext>,
    ) -> Result<Value, StopThreadError> {
        let cancellation = caller.map(|ctx| ctx.cancellation.clone());
        if cancellation
            .as_ref()
            .is_some_and(ProcessCancellation::is_cancelled)
        {
            return Err(StopThreadError::Cancelled);
        }
        let lookup = id.to_owned();
        let owner_lookup = owner.to_owned();
        let (thread, recovery) = run(self, move |conn| {
            let tx = Transaction::new_unchecked(conn, TransactionBehavior::Deferred)?;
            let Some(thread) = select_owned_thread(&tx, &lookup, &owner_lookup)? else {
                return Ok(None);
            };
            Ok(Some((thread, get_recovery(&tx, &lookup)?)))
        })
        .await
        .map_err(|_| StopThreadError::Internal)?
        .ok_or(StopThreadError::NotFound)?;
        let chat_session = thread["sessionId"].as_str().map(str::to_owned);
        let (provider_session, stale_session) = stop_provider_sessions(&thread, recovery.as_ref());
        let node = thread["executionNodeId"]
            .as_str()
            .filter(|node| *node != "gateway" && !node.is_empty());
        let hub = self
            .ws_hub
            .as_ref()
            .and_then(|slot| slot.lock().ok()?.clone());
        let target = match (provider_session, stale_session, hub, node) {
            (Some(session), _, Some(hub), Some(node)) => Some((session, hub, node)),
            (Some(_), _, _, _) => return Err(StopThreadError::Unavailable),
            (None, Some(session), Some(hub), Some(node)) if hub.has_connected_paired_node(node) => {
                Some((session, hub, node))
            }
            _ => None,
        };
        let stopped = if let Some((session, hub, node)) = target {
            let dispatch_check: crate::ws::ProviderDispatchCheck = Arc::new({
                let (auth, owner, id) = (self.auth.clone(), owner.to_owned(), id.to_owned());
                let (thread, recovery) = (thread.clone(), recovery.clone());
                let (node, session) = (node.to_owned(), session.to_owned());
                let cancellation = cancellation.clone();
                move || {
                    let (auth, owner, id) = (auth.clone(), owner.clone(), id.clone());
                    let (thread, recovery) = (thread.clone(), recovery.clone());
                    let (node, session) = (node.clone(), session.clone());
                    let cancellation = cancellation.clone();
                    Box::pin(async move {
                        let allowed = auth
                            .with_database(move |db| {
                                let tx =
                                    Transaction::new_unchecked(db, TransactionBehavior::Deferred)?;
                                if !stop_binding_is_current(
                                    &tx,
                                    &owner,
                                    &id,
                                    &thread,
                                    recovery.as_ref(),
                                )? {
                                    return Ok(false);
                                }
                                Ok(paired_handle_is_unique(&tx, &owner, &id, &node, &session)?)
                            })
                            .await
                            .unwrap_or(false);
                        allowed
                            && !cancellation
                                .as_ref()
                                .is_some_and(ProcessCancellation::is_cancelled)
                    })
                }
            });
            let result = hub
                .request_bound_provider_stop(owner, node, session, dispatch_check)
                .await;
            if let Some(details) =
                provider_stop_failure(result, node, session, provider_session.is_some())
            {
                return Err(StopThreadError::Provider(details));
            }
            Some((hub, node.to_owned(), session.to_owned()))
        } else {
            None
        };
        // Recheck the binding after the node replies. Once a provider acknowledges its stop, record
        // that effect even if the tool caller has since been cancelled.
        let lookup = id.to_owned();
        let owner_lookup = owner.to_owned();
        let local = stopped.is_none();
        let payload = run(self, move |conn| {
            let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
            if local
                && cancellation
                    .as_ref()
                    .is_some_and(ProcessCancellation::is_cancelled)
            {
                return Ok(Err(StopThreadError::Cancelled));
            }
            if !stop_binding_is_current(&tx, &owner_lookup, &lookup, &thread, recovery.as_ref())? {
                return Ok(Err(StopThreadError::Rebound));
            }
            let payload = persist_thread_stop(
                &tx,
                &owner_lookup,
                &lookup,
                "Work on this assignment was stopped.",
            )?;
            tx.commit()?;
            Ok(Ok(payload))
        })
        .await
        .map_err(|_| StopThreadError::Internal)??;
        if let Some((hub, node, session)) = stopped {
            hub.clear_paired_session_steers(owner, &node, id, &session);
            if let Some(grants) = &self.paired_mcp {
                grants.revoke_session(owner, &node, &session);
            }
        }
        let updated_thread = payload["thread"].clone();
        if let Some(lifecycle) = &self.lifecycle {
            lifecycle(owner, "thread.status", payload);
        } else if let Some(events) = &self.events {
            events("thread.status", payload);
        }
        if let (Some(cancel), Some(session)) = (self.turn_cancel(), chat_session.as_deref())
            && let Some(mut done) = cancel(owner, session)
            && !caller.is_some_and(|ctx| {
                matches!(ctx.origin, ExecutionOrigin::Agent | ExecutionOrigin::Mcp)
                    && ctx.session_id == session
            })
        {
            // A tool invoked from the stopped turn already signalled cancellation above. Waiting
            // for that turn to finish would make its tool wait on itself.
            let drained = tokio::time::timeout(std::time::Duration::from_secs(8), async {
                while !*done.borrow_and_update() {
                    if done.changed().await.is_err() {
                        break;
                    }
                }
            })
            .await;
            if drained.is_err() {
                return Err(StopThreadError::DrainTimeout);
            }
        }
        Ok(updated_thread)
    }
}

pub(crate) enum InterruptThreadError {
    NotFound,
    NoSession,
    Unavailable,
    Rebound,
    Cancelled,
    Provider(String),
    Internal,
}

impl InterruptThreadError {
    pub(crate) fn message(&self) -> &str {
        match self {
            Self::NotFound => "Thread not found",
            Self::NoSession => "Thread has no active session",
            Self::Unavailable => "Provider session control is unavailable in this gateway",
            Self::Rebound => "Thread session changed while interrupting",
            Self::Cancelled => "Thread interrupt was cancelled",
            Self::Provider(details) => details,
            Self::Internal => "Internal Server Error",
        }
    }

    fn response(&self) -> Response {
        let status = match self {
            Self::NotFound => 404,
            Self::NoSession | Self::Rebound | Self::Cancelled => 409,
            Self::Unavailable => 400,
            Self::Provider(_) | Self::Internal => 500,
        };
        error_response(status, self.message())
    }
}

#[derive(Clone)]
struct PairedInterruptTarget {
    id: String,
    thread: Value,
    node: String,
    session: String,
}

impl PairedInterruptTarget {
    fn load(
        db: &Connection,
        id: String,
        owner: &str,
        hub_available: bool,
    ) -> rusqlite::Result<Result<Self, InterruptThreadError>> {
        let Some(thread) = select_owned_thread(db, &id, owner)? else {
            return Ok(Err(InterruptThreadError::NotFound));
        };
        let Some(session) = thread["providerSessionId"]
            .as_str()
            .filter(|id| !id.is_empty())
        else {
            return Ok(Err(InterruptThreadError::NoSession));
        };
        let Some(node) = thread["executionNodeId"]
            .as_str()
            .filter(|node| hub_available && *node != "gateway" && !node.is_empty())
        else {
            return Ok(Err(InterruptThreadError::Unavailable));
        };
        Ok(Ok(Self {
            id,
            node: node.to_owned(),
            session: session.to_owned(),
            thread,
        }))
    }

    fn binding_matches(&self, current: &Value) -> bool {
        [
            "sessionId",
            "providerId",
            "providerSessionId",
            "executionNodeId",
        ]
        .iter()
        .all(|&field| current[field] == self.thread[field])
    }

    fn turn_matches(&self, current: &Value, interrupted_at: Option<&str>) -> bool {
        self.binding_matches(current)
            && match interrupted_at {
                Some(at) => current["status"] == "interrupted" && current["updatedAt"] == at,
                None => {
                    current["status"] == self.thread["status"]
                        && current["updatedAt"] == self.thread["updatedAt"]
                }
            }
    }

    async fn dispatch(
        &self,
        auth: &AuthState,
        hub: &WsHub,
        owner: &str,
        interrupted_at: Option<&str>,
        cancellation: Option<ProcessCancellation>,
    ) -> Result<Value, FilesystemRequestError> {
        let check: crate::ws::ProviderDispatchCheck = Arc::new({
            let (auth, owner, target) = (auth.clone(), owner.to_owned(), self.clone());
            let interrupted_at = interrupted_at.map(str::to_owned);
            move || {
                let (auth, owner, target) = (auth.clone(), owner.clone(), target.clone());
                let interrupted_at = interrupted_at.clone();
                let cancellation = cancellation.clone();
                Box::pin(async move {
                    let allowed = auth
                        .with_database(move |db| {
                            let tx = Transaction::new_unchecked(db, TransactionBehavior::Deferred)?;
                            if !select_owned_thread(&tx, &target.id, &owner)?.is_some_and(
                                |thread| target.turn_matches(&thread, interrupted_at.as_deref()),
                            ) {
                                return Ok(false);
                            }
                            Ok(paired_handle_is_unique(
                                &tx,
                                &owner,
                                &target.id,
                                &target.node,
                                &target.session,
                            )?)
                        })
                        .await
                        .unwrap_or(false);
                    allowed
                        && !cancellation
                            .as_ref()
                            .is_some_and(ProcessCancellation::is_cancelled)
                })
            }
        });
        hub.request_bound_provider_stop(owner, &self.node, &self.session, check)
            .await
    }
}

impl ThreadRoutes {
    fn paired_hub(&self) -> Option<Arc<WsHub>> {
        self.ws_hub
            .as_ref()
            .and_then(|slot| slot.lock().ok()?.clone())
    }

    pub(crate) async fn interrupt_owned_thread_turn(
        &self,
        id: &str,
        owner: &str,
        cancellation: &ProcessCancellation,
    ) -> Result<(), InterruptThreadError> {
        if cancellation.is_cancelled() {
            return Err(InterruptThreadError::Cancelled);
        }
        // Local threads interrupt by cancelling the chat turn on the
        // thread's session; paired threads dispatch to their node below.
        {
            let (lookup, owner_lookup) = (id.to_owned(), owner.to_owned());
            let thread = run(self, move |db| {
                select_owned_thread(db, &lookup, &owner_lookup)
            })
            .await
            .map_err(|_| InterruptThreadError::Internal)?;
            let Some(thread) = thread else {
                return Err(InterruptThreadError::NotFound);
            };
            let node = thread["executionNodeId"].as_str().unwrap_or_default();
            if node.is_empty() || node == "gateway" {
                let session = thread["sessionId"]
                    .as_str()
                    .filter(|value| !value.trim().is_empty())
                    .map(str::to_owned);
                let Some(session) = session else {
                    return Err(InterruptThreadError::NoSession);
                };
                let Some(cancel) = self.turn_cancel() else {
                    return Err(InterruptThreadError::Unavailable);
                };
                let Some(mut done) = cancel(owner, &session) else {
                    return Err(InterruptThreadError::NoSession);
                };
                let drained = tokio::time::timeout(std::time::Duration::from_secs(8), async {
                    while !*done.borrow_and_update() {
                        if done.changed().await.is_err() {
                            break;
                        }
                    }
                })
                .await;
                if drained.is_err() {
                    return Err(InterruptThreadError::Internal);
                }
                // The turn's own finish path observes the cancellation; mark
                // the thread interrupted only if it is still the running one
                // on this session (a natural finish may have landed first).
                let (lookup, owner_lookup, session_db) =
                    (id.to_owned(), owner.to_owned(), session.clone());
                let payload = run(self, move |db| {
                    let tx = Transaction::new_unchecked(
                        db,
                        TransactionBehavior::Immediate,
                    )?;
                    let current = select_owned_thread(&tx, &lookup, &owner_lookup)?;
                    let Some(current) = current else {
                        return Ok(None);
                    };
                    if current["sessionId"].as_str() != Some(session_db.as_str()) {
                        return Ok(None);
                    }
                    if current["status"].as_str() == Some("running") {
                        tx.execute(
                            "UPDATE agent_threads SET status = 'interrupted', error = NULL, updated_at = ?2 WHERE id = ?1",
                            params![lookup, now_iso()],
                        )?;
                    }
                    let payload = thread_status_event(&tx, &lookup, "interrupted", None)?;
                    tx.commit()?;
                    Ok(Some(payload))
                })
                .await
                .map_err(|_| InterruptThreadError::Internal)?;
                if let Some(payload) = payload {
                    if let Some(lifecycle) = &self.lifecycle {
                        lifecycle(owner, "thread.status", payload);
                    } else if let Some(events) = &self.events {
                        events("thread.status", payload);
                    }
                }
                return Ok(());
            }
        }
        let hub = self.paired_hub();
        let hub_available = hub.is_some();
        let lookup = id.to_owned();
        let owner_lookup = owner.to_owned();
        let target = run(self, move |db| {
            PairedInterruptTarget::load(db, lookup, &owner_lookup, hub_available)
        })
        .await
        .map_err(|_| InterruptThreadError::Internal)??;
        let hub = hub.ok_or(InterruptThreadError::Unavailable)?;
        let result = tokio::select! {
            biased;
            _ = cancellation.wait_cancelled() => return Err(InterruptThreadError::Cancelled),
            result = target.dispatch(&self.auth, &hub, owner, None, Some(cancellation.clone())) => result,
        };
        if matches!(&result, Ok(_) | Err(FilesystemRequestError::Unavailable)) {
            let owner = owner.to_owned();
            let target = target.clone();
            let current = run(self, move |db| {
                Ok(select_owned_thread(db, &target.id, &owner)?
                    .is_some_and(|thread| target.binding_matches(&thread)))
            })
            .await
            .map_err(|_| InterruptThreadError::Internal)?;
            if !current {
                return Err(InterruptThreadError::Rebound);
            }
        }
        if let Some(details) = provider_stop_failure(result, &target.node, &target.session, true) {
            return Err(InterruptThreadError::Provider(details));
        }
        Ok(())
    }
}

async fn interrupt_remote_thread(state: ThreadRoutes, id: String, owner: String) -> Response {
    let hub = state.paired_hub();
    let hub_available = hub.is_some();
    let owner_lookup = owner.clone();
    let started = run(&state, move |conn| {
        let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
        let target = match PairedInterruptTarget::load(&tx, id, &owner_lookup, hub_available)? {
            Ok(target) => target,
            Err(error) => return Ok(Err(error)),
        };
        let interrupted_at = if target.thread["status"] == "running" {
            let now = now_iso();
            // The desktop can emit a terminal provider event before acknowledging this request.
            crate::services::thread_recovery::clear_recovery(&tx, &target.id)?;
            tx.execute(
                "UPDATE agent_threads SET status = 'interrupted', error = NULL, updated_at = ?2 WHERE id = ?1",
                params![target.id, now],
            )?;
            Some(now)
        } else {
            None
        };
        tx.commit()?;
        Ok(Ok((target, interrupted_at)))
    })
    .await;
    let (target, interrupted_at) = match started {
        Ok(Ok(started)) => started,
        Ok(Err(error)) => return error.response(),
        Err(response) => return *response,
    };
    let Some(hub) = hub else {
        return auth::internal_error();
    };
    let result = target
        .dispatch(&state.auth, &hub, &owner, interrupted_at.as_deref(), None)
        .await;
    let stopped = matches!(&result, Ok(value) if value["stopped"] != false);
    let may_have_rebound = stopped || matches!(&result, Err(FilesystemRequestError::Unavailable));
    if interrupted_at.is_some() || may_have_rebound {
        let owner_lookup = owner.clone();
        let payload = run(&state, move |conn| {
            let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
            let Some(current) = select_owned_thread(&tx, &target.id, &owner_lookup)? else {
                return Ok(Err(InterruptThreadError::Rebound));
            };
            let Some(interrupted_at) = interrupted_at else {
                return Ok(if target.binding_matches(&current) {
                    Ok(None)
                } else {
                    Err(InterruptThreadError::Rebound)
                });
            };
            if !target.turn_matches(&current, Some(&interrupted_at)) {
                return Ok(Err(InterruptThreadError::Rebound));
            }
            let payload = if stopped {
                tx.execute(
                    "UPDATE team_room_deliveries SET status = 'cancelled', error = ?2
                     WHERE session_id = ?1 AND status = 'queued'",
                    params![target.id, crate::services::thread_recovery::CANCELLED_DELIVERY_ERROR],
                )?;
                Some(thread_status_event(&tx, &target.id, "interrupted", None)?)
            } else {
                tx.execute(
                    "UPDATE agent_threads SET status = 'running', error = ?2, updated_at = ?3 WHERE id = ?1",
                    params![target.id, target.thread["error"].as_str(), now_iso()],
                )?;
                None
            };
            tx.commit()?;
            Ok(Ok(payload))
        })
        .await;
        match payload {
            Ok(Ok(Some(payload))) => {
                if let Some(lifecycle) = &state.lifecycle {
                    lifecycle(&owner, "thread.status", payload);
                } else if let Some(events) = &state.events {
                    events("thread.status", payload);
                }
            }
            Ok(Err(error)) if may_have_rebound => return error.response(),
            Ok(_) => {}
            Err(response) => return *response,
        }
    }
    match result {
        _ if stopped => json_response(200, json!({"ok":true})),
        Err(FilesystemRequestError::Permission) => {
            error_response(403, "Remote node agent permission denied")
        }
        _ => error_response(500, "Failed to interrupt provider session"),
    }
}

impl ThreadRoutes {
    pub(crate) async fn persona_profile_tool(
        &self,
        owner: &str,
        inspect: bool,
        input: Value,
    ) -> Result<Value, crate::tools::core_io::HostError> {
        use crate::tools::core_io::HostError;
        use crate::tools::persona_agents::PersonaPort;
        struct DbPersonaPort<'a> {
            conn: &'a Connection,
            inspect: bool,
            provider_check: Option<&'a ProviderCheck>,
            plan_worker: Option<&'a crate::services::plan_worker::PlanWorker>,
        }
        impl PersonaPort for DbPersonaPort<'_> {
            fn list(&mut self, user: &str) -> Result<Value, HostError> {
                Ok(json!(
                    crate::services::persona_profiles::list(self.conn, user)
                        .map_err(|error| HostError::Error(error.to_string()))?
                ))
            }
            fn get(&mut self, id: &str, user: &str) -> Result<Value, HostError> {
                let profile = if self.inspect {
                    crate::services::persona_profiles::inspect(self.conn, id, user)
                } else {
                    crate::services::persona_profiles::select(self.conn, id, user)
                };
                Ok(profile
                    .map_err(|error| HostError::Error(error.to_string()))?
                    .unwrap_or(Value::Null))
            }
            fn delete(&mut self, id: &str, user: &str) -> Result<(), HostError> {
                crate::services::persona_profiles::delete(self.conn, user, id, now_iso())
                    .map_err(|error| HostError::Error(error.to_string()))?;
                Ok(())
            }
            fn save(&mut self, user: &str, profile: Value) -> Result<Value, HostError> {
                let id = profile["id"].as_str().unwrap_or_default().to_owned();
                match save_persona_profile(self.conn, user, &id, profile, self.plan_worker)
                    .map_err(|error| HostError::Error(error.to_string()))?
                {
                    crate::services::persona_profiles::SaveOutcome::Saved { profile, .. } => {
                        Ok(profile)
                    }
                    crate::services::persona_profiles::SaveOutcome::NotFound => {
                        Err(HostError::Error("Agent profile not found.".into()))
                    }
                    crate::services::persona_profiles::SaveOutcome::InvalidReportingLine => {
                        Err(HostError::Error("Invalid reporting line".into()))
                    }
                }
            }
            fn provider_available(
                &mut self,
                provider: &str,
                user: &str,
            ) -> Result<bool, HostError> {
                Ok(self
                    .provider_check
                    .is_none_or(|check| check(user, provider)))
            }
        }
        let provider_check = self.provider_check.clone();
        let plan_worker = self.plan_worker.clone();
        let owner = owner.to_owned();
        let input = input.clone();
        self.auth
            .with_database(move |db| {
                let mut port = DbPersonaPort {
                    conn: db,
                    inspect,
                    provider_check: provider_check.as_ref(),
                    plan_worker: plan_worker.as_ref(),
                };
                crate::tools::persona_agents::execute(&mut port, inspect, &input, Some(&owner))
                    .map_err(|error| -> Box<dyn std::error::Error + Send + Sync> {
                        match error {
                            HostError::Error(message) => message.into(),
                            HostError::Thrown(value) => value.to_string().into(),
                        }
                    })
            })
            .await
            .map_err(|error| HostError::Error(error.to_string()))
    }
}

async fn stop_thread(
    Path(id): Path<String>,
    State(state): State<ThreadRoutes>,
    request: Request,
) -> Response {
    let user = match auth::require_user(&state.auth, request.headers()).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    let owner = user.id;
    let lookup = id.clone();
    let owner_lookup = owner.clone();
    let (thread, recovery) = match run(&state, move |conn| {
        let tx = Transaction::new_unchecked(conn, TransactionBehavior::Deferred)?;
        let Some(thread) = select_owned_thread(&tx, &lookup, &owner_lookup)? else {
            return Ok(None);
        };
        Ok(Some((thread, get_recovery(&tx, &lookup)?)))
    })
    .await
    {
        Ok(Some(snapshot)) => snapshot,
        Ok(None) => return error_response(404, "Thread not found"),
        Err(response) => return *response,
    };
    let chat_session = thread["sessionId"].as_str().map(str::to_owned);
    let (provider_session, stale_session) = stop_provider_sessions(&thread, recovery.as_ref());
    let node = thread["executionNodeId"]
        .as_str()
        .filter(|node| *node != "gateway" && !node.is_empty());
    let hub = state
        .ws_hub
        .as_ref()
        .and_then(|slot| slot.lock().ok()?.clone());
    let target = match (provider_session, stale_session, hub, node) {
        (Some(session), _, Some(hub), Some(node)) => Some((session, hub, node)),
        (Some(_), _, _, _) => {
            return json_response(
                409,
                json!({"error":"STOP_FAILED","details":"Provider session control is unavailable in this gateway"}),
            );
        }
        (None, Some(session), Some(hub), Some(node)) if hub.has_connected_paired_node(node) => {
            Some((session, hub, node))
        }
        _ => None,
    };
    let revoke = target
        .as_ref()
        .map(|(session, _, node)| ((*node).to_owned(), (*session).to_owned()));
    if let Some((session, hub, node)) = target {
        let dispatch_check: crate::ws::ProviderDispatchCheck = Arc::new({
            let (auth, owner, id) = (state.auth.clone(), owner.clone(), id.clone());
            let (thread, recovery) = (thread.clone(), recovery.clone());
            let (node, session) = (node.to_owned(), session.to_owned());
            move || {
                let (auth, owner, id) = (auth.clone(), owner.clone(), id.clone());
                let (thread, recovery) = (thread.clone(), recovery.clone());
                let (node, session) = (node.clone(), session.clone());
                Box::pin(async move {
                    auth.with_database(move |db| {
                        let tx = Transaction::new_unchecked(db, TransactionBehavior::Deferred)?;
                        if !stop_binding_is_current(&tx, &owner, &id, &thread, recovery.as_ref())? {
                            return Ok(false);
                        }
                        Ok(paired_handle_is_unique(&tx, &owner, &id, &node, &session)?)
                    })
                    .await
                    .unwrap_or(false)
                })
            }
        });
        let result = hub
            .request_bound_provider_stop(&owner, node, session, dispatch_check)
            .await;
        let failure = provider_stop_failure(result, node, session, provider_session.is_some());
        if let Some(details) = failure {
            return json_response(502, json!({"error":"STOP_FAILED","details":details}));
        }
        hub.clear_paired_steers(&id);
    }
    // Fence the commit against session and recovery changes while the node was answering.
    // The local turn observes interrupted status before its cancellation is signalled.
    let lookup = id.clone();
    let owner_lookup = owner.clone();
    let payload = match run(&state, move |conn| {
        let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
        if !stop_binding_is_current(&tx, &owner_lookup, &lookup, &thread, recovery.as_ref())? {
            return Ok(None);
        }
        let payload = persist_thread_stop(
            &tx,
            &owner_lookup,
            &lookup,
            "The owner stopped work on this assignment.",
        )?;
        tx.commit()?;
        Ok(Some(payload))
    })
    .await
    {
        Ok(Some(payload)) => payload,
        Ok(None) => {
            return json_response(
                409,
                json!({"error":"STOP_FAILED","details":"Thread session changed while stopping"}),
            );
        }
        Err(response) => return *response,
    };
    if let (Some(grants), Some((node, session))) = (&state.paired_mcp, revoke) {
        grants.revoke_session(&owner, &node, &session);
    }
    if let Some(lifecycle) = &state.lifecycle {
        lifecycle(&owner, "thread.status", payload);
    } else if let Some(events) = &state.events {
        events("thread.status", payload);
    }
    if let (Some(cancel), Some(session)) = (state.turn_cancel(), chat_session)
        && let Some(mut done) = cancel(owner.as_str(), session.as_str())
    {
        // Like steering, wait until the stopped turn has released its session, so a consent answer
        // sent after this response cannot reach the stopped turn.
        let drained = tokio::time::timeout(std::time::Duration::from_secs(8), async {
            while !*done.borrow_and_update() {
                if done.changed().await.is_err() {
                    break;
                }
            }
        })
        .await;
        if drained.is_err() {
            return json_response(
                500,
                json!({"error":"STOP_FAILED","details":"Running turn did not stop"}),
            );
        }
    }
    json_response(200, json!({"ok":true}))
}

async fn interrupt_thread(
    Path(id): Path<String>,
    State(state): State<ThreadRoutes>,
    request: Request,
) -> Response {
    let user = match auth::require_user(&state.auth, request.headers()).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    // Finish the provider request and its persistence even if the HTTP caller disconnects.
    match tokio::spawn(interrupt_remote_thread(state, id, user.id)).await {
        Ok(response) => response,
        Err(_) => auth::internal_error(),
    }
}

async fn patch_thread(
    Path(id): Path<String>,
    State(state): State<ThreadRoutes>,
    request: Request,
) -> Response {
    let headers = request.headers().clone();
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    let user_id = user.id.clone();

    let existing = match run(&state, {
        let id = id.clone();
        let user_id = user_id.clone();
        move |conn| select_owned_thread(conn, &id, &user_id)
    })
    .await
    {
        Ok(existing) => existing,
        Err(response) => return *response,
    };
    let Some(existing) = existing else {
        return error_response(404, "Thread not found");
    };

    let body = match json_body(request).await {
        Ok(body) => body,
        Err(response) => return *response,
    };
    let Some(body) = body.as_object().cloned() else {
        return error_response(400, "Invalid request body");
    };

    let mut assignments: Vec<(&'static str, SqlValue)> = Vec::new();

    if let Some(value) = body.get("title") {
        match value {
            Value::Null => assignments.push(("title", SqlValue::Null)),
            Value::String(title) => assignments.push(("title", SqlValue::Text(title.clone()))),
            _ => {}
        }
    }

    if let Some(value) = body.get("personaAgentId") {
        match value {
            Value::Null => assignments.push(("persona_agent_id", SqlValue::Null)),
            Value::String(persona_agent_id) => {
                let checked = persona_agent_id.clone();
                let owner = user_id.clone();
                let found = run(&state, move |conn| {
                    conn.query_row(
                        "SELECT 1 FROM persona_agents WHERE id = ?1 AND user_id = ?2",
                        params![&checked, &owner],
                        |_row| Ok(()),
                    )
                    .optional()
                })
                .await;
                match found {
                    Ok(Some(())) => assignments.push((
                        "persona_agent_id",
                        SqlValue::Text(persona_agent_id.to_string()),
                    )),
                    Ok(None) => return error_response(400, "Agent profile not found"),
                    Err(response) => return *response,
                }
            }
            _ => return error_response(400, "Agent profile not found"),
        }
    }

    if let Some(value) = body.get("providerId") {
        let requested = match value {
            Value::Null => None,
            Value::String(raw) if !raw.trim().is_empty() => Some(raw.trim().to_string()),
            _ => None,
        };
        let Some(provider_id) = requested else {
            return error_response(400, "No provider available");
        };
        if provider_id != "auto"
            && let Some(check) = state.provider_check.as_ref()
            && !check(&user_id, &provider_id)
        {
            let available_on_node = match &state.persona_node_provider_check {
                Some(check) => check(user_id.clone(), provider_id.clone()).await,
                None => false,
            };
            if !available_on_node {
                return error_response(
                    400,
                    &format!("Provider '{}' is not available for this user", provider_id),
                );
            }
        }
        assignments.push(("provider_id", SqlValue::Text(provider_id)));
    }

    if let Some(value) = body.get("model") {
        match value {
            Value::Null => assignments.push(("model", SqlValue::Null)),
            Value::String(model) => assignments.push(("model", SqlValue::Text(model.clone()))),
            _ => {}
        }
    }

    if let Some(value) = body.get("reasoningEffort")
        && let Some(effort) = normalize_reasoning_effort(value)
    {
        assignments.push(("reasoning_effort", effort));
    }

    if let Some(value) = body.get("kind") {
        match value {
            Value::Null => assignments.push(("kind", SqlValue::Null)),
            Value::String(kind) => assignments.push(("kind", SqlValue::Text(kind.clone()))),
            _ => {}
        }
    }

    if let Some(value) = body.get("skillIds") {
        match string_list(value) {
            Some(list) => assignments.push(("skill_ids", list)),
            None => return error_response(400, "Invalid skill ids"),
        }
    }

    if let Some(value) = body.get("workingDirectory") {
        match value {
            Value::Null => assignments.push(("working_directory", SqlValue::Null)),
            Value::String(path) => {
                assignments.push(("working_directory", SqlValue::Text(path.clone())))
            }
            _ => {}
        }
    }

    if let Some(value) = body.get("branch") {
        match value {
            Value::Null => assignments.push(("branch", SqlValue::Null)),
            Value::String(branch) => assignments.push(("branch", SqlValue::Text(branch.clone()))),
            _ => {}
        }
    }

    if let Some(value) = body.get("prTitle") {
        match value {
            Value::Null => assignments.push(("pr_title", SqlValue::Null)),
            Value::String(title) => assignments.push(("pr_title", SqlValue::Text(title.clone()))),
            _ => {}
        }
    }

    if let Some(value) = body.get("prBaseBranch") {
        match value {
            Value::Null => assignments.push(("pr_base_branch", SqlValue::Null)),
            Value::String(branch) => {
                assignments.push(("pr_base_branch", SqlValue::Text(branch.clone())))
            }
            _ => {}
        }
    }

    let mut pr_state_change: Option<String> = None;
    if let Some(value) = body.get("prState") {
        match value {
            Value::Null => assignments.push(("pr_state", SqlValue::Null)),
            Value::String(state_value) => {
                let previous = existing.get("prState").and_then(Value::as_str);
                if previous != Some(state_value.as_str()) {
                    pr_state_change = Some(state_value.clone());
                }
                assignments.push(("pr_state", SqlValue::Text(state_value.clone())));
            }
            _ => {}
        }
    }

    // TS PATCH ignores runtimeMode (it is not an updatable thread field);
    // the stored mode only changes through turn selection on start/send.
    let provider_switch = assignments.iter().any(|(column, value)| {
        *column == "provider_id"
            && matches!(value, SqlValue::Text(provider) if provider.as_str() != "jait")
    });
    let lifecycle = state.lifecycle.clone();
    let updated = run(&state, move |conn| {
        let tx =
            rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;
        if select_owned_thread(&tx, &id, &user_id)?.is_none() {
            return Ok(Ok(None));
        }
        if let Some(handoff) = team_handoff_authority::for_thread(&tx, &user_id, &id)?
            && provider_switch && handoff.allowed_tools.is_some() {
                return Ok(Err("This thread is limited by the team handoff that started it. Start new work to use broader permissions."));
            }
        let updated = update_thread(&tx, &id, &assignments)?;
        if let Some(pr_state) = pr_state_change {
            // Port of the PR-state branch: activity + provider session reset.
            add_activity(
                &tx,
                &id,
                "pr_state",
                &format!("PR state changed to {}", pr_state),
                None,
            )?;
            tx.execute(
                "UPDATE agent_threads SET provider_session_id = NULL, working_directory = NULL, \
                 updated_at = ?2 WHERE id = ?1",
                params![id, now_iso()],
            )?;
        }
        tx.commit()?;
        if let (Some(publish), Some(thread)) = (lifecycle, &updated) {
            publish(
                &user_id,
                "thread.updated",
                json!({"threadId": id, "thread": thread}),
            );
        }
        Ok(Ok(updated))
    })
    .await;

    match updated {
        Ok(Ok(Some(thread))) => json_response(200, thread),
        Ok(Ok(None)) => error_response(404, "Thread not found"),
        Ok(Err(message)) => error_response(403, message),
        Err(response) => *response,
    }
}

async fn delete_thread(
    Path(id): Path<String>,
    State(state): State<ThreadRoutes>,
    request: Request,
) -> Response {
    let headers = request.headers().clone();
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    let user_id = user.id.clone();

    let existing = match run(&state, {
        let id = id.clone();
        let user_id = user_id.clone();
        move |conn| select_owned_thread(conn, &id, &user_id)
    })
    .await
    {
        Ok(existing) => existing,
        Err(response) => return *response,
    };
    if existing.is_none() {
        return error_response(404, "Thread not found");
    }

    // Deferred relative to threads.ts: stopping the provider subscription and
    // removing the git worktree require services that have no native port yet.
    let lifecycle = state.lifecycle.clone();
    let removed = run(&state, move |conn| {
        conn.execute_batch("SAVEPOINT delete_owned_thread")?;
        let result = (|| {
            conn.execute(
                "DELETE FROM agent_thread_activities WHERE thread_id = ?1 AND EXISTS \
                 (SELECT 1 FROM agent_threads WHERE id = ?1 AND user_id = ?2)",
                params![id, user_id],
            )?;
            let count = conn.execute(
                "DELETE FROM agent_threads WHERE id = ?1 AND user_id = ?2",
                params![id, user_id],
            )?;
            if count > 0 {
                crate::services::thread_recovery::clear_recovery(conn, &id)?;
            }
            Ok(count)
        })();
        match result {
            Ok(count) => {
                conn.execute_batch("RELEASE delete_owned_thread")?;
                if count > 0
                    && let Some(publish) = lifecycle
                {
                    publish(&user_id, "thread.deleted", json!({"threadId": id}));
                }
                Ok(count)
            }
            Err(error) => {
                conn.execute_batch("ROLLBACK TO delete_owned_thread; RELEASE delete_owned_thread")?;
                Err(error)
            }
        }
    })
    .await;
    match removed {
        Ok(0) => error_response(404, "Thread not found"),
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(response) => *response,
    }
}

async fn create_thread_pr(
    State(state): State<ThreadRoutes>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    let headers = request.headers().clone();
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    let body = match json_body(request).await {
        Ok(body) => body,
        Err(response) => return *response,
    };
    let lookup_id = id.clone();
    let lookup_user = user.id.clone();
    let thread = match run(&state, move |conn| {
        Ok(select_thread(conn, &lookup_id)?
            .filter(|row| row["userId"].as_str() == Some(lookup_user.as_str())))
    })
    .await
    {
        Ok(Some(thread)) => thread,
        Ok(None) => return error_response(404, "Thread not found"),
        Err(response) => return *response,
    };
    if thread["completedAt"].is_null() {
        return error_response(
            409,
            "Thread must be completed before creating a pull request.",
        );
    }
    if thread["kind"].as_str() == Some("delegation") {
        return error_response(
            400,
            "Delegation threads do not support pull request creation.",
        );
    }
    let Some(cwd) = thread["workingDirectory"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
    else {
        return error_response(400, "Thread has no working directory configured.");
    };
    let Some(runner) = state.pr_runner.clone() else {
        return error_response(503, "Pull request creation is unavailable.");
    };

    let commit_message = body
        .get("commitMessage")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let requested_base = body
        .get("baseBranch")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let recorded_base = thread["prBaseBranch"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let base_branch = requested_base.or(recorded_base);
    let expected_branch = thread["branch"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    let mark_id = id.clone();
    if let Ok(Some(creating)) = run(&state, move |conn| {
        let updated = update_thread(
            conn,
            &mark_id,
            &[("pr_state", SqlValue::Text("creating".into()))],
        )?;
        add_activity(
            conn,
            &mark_id,
            "activity",
            "Creating pull request",
            Some(json!({ "action": "create_pr_started" })),
        )?;
        Ok(updated)
    })
    .await
        && let Some(lifecycle) = state.lifecycle.as_ref()
    {
        lifecycle(&user.id, "thread.updated", json!({ "thread": creating }));
    }

    let result = match runner(
        user.id.clone(),
        cwd,
        commit_message,
        base_branch.clone(),
        expected_branch,
    )
    .await
    {
        Ok(result) => result,
        Err((status, message)) => {
            let fail_id = id.clone();
            let fail_msg = message.clone();
            if let Ok(Some(failed)) = run(&state, move |conn| {
                let updated = update_thread(conn, &fail_id, &[("pr_state", SqlValue::Null)])?;
                add_activity(
                    conn,
                    &fail_id,
                    "error",
                    &fail_msg,
                    Some(json!({ "action": "create_pr_failed" })),
                )?;
                Ok(updated)
            })
            .await
                && let Some(lifecycle) = state.lifecycle.as_ref()
            {
                lifecycle(&user.id, "thread.updated", json!({ "thread": failed }));
            }
            return error_response(status, &message);
        }
    };

    if result["push"]["status"] == "failed" {
        let push_error = result["push"]["error"]
            .as_str()
            .unwrap_or("Unknown push error")
            .to_owned();
        let fail_id = id.clone();
        let err_copy = push_error.clone();
        let res_copy = result.clone();
        let updated = run(&state, move |conn| {
            add_activity(
                conn,
                &fail_id,
                "activity",
                &format!("Push failed: {err_copy}"),
                Some(json!({ "action": "push_failed", "error": err_copy, "result": res_copy })),
            )?;
            update_thread(conn, &fail_id, &[("pr_state", SqlValue::Null)])
        })
        .await
        .ok()
        .flatten();
        if let (Some(lifecycle), Some(thread_val)) = (state.lifecycle.as_ref(), &updated) {
            lifecycle(&user.id, "thread.updated", json!({ "thread": thread_val }));
        }
        return json_response(
            200,
            json!({
                "error": format!("Push failed: {push_error}"),
                "pushFailed": true,
                "resumed": false,
                "result": result,
                "thread": updated,
            }),
        );
    }

    let pr_url = result["pr"]["url"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| {
            result["push"]["createPrUrl"]
                .as_str()
                .filter(|s| !s.is_empty())
        })
        .map(str::to_owned);
    let pr_status = result["pr"]["status"].as_str().unwrap_or("");
    let pr_state_val = if matches!(pr_status, "created" | "opened_existing") {
        SqlValue::Text("open".into())
    } else {
        SqlValue::Null
    };
    let push_branch = result["push"]["branch"].as_str().map(str::to_owned);
    let pr_number = result["pr"]["number"].as_i64();
    let pr_title = result["pr"]["title"].as_str().map(str::to_owned);
    let pr_base = result["pr"]["baseBranch"]
        .as_str()
        .map(str::to_owned)
        .or(base_branch);
    let pr_url_for_db = result["pr"]["url"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    let save_id = id.clone();
    let pr_url_copy = pr_url.clone();
    let result_copy = result.clone();
    let updated_thread = match run(&state, move |conn| {
        let mut assignments: Vec<(&'static str, SqlValue)> = vec![("pr_state", pr_state_val)];
        if let Some(branch) = push_branch {
            assignments.push(("branch", SqlValue::Text(branch)));
        }
        if let Some(url) = pr_url_for_db {
            assignments.push(("pr_url", SqlValue::Text(url)));
        }
        if let Some(number) = pr_number {
            assignments.push(("pr_number", SqlValue::Integer(number)));
        }
        if let Some(title) = pr_title {
            assignments.push(("pr_title", SqlValue::Text(title)));
        }
        if let Some(base) = pr_base {
            assignments.push(("pr_base_branch", SqlValue::Text(base)));
        }
        let updated = update_thread(conn, &save_id, &assignments)?;
        if let Some(url) = pr_url_copy {
            let summary = if result_copy["pr"]["url"]
                .as_str()
                .is_some_and(|s| !s.is_empty())
            {
                format!("Pull request created: {url}")
            } else {
                format!("Open pull request: {url}")
            };
            add_activity(
                conn,
                &save_id,
                "activity",
                &summary,
                Some(json!({ "action": "commit_push_pr", "prUrl": url, "result": result_copy })),
            )?;
        }
        Ok(updated)
    })
    .await
    {
        Ok(thread) => thread,
        Err(response) => return *response,
    };

    if let (Some(lifecycle), Some(thread_val)) = (state.lifecycle.as_ref(), &updated_thread) {
        lifecycle(&user.id, "thread.updated", json!({ "thread": thread_val }));
    }

    let message = if let Some(url) = result["pr"]["url"].as_str().filter(|s| !s.is_empty()) {
        format!("Pull request ready: {url}")
    } else if let Some(url) = pr_url.as_deref() {
        format!("Create pull request here: {url}")
    } else {
        "Git action completed, but no pull request link is available.".to_owned()
    };

    json_response(
        200,
        json!({
            "message": message,
            "prUrl": pr_url,
            "result": result,
            "thread": updated_thread,
        }),
    )
}

async fn thread_runtime(
    Path(id): Path<String>,
    State(state): State<ThreadRoutes>,
    request: Request,
) -> Response {
    let headers = request.headers().clone();
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    let user_id = user.id;
    let consent = state.consent.clone();
    let result = run(&state, move |conn| {
        let Some(thread) = select_owned_thread(conn, &id, &user_id)? else {
            return Ok(None);
        };
        read_thread_runtime(
            conn,
            consent.as_ref(),
            &user_id,
            &id,
            thread["sessionId"].as_str(),
            thread["status"].as_str().unwrap_or_default(),
        )
        .map(Some)
    })
    .await;

    match result {
        Ok(Some(runtime)) => json_response(200, json!(runtime)),
        Ok(None) => error_response(404, "Thread not found"),
        Err(response) => *response,
    }
}

async fn thread_activities(
    Path(id): Path<String>,
    State(state): State<ThreadRoutes>,
    request: Request,
) -> Response {
    let headers = request.headers().clone();
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    let query = request.uri().query().unwrap_or("");
    let mut views = url::form_urlencoded::parse(query.as_bytes())
        .filter_map(|(key, value)| (key == "view").then_some(value));
    if views.next().as_deref() == Some("transcript") && views.next().is_none() {
        let mut cursors = url::form_urlencoded::parse(query.as_bytes())
            .filter_map(|(key, value)| (key == "before").then_some(value));
        let before = match cursors.next() {
            None => Ok(None),
            Some(raw) => ThreadActivityCursor::parse(&raw)
                .filter(|_| cursors.next().is_none())
                .map(Some)
                .ok_or(()),
        };
        let mut contexts = url::form_urlencoded::parse(query.as_bytes())
            .filter_map(|(key, value)| (key == "context").then_some(value));
        let defer_context =
            contexts.next().as_deref() == Some("deferred") && contexts.next().is_none();
        return thread_activity_transcript(state, id, user.id, before, defer_context).await;
    }

    // Fastify represents repeated values as arrays. parseInt coerces that array
    // to a comma-separated string, so the first value supplies its digit prefix.
    let limit = request
        .uri()
        .query()
        .unwrap_or("")
        .split('&')
        .find_map(|pair| {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            (percent_decode(key) == "limit").then(|| percent_decode(value))
        })
        .and_then(|raw| js_parse_int(&raw))
        .map(|value| value.clamp(1.0, 2000.0) as i64);
    let user_id = user.id.clone();

    let result = run(&state, move |conn| {
        if select_owned_thread(conn, &id, &user_id)?.is_none() {
            return Ok(None);
        }
        let mut sql = format!(
            "SELECT {} FROM agent_thread_activities WHERE thread_id = ?1",
            ACTIVITY_COLUMNS
        );
        sql.push_str(" ORDER BY created_at DESC, rowid DESC");
        if limit.is_some() {
            sql.push_str(" LIMIT ?2");
        }
        let mut stmt = conn.prepare(&sql)?;
        let rows = match limit {
            Some(limit) => stmt.query_map(params![id, limit], activity_json)?,
            None => stmt.query_map(params![id], activity_json)?,
        };
        let mut activities = Vec::new();
        for row in rows {
            activities.push(row?);
        }
        Ok(Some(activities))
    })
    .await;

    match result {
        Ok(Some(activities)) => json_response(200, json!({ "activities": activities })),
        Ok(None) => error_response(404, "Thread not found"),
        Err(response) => *response,
    }
}

struct ThreadActivityCursor {
    created_at: String,
    row_id: i64,
}

impl ThreadActivityCursor {
    fn parse(value: &str) -> Option<Self> {
        if value.is_empty() || value.len() > 128 {
            return None;
        }
        let decoded = String::from_utf8(URL_SAFE_NO_PAD.decode(value).ok()?).ok()?;
        let (created_at, row_id) = decoded.split_once('|')?;
        let row_id = row_id.parse::<i64>().ok()?;
        if !(1..=9_007_199_254_740_991).contains(&row_id)
            || (chrono::DateTime::parse_from_rfc3339(created_at).is_err()
                && chrono::NaiveDate::parse_from_str(created_at, "%Y-%m-%d").is_err())
        {
            return None;
        }
        Some(Self {
            created_at: created_at.to_owned(),
            row_id,
        })
    }

    fn encode(created_at: &str, row_id: i64) -> String {
        URL_SAFE_NO_PAD.encode(format!("{created_at}|{row_id}"))
    }
}

fn private_activity_response(body: Value) -> Response {
    (
        [(header::CACHE_CONTROL, "private, no-store")],
        axum::Json(body),
    )
        .into_response()
}

fn activity_page(
    conn: &Connection,
    id: &str,
    before: Option<ThreadActivityCursor>,
    defer_context: bool,
) -> rusqlite::Result<Value> {
    let first_page = before.is_none();
    let latest_todo = if first_page {
        conn.query_row(
            &format!(
                "SELECT {ACTIVITY_COLUMNS} FROM agent_thread_activities
                      WHERE thread_id = ?1 AND kind = 'todo'
                      ORDER BY created_at DESC, rowid DESC LIMIT 1"
            ),
            [id],
            transcript_activity_json,
        )
        .optional()?
    } else {
        None
    };
    let mut bytes = serialized_activity_bytes(&latest_todo)? + 128;
    let mut params = vec![SqlValue::from(id.to_owned())];
    let columns = if defer_context {
        "id, thread_id, kind, summary, CASE WHEN kind <> 'context_flow' THEN payload END, created_at"
    } else {
        ACTIVITY_COLUMNS
    };
    let mut sql = format!(
        "SELECT {columns}, rowid FROM agent_thread_activities
                           WHERE thread_id = ?1 AND kind NOT IN ('execution.checkpoint', 'todo')"
    );
    if let Some(cursor) = before {
        sql.push_str(" AND (created_at, rowid) < (?2, ?3)");
        params.extend([
            SqlValue::from(cursor.created_at),
            SqlValue::from(cursor.row_id),
        ]);
    }
    sql.push_str(" ORDER BY created_at DESC, rowid DESC");
    let mut statement = conn.prepare(&sql)?;
    let mut rows = statement.query(params_from_iter(params))?;
    let mut newest_first = Vec::new();
    let mut has_more = false;
    while let Some(row) = rows.next()? {
        if newest_first.len() == TRANSCRIPT_PAGE_SIZE {
            has_more = true;
            break;
        }
        let mut activity = transcript_activity_json(row)?;
        if matches!(
            activity["kind"].as_str(),
            Some("tool.result" | "tool.error")
        ) && activity["payload"]
            .as_object_mut()
            .is_some_and(summarize_tool_result)
        {
            activity["summary"] = json!(crate::contracts::bounded_json::limit_utf8(
                activity["summary"].as_str().unwrap_or_default(),
                1_024,
                None
            ));
            activity["detailsDeferred"] = json!(true);
        }
        if defer_context && activity["kind"] == "context_flow" {
            activity["detailsDeferred"] = json!(true);
        }
        bytes += serialized_activity_bytes(&activity)? + 1;
        if bytes > TRANSCRIPT_PAGE_BYTES && !newest_first.is_empty() {
            has_more = true;
            break;
        }
        newest_first.push((activity, row.get::<_, i64>(6)?));
    }
    if has_more {
        // Keep a user turn together when there is a turn boundary near the
        // bottom of the page, while still allowing very large turns to span pages.
        let min_boundary = newest_first.len() / 2;
        if let Some(index) = newest_first
            .iter()
            .rposition(|(activity, _)| {
                activity["kind"] == "message" && activity["payload"]["role"] == "user"
            })
            .filter(|&index| index >= min_boundary)
        {
            newest_first.truncate(index + 1);
        }
    }
    let older_cursor = newest_first
        .last()
        .filter(|_| has_more)
        .map(|(activity, row_id)| {
            ThreadActivityCursor::encode(
                activity["createdAt"].as_str().unwrap_or_default(),
                *row_id,
            )
        });
    let activities = newest_first
        .into_iter()
        .rev()
        .map(|(activity, _)| activity)
        .collect::<Vec<_>>();
    let mut page = json!({ "activities": activities, "olderCursor": older_cursor });
    if first_page {
        page["latestTodo"] = json!(latest_todo);
    }
    Ok(page)
}

fn serialized_activity_bytes(value: &impl serde::Serialize) -> rusqlite::Result<usize> {
    serde_json::to_vec(value)
        .map(|encoded| encoded.len())
        .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))
}

async fn thread_activity_transcript(
    state: ThreadRoutes,
    id: String,
    user_id: String,
    before: Result<Option<ThreadActivityCursor>, ()>,
    defer_context: bool,
) -> Response {
    let result = run(&state, move |conn| {
        let tx = conn.unchecked_transaction()?;
        if select_owned_thread(&tx, &id, &user_id)?.is_none() {
            return Ok(None);
        }
        let page = match before {
            Ok(before) => Ok(activity_page(&tx, &id, before, defer_context)?),
            Err(()) => Err(()),
        };
        tx.commit()?;
        Ok(Some(page))
    })
    .await;
    match result {
        Ok(Some(Ok(page))) => private_activity_response(page),
        Ok(Some(Err(()))) => error_response(400, "Invalid activity cursor"),
        Ok(None) => error_response(404, "Thread not found"),
        Err(response) => *response,
    }
}

enum ActivityDetail {
    Tool,
    ContextFlow,
}

async fn thread_activity_tool_details(
    Path((id, activity_id)): Path<(String, String)>,
    State(state): State<ThreadRoutes>,
    headers: axum::http::HeaderMap,
) -> Response {
    thread_activity_detail(state, id, activity_id, headers, ActivityDetail::Tool).await
}

async fn thread_activity_context_flow(
    Path((id, activity_id)): Path<(String, String)>,
    State(state): State<ThreadRoutes>,
    headers: axum::http::HeaderMap,
) -> Response {
    thread_activity_detail(state, id, activity_id, headers, ActivityDetail::ContextFlow).await
}

async fn thread_activity_detail(
    state: ThreadRoutes,
    id: String,
    activity_id: String,
    headers: axum::http::HeaderMap,
    detail: ActivityDetail,
) -> Response {
    let (kind_filter, missing) = match detail {
        ActivityDetail::Tool => (
            "kind IN ('tool.result', 'tool.error')",
            "Tool details not found",
        ),
        ActivityDetail::ContextFlow => ("kind = 'context_flow'", "Context flow not found"),
    };
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    let result = run(&state, move |conn| {
        let tx = conn.unchecked_transaction()?;
        if select_owned_thread(&tx, &id, &user.id)?.is_none() {
            return Ok(None);
        }
        let activity = tx
            .query_row(
                &format!(
                    "SELECT {ACTIVITY_COLUMNS} FROM agent_thread_activities
                      WHERE thread_id = ?1 AND id = ?2 AND {kind_filter}"
                ),
                params![id, activity_id],
                transcript_activity_json,
            )
            .optional()?;
        tx.commit()?;
        Ok(Some(activity))
    })
    .await;
    match result {
        Ok(Some(Some(activity))) => private_activity_response(json!({ "activity": activity })),
        Ok(Some(None)) => error_response(404, missing),
        Ok(None) => error_response(404, "Thread not found"),
        Err(response) => *response,
    }
}

// ---------------------------------------------------------------------------
// Deferred TypeScript handlers (threads.ts)
// ---------------------------------------------------------------------------
//
// The DB-backed thread/persona-agent surface is ported above. The remaining
// handlers are deferred because they depend on native services that do not
// exist yet in `gateway-rust`:
//
// * `POST /api/threads` is ported (DB insert, provider visibility via
//   `ThreadRoutes::with_provider_check`); it is stricter than Node by requiring the
//   session to be owned by the caller.
// * Provider turn execution / streaming / cancellation handlers
//   (threads.ts:1248-2365) — these read the live websocket session registry and
//   `providerRegistry` subscription objects, which have no native counterpart.
//   Deferred rather than stubbed so no permission or cancellation semantics are
//   weakened.
// * Attachment upload/download handlers (same range) — depend on the fs-node /
//   worktree services, not yet ported.
// * GitHub PR handlers (same range) — depend on the agent-github integration
//   service wiring; only the DB-side PR-state transition is reproduced here in
//   `patch_thread` (activity append + session reset).
// * `DELETE /api/threads/{id}` ported the DB deletion only: stopping a live
//   provider subscription and removing the git worktree require the unported
//   services above.

#[cfg(test)]
mod thread_text_tests {
    use super::*;

    #[test]
    fn self_check_thread_only_notifies_on_error() {
        let db = Connection::open_in_memory().unwrap();
        crate::db::migrate_database(&db).unwrap();
        db.execute_batch(
            "INSERT INTO agent_threads (id, user_id, title, provider_id, status, created_at, updated_at)
             VALUES ('t', 'owner', 'Agent self-check', 'p', 'running', 'now', 'now')",
        )
        .unwrap();
        let notify = |status| can_notify_thread_finish(&db, "t", "owner", status).unwrap();
        assert!(notify("completed"));
        assert!(notify("blocked"));

        db.execute(
            "INSERT INTO session_state (session_id, key, value, updated_at)
             VALUES ('t', ?1, '[]', 'now')",
            [crate::services::persona_self_check::PERSONA_SELF_CHECK_SCOPE],
        )
        .unwrap();
        assert!(!notify("completed"));
        assert!(!notify("blocked"));
        assert!(notify("error"));
        assert!(!can_notify_thread_finish(&db, "t", "other", "error").unwrap());
    }

    #[test]
    fn thread_and_activity_reads_decode_invalid_sqlite_text() {
        let db = Connection::open_in_memory().unwrap();
        crate::db::migrate_database(&db).unwrap();
        db.execute_batch("INSERT INTO agent_threads (id, title, provider_id, created_at, updated_at, routing_plan) VALUES ('t', CAST(x'61EDA0BD62' AS TEXT), 'p', 'now', 'now', CAST(x'7B2278223A22EDA0BD227D' AS TEXT));
            INSERT INTO agent_thread_activities (id, thread_id, kind, summary, payload, created_at) VALUES ('a', 't', 'message', CAST(x'61EDA0BD62' AS TEXT), CAST(x'7B2278223A22EDA0BD227D' AS TEXT), 'now');").unwrap();
        let thread = db
            .query_row(
                &format!("SELECT {THREAD_COLUMNS} FROM agent_threads"),
                [],
                thread_json,
            )
            .unwrap();
        assert_eq!(thread["title"], "a\u{fffd}\u{fffd}\u{fffd}b");
        assert_eq!(thread["routingPlan"]["x"], "\u{fffd}\u{fffd}\u{fffd}");
        assert!(thread["error"].is_null());
        let activity = db
            .query_row(
                &format!("SELECT {ACTIVITY_COLUMNS} FROM agent_thread_activities"),
                [],
                activity_json,
            )
            .unwrap();
        assert_eq!(activity["summary"], "a\u{fffd}\u{fffd}\u{fffd}b");
        assert_eq!(activity["payload"]["x"], "\u{fffd}\u{fffd}\u{fffd}");
        db.execute(
            "UPDATE agent_thread_activities SET payload = 'not json'",
            [],
        )
        .unwrap();
        let activity = db
            .query_row(
                &format!("SELECT {ACTIVITY_COLUMNS} FROM agent_thread_activities"),
                [],
                activity_json,
            )
            .unwrap();
        assert!(activity["payload"].is_null());
        db.execute("UPDATE agent_thread_activities SET summary = x'FF'", [])
            .unwrap();
        assert!(
            db.query_row(
                &format!("SELECT {ACTIVITY_COLUMNS} FROM agent_thread_activities"),
                [],
                activity_json
            )
            .is_err()
        );
    }
}
