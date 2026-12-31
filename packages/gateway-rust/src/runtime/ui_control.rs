//! Gateway-native, owner-scoped UI and TUI control protocol.
//!
//! Replaces the development-only `scripts/ui-guide.mjs` sidecar with a single
//! typed Rust hub mounted inside the gateway WebSocket transport. Every call:
//! - targets at most one authenticated client owned by the caller,
//! - enforces human-only approval/secret boundaries before dispatch,
//! - honors `noFocus` and `draftWaitMs` so agent actions never trample user typing,
//! - supports deterministic `tui.snapshot` frame inspection and dry-run `check`,
//! - cancels immediately on user takeover and discards late replies.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::{oneshot, watch};
use uuid::Uuid;

/// Maximum time a disruptive UI operation may wait for a user's active draft to clear.
pub const MAX_DRAFT_WAIT_MS: u64 = 60_000;
/// Default request timeout after any draft wait completes.
pub const DEFAULT_CONTROL_TIMEOUT: Duration = Duration::from_secs(8);

/// Connected interactive client surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UiSurface {
    Tui,
    Web,
    Desktop,
}

impl UiSurface {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "tui" => Some(Self::Tui),
            "web" => Some(Self::Web),
            "desktop" => Some(Self::Desktop),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Tui => "tui",
            Self::Web => "web",
            Self::Desktop => "desktop",
        }
    }
}

/// Capabilities advertised by a connected UI client on `ui.client.register`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiClientCapabilities {
    pub surface: Option<UiSurface>,
    pub session_id: Option<String>,
    pub label: Option<String>,
    #[serde(default)]
    pub supports_snapshot: bool,
    #[serde(default)]
    pub supports_panes: bool,
    #[serde(default)]
    pub supports_tabs: bool,
    #[serde(default)]
    pub supports_peek: bool,
    #[serde(default)]
    pub supports_layouts: bool,
}

/// Live client state pushed via `ui.client.state` (used for `draft_wait` and inspection).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiClientState {
    pub active_page: Option<String>,
    pub focused_pane: Option<String>,
    pub active_tab: Option<String>,
    #[serde(default)]
    pub has_draft: bool,
    #[serde(default)]
    pub user_typing: bool,
    #[serde(default)]
    pub last_keystroke_ms: u64,
    #[serde(default)]
    pub guide_active: bool,
}

impl UiClientState {
    pub fn draft_busy(&self) -> bool {
        self.has_draft || self.user_typing
    }
}

/// Callback delivering a serialized `ui.control.request` envelope to one specific client.
pub type UiDispatchFn = Arc<dyn Fn(Value) -> bool + Send + Sync>;

/// Summary of an owned connected client returned to callers for discovery or disambiguation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UiClientSummary {
    pub client_id: String,
    pub surface: UiSurface,
    pub session_id: Option<String>,
    pub label: Option<String>,
    pub supports_snapshot: bool,
    pub supports_panes: bool,
    pub supports_tabs: bool,
    pub supports_peek: bool,
    pub supports_layouts: bool,
    pub state: UiClientState,
}

struct RegisteredClient {
    client_id: String,
    user_id: String,
    surface: UiSurface,
    caps: UiClientCapabilities,
    state_tx: watch::Sender<UiClientState>,
    dispatch: UiDispatchFn,
}

impl RegisteredClient {
    fn summary(&self) -> UiClientSummary {
        UiClientSummary {
            client_id: self.client_id.clone(),
            surface: self.surface,
            session_id: self.caps.session_id.clone(),
            label: self.caps.label.clone(),
            supports_snapshot: self.caps.supports_snapshot,
            supports_panes: self.caps.supports_panes,
            supports_tabs: self.caps.supports_tabs,
            supports_peek: self.caps.supports_peek,
            supports_layouts: self.caps.supports_layouts,
            state: self.state_tx.borrow().clone(),
        }
    }
}

struct PendingControl {
    user_id: String,
    client_id: String,
    reply: oneshot::Sender<Result<Value, String>>,
}

#[derive(Default)]
struct HubState {
    clients: HashMap<String, RegisteredClient>,
    pending: HashMap<String, PendingControl>,
}

/// Gateway-owned single-client UI/TUI control coordinator.
#[derive(Default)]
pub struct UiControlHub {
    state: Mutex<HubState>,
}

/// Targets that remain strictly human-owned under Jait's constitution and agent-ui-control spec.
const PROTECTED_TARGET_FRAGMENTS: &[&str] = &[
    "approval",
    "approve",
    "reject",
    "consent",
    "secret",
    "password",
    "passphrase",
    "credential",
    "api_key",
    "apikey",
    "token",
    "question.submit",
    "confirm.submit",
];

fn is_protected_target(target: &str) -> bool {
    let lower = target.to_ascii_lowercase();
    PROTECTED_TARGET_FRAGMENTS
        .iter()
        .any(|fragment| lower.contains(fragment))
}

fn required_capability(tool_name: &str) -> Option<&'static str> {
    match tool_name {
        "tui.snapshot" => Some("snapshot"),
        "tui.pane" => Some("panes"),
        "tui.tab" => Some("tabs"),
        "tui.peek" => Some("peek"),
        "tui.layout" => Some("layouts"),
        _ => None,
    }
}

fn client_supports(caps: &UiClientCapabilities, cap: &str) -> bool {
    match cap {
        "snapshot" => caps.supports_snapshot,
        "panes" => caps.supports_panes,
        "tabs" => caps.supports_tabs,
        "peek" => caps.supports_peek,
        "layouts" => caps.supports_layouts,
        _ => true,
    }
}

fn is_disruptive(tool_name: &str, args: &Value) -> bool {
    let no_focus = args.get("noFocus").and_then(Value::as_bool).unwrap_or(false);
    let check_only = args.get("check").and_then(Value::as_bool).unwrap_or(false);
    if check_only {
        return false;
    }
    match tool_name {
        "ui.inspect" | "ui.show" | "tui.snapshot" | "tui.peek" => false,
        "ui.navigate" => !no_focus,
        "ui.activate" => true,
        "tui.pane" => {
            let action = args.get("action").and_then(Value::as_str).unwrap_or("");
            match action {
                "list" => false,
                "send" | "focus" | "close" => true,
                "open" | "split" | "resize" => !no_focus,
                _ => !no_focus,
            }
        }
        "tui.tab" => {
            let action = args.get("action").and_then(Value::as_str).unwrap_or("");
            match action {
                "list" | "rename" => false,
                "switch" | "close" | "create" => !no_focus,
                _ => !no_focus,
            }
        }
        "tui.layout" => {
            let action = args.get("action").and_then(Value::as_str).unwrap_or("");
            matches!(action, "apply" | "reset")
        }
        _ => false,
    }
}

/// Validates safety boundaries before a UI/TUI control request can be dispatched.
pub fn validate_control_safety(tool_name: &str, args: &Value) -> Result<(), String> {
    if tool_name == "ui.activate" {
        let target = args
            .get("target")
            .and_then(Value::as_str)
            .filter(|v| !v.trim().is_empty())
            .ok_or_else(|| "ui.activate requires a non-empty target name.".to_owned())?;
        if is_protected_target(target) {
            return Err(format!(
                "Protected control \"{target}\" requires direct human action; agents cannot activate approvals, secrets, or confirmations."
            ));
        }
    }
    if tool_name == "tui.pane" {
        let action = args
            .get("action")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if action == "send" {
            if let Some(pane) = args.get("paneId").and_then(Value::as_str)
                && is_protected_target(pane)
            {
                return Err(format!(
                    "Cannot send agent input to protected pane \"{pane}\"."
                ));
            }
            if let Some(view) = args.get("view").and_then(Value::as_str)
                && is_protected_target(view)
            {
                return Err(format!(
                    "Cannot send agent input to protected view \"{view}\"."
                ));
            }
            if args
                .get("text")
                .and_then(Value::as_str)
                .is_none_or(|t| t.is_empty())
            {
                return Err("tui.pane action \"send\" requires non-empty text.".to_owned());
            }
        }
    }
    Ok(())
}

impl UiControlHub {
    pub fn new() -> Self {
        Self::default()
    }

    /// Register (or refresh) an authenticated UI client for `user_id`.
    pub fn register_client(
        &self,
        client_id: String,
        user_id: String,
        fallback_surface: UiSurface,
        caps: UiClientCapabilities,
        dispatch: UiDispatchFn,
    ) -> UiClientSummary {
        let surface = caps.surface.unwrap_or(fallback_surface);
        let mut state = self.state.lock().expect("ui control state");
        let existing_state = state
            .clients
            .get(&client_id)
            .filter(|c| c.user_id == user_id)
            .map(|c| c.state_tx.borrow().clone())
            .unwrap_or_default();
        let (state_tx, _) = watch::channel(existing_state);
        let entry = RegisteredClient {
            client_id: client_id.clone(),
            user_id,
            surface,
            caps,
            state_tx,
            dispatch,
        };
        let summary = entry.summary();
        state.clients.insert(client_id, entry);
        summary
    }

    /// Update live client state (active page, focused pane, draft/typing flags).
    pub fn update_state(&self, client_id: &str, user_id: &str, next: UiClientState) -> bool {
        let state = self.state.lock().expect("ui control state");
        let Some(client) = state.clients.get(client_id) else {
            return false;
        };
        if client.user_id != user_id {
            return false;
        }
        client.state_tx.send_replace(next);
        true
    }

    /// Unregister a disconnected client and fail all of its in-flight requests.
    pub fn unregister_client(&self, client_id: &str) {
        let mut state = self.state.lock().expect("ui control state");
        state.clients.remove(client_id);
        let stale: Vec<String> = state
            .pending
            .iter()
            .filter(|(_, p)| p.client_id == client_id)
            .map(|(id, _)| id.clone())
            .collect();
        for id in stale {
            if let Some(pending) = state.pending.remove(&id) {
                let _ = pending
                    .reply
                    .send(Err("Client disconnected. Inspect before retrying.".into()));
            }
        }
    }

    /// Immediate user takeover: clears guide state and cancels all in-flight requests for this client.
    pub fn user_takeover(&self, client_id: &str, user_id: &str) -> usize {
        let mut state = self.state.lock().expect("ui control state");
        if let Some(client) = state.clients.get(client_id)
            && client.user_id == user_id
        {
            let mut next = client.state_tx.borrow().clone();
            next.guide_active = false;
            client.state_tx.send_replace(next);
        } else {
            return 0;
        }
        let ids: Vec<String> = state
            .pending
            .iter()
            .filter(|(_, p)| p.client_id == client_id && p.user_id == user_id)
            .map(|(id, _)| id.clone())
            .collect();
        let count = ids.len();
        for id in ids {
            if let Some(pending) = state.pending.remove(&id) {
                let _ = pending.reply.send(Err(
                    "User took over control. Inspect current state before continuing.".into(),
                ));
            }
        }
        count
    }

    /// Complete a pending control request from the exact client and user that owns it.
    pub fn complete_response(
        &self,
        client_id: &str,
        user_id: &str,
        request_id: &str,
        outcome: Result<Value, String>,
    ) -> bool {
        let mut state = self.state.lock().expect("ui control state");
        let matches = state
            .pending
            .get(request_id)
            .is_some_and(|p| p.client_id == client_id && p.user_id == user_id);
        if !matches {
            return false;
        }
        if let Some(pending) = state.pending.remove(request_id) {
            let _ = pending.reply.send(outcome);
            return true;
        }
        false
    }

    /// List connected UI clients owned by `user_id`.
    pub fn list_clients(&self, user_id: &str, surface: Option<UiSurface>) -> Vec<UiClientSummary> {
        let state = self.state.lock().expect("ui control state");
        let mut out: Vec<UiClientSummary> = state
            .clients
            .values()
            .filter(|c| c.user_id == user_id && surface.is_none_or(|s| c.surface == s))
            .map(RegisteredClient::summary)
            .collect();
        out.sort_by(|a, b| a.client_id.cmp(&b.client_id));
        out
    }

    /// Execute a typed UI/TUI control command against a single owner-verified client.
    pub async fn dispatch(
        &self,
        user_id: &str,
        caller_session_id: &str,
        tool_name: &str,
        args: &Value,
    ) -> Value {
        if let Err(error) = validate_control_safety(tool_name, args) {
            return json!({ "ok": false, "message": error });
        }
        let requested_client = args
            .get("clientId")
            .and_then(Value::as_str)
            .filter(|v| !v.trim().is_empty());
        let requested_surface = match args.get("surface").and_then(Value::as_str) {
            Some(raw) => match UiSurface::parse(raw) {
                Some(surface) => Some(surface),
                None => {
                    return json!({
                        "ok": false,
                        "message": format!("Unknown surface \"{raw}\". Expected tui, web, or desktop.")
                    });
                }
            },
            None if tool_name.starts_with("tui.") => Some(UiSurface::Tui),
            None => None,
        };
        let target = {
            let state = self.state.lock().expect("ui control state");
            let mut candidates: Vec<&RegisteredClient> = state
                .clients
                .values()
                .filter(|c| c.user_id == user_id)
                .filter(|c| requested_surface.is_none_or(|s| c.surface == s))
                .collect();
            if let Some(cid) = requested_client {
                candidates.retain(|c| c.client_id == cid);
            } else if candidates.len() > 1 {
                let bound: Vec<&RegisteredClient> = candidates
                    .iter()
                    .copied()
                    .filter(|c| c.caps.session_id.as_deref() == Some(caller_session_id))
                    .collect();
                if bound.len() == 1 {
                    candidates = bound;
                }
            }
            if candidates.is_empty() {
                if tool_name == "ui.inspect" && requested_client.is_none() {
                    let all: Vec<UiClientSummary> = state
                        .clients
                        .values()
                        .filter(|c| c.user_id == user_id)
                        .map(RegisteredClient::summary)
                        .collect();
                    return json!({
                        "ok": true,
                        "message": "No matching connected UI client found.",
                        "data": { "clients": all }
                    });
                }
                return json!({
                    "ok": false,
                    "message": "No connected UI client found for this account. Open Jait TUI or Web first."
                });
            }
            if candidates.len() > 1 {
                let summaries: Vec<UiClientSummary> =
                    candidates.into_iter().map(RegisteredClient::summary).collect();
                return json!({
                    "ok": false,
                    "message": "Multiple UI clients are connected. Specify clientId to target one window or terminal.",
                    "data": { "clients": summaries }
                });
            }
            let chosen = candidates[0];
            if let Some(cap) = required_capability(tool_name)
                && !client_supports(&chosen.caps, cap)
            {
                return json!({
                    "ok": false,
                    "message": format!("Connected {} client does not support {}.", chosen.surface.as_str(), cap),
                    "data": { "client": chosen.summary() }
                });
            }
            (
                chosen.client_id.clone(),
                chosen.surface,
                chosen.state_tx.subscribe(),
                Arc::clone(&chosen.dispatch),
            )
        };
        let (client_id, surface, mut state_rx, dispatch_fn) = target;

        if is_disruptive(tool_name, args) {
            let draft_wait_ms = args
                .get("draftWaitMs")
                .and_then(Value::as_u64)
                .unwrap_or(5_000)
                .min(MAX_DRAFT_WAIT_MS);
            if state_rx.borrow().draft_busy() {
                if draft_wait_ms == 0 {
                    return json!({
                        "ok": false,
                        "message": "DRAFT_ACTIVE: The user has an active draft or is typing. Wait or use noFocus: true.",
                        "data": { "clientId": client_id, "code": "DRAFT_ACTIVE" }
                    });
                }
                let deadline = tokio::time::Instant::now() + Duration::from_millis(draft_wait_ms);
                while state_rx.borrow().draft_busy() {
                    let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
                    if remaining.is_zero() {
                        return json!({
                            "ok": false,
                            "message": "DRAFT_ACTIVE: Timed out waiting for user draft to finish; unsaved input preserved.",
                            "data": { "clientId": client_id, "code": "DRAFT_ACTIVE" }
                        });
                    }
                    match tokio::time::timeout(remaining, state_rx.changed()).await {
                        Ok(Ok(())) => {}
                        _ => {
                            return json!({
                                "ok": false,
                                "message": "DRAFT_ACTIVE: Timed out waiting for user draft to finish; unsaved input preserved.",
                                "data": { "clientId": client_id, "code": "DRAFT_ACTIVE" }
                            });
                        }
                    }
                }
            }
        }

        let request_id = Uuid::new_v4().to_string();
        let (tx, rx) = oneshot::channel();
        {
            let mut state = self.state.lock().expect("ui control state");
            if !state
                .clients
                .get(&client_id)
                .is_some_and(|c| c.user_id == user_id)
            {
                return json!({
                    "ok": false,
                    "message": "Target UI client disconnected before dispatch."
                });
            }
            state.pending.insert(
                request_id.clone(),
                PendingControl {
                    user_id: user_id.to_owned(),
                    client_id: client_id.clone(),
                    reply: tx,
                },
            );
        }

        let payload = json!({
            "requestId": request_id,
            "command": tool_name,
            "params": args,
            "callerSessionId": caller_session_id,
            "surface": surface.as_str(),
        });
        if !dispatch_fn(payload) {
            self.state
                .lock()
                .expect("ui control state")
                .pending
                .remove(&request_id);
            return json!({
                "ok": false,
                "message": "Could not deliver control step to client. Inspect before retrying."
            });
        }

        match tokio::time::timeout(DEFAULT_CONTROL_TIMEOUT, rx).await {
            Ok(Ok(Ok(data))) => json!({
                "ok": true,
                "message": format!("{tool_name} completed on {} ({client_id}).", surface.as_str()),
                "data": data,
            }),
            Ok(Ok(Err(error))) => json!({
                "ok": false,
                "message": error,
                "data": { "clientId": client_id }
            }),
            Ok(Err(_)) => json!({
                "ok": false,
                "message": "UI control step was cancelled."
            }),
            Err(_) => {
                self.state
                    .lock()
                    .expect("ui control state")
                    .pending
                    .remove(&request_id);
                json!({
                    "ok": false,
                    "message": "No acknowledgement from UI client. Inspect before retrying.",
                    "data": { "clientId": client_id }
                })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tui_caps(session: &str) -> UiClientCapabilities {
        UiClientCapabilities {
            surface: Some(UiSurface::Tui),
            session_id: Some(session.into()),
            label: Some("main-tui".into()),
            supports_snapshot: true,
            supports_panes: true,
            supports_tabs: true,
            supports_peek: true,
            supports_layouts: true,
        }
    }

    #[tokio::test]
    async fn enforces_owner_isolation_and_single_client_targeting() {
        let hub = Arc::new(UiControlHub::new());
        let hub_reply = Arc::clone(&hub);
        hub.register_client(
            "c-alice".into(),
            "alice".into(),
            UiSurface::Tui,
            tui_caps("s-1"),
            Arc::new(move |payload| {
                let req_id = payload["requestId"].as_str().unwrap().to_owned();
                let h = Arc::clone(&hub_reply);
                tokio::spawn(async move {
                    h.complete_response(
                        "c-alice",
                        "alice",
                        &req_id,
                        Ok(json!({ "lines": ["Jait Workspace"], "focusedPane": "chat-1" })),
                    );
                });
                true
            }),
        );

        let denied = hub
            .dispatch(
                "bob",
                "s-1",
                "tui.snapshot",
                &json!({ "clientId": "c-alice" }),
            )
            .await;
        assert_eq!(denied["ok"], false);

        let ok = hub
            .dispatch("alice", "s-1", "tui.snapshot", &json!({}))
            .await;
        assert_eq!(ok["ok"], true);
        assert_eq!(ok["data"]["focusedPane"], "chat-1");
    }

    #[tokio::test]
    async fn refuses_protected_approval_and_secret_controls() {
        let hub = UiControlHub::new();
        for (tool, args) in [
            ("ui.activate", json!({ "target": "approval.approve" })),
            ("ui.activate", json!({ "target": "settings.api_key" })),
            (
                "tui.pane",
                json!({ "action": "send", "paneId": "consent-prompt", "text": "a" }),
            ),
        ] {
            let res = hub.dispatch("alice", "s-1", tool, &args).await;
            assert_eq!(res["ok"], false, "expected refusal for {tool} {args}");
        }
    }

    #[tokio::test]
    async fn respects_draft_wait_and_allows_no_focus_background_updates() {
        let hub = Arc::new(UiControlHub::new());
        let hub_reply = Arc::clone(&hub);
        hub.register_client(
            "c1".into(),
            "alice".into(),
            UiSurface::Tui,
            tui_caps("s-1"),
            Arc::new(move |payload| {
                let req_id = payload["requestId"].as_str().unwrap().to_owned();
                let h = Arc::clone(&hub_reply);
                tokio::spawn(async move {
                    h.complete_response("c1", "alice", &req_id, Ok(json!({ "opened": true })));
                });
                true
            }),
        );
        hub.update_state(
            "c1",
            "alice",
            UiClientState {
                has_draft: true,
                user_typing: true,
                ..Default::default()
            },
        );

        let blocked = hub
            .dispatch(
                "alice",
                "s-1",
                "ui.navigate",
                &json!({ "target": "settings", "draftWaitMs": 0 }),
            )
            .await;
        assert_eq!(blocked["ok"], false);
        assert_eq!(blocked["data"]["code"], "DRAFT_ACTIVE");

        let bg = hub
            .dispatch(
                "alice",
                "s-1",
                "tui.pane",
                &json!({ "action": "open", "view": "terminal", "noFocus": true }),
            )
            .await;
        assert_eq!(bg["ok"], true);

        let hub_clear = Arc::clone(&hub);
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(30)).await;
            hub_clear.update_state("c1", "alice", UiClientState::default());
        });
        let after_wait = hub
            .dispatch(
                "alice",
                "s-1",
                "ui.navigate",
                &json!({ "target": "settings", "draftWaitMs": 500 }),
            )
            .await;
        assert_eq!(after_wait["ok"], true);
    }

    #[tokio::test]
    async fn takeover_cancels_inflight_requests_and_discards_late_replies() {
        let hub = Arc::new(UiControlHub::new());
        let captured_id = Arc::new(Mutex::new(None::<String>));
        let cap_clone = Arc::clone(&captured_id);
        hub.register_client(
            "c1".into(),
            "alice".into(),
            UiSurface::Tui,
            tui_caps("s-1"),
            Arc::new(move |payload| {
                *cap_clone.lock().unwrap() = payload["requestId"].as_str().map(str::to_owned);
                true
            }),
        );

        let hub_task = Arc::clone(&hub);
        let handle = tokio::spawn(async move {
            hub_task
                .dispatch("alice", "s-1", "ui.show", &json!({ "target": "model" }))
                .await
        });
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert_eq!(hub.user_takeover("c1", "alice"), 1);

        let result = handle.await.unwrap();
        assert_eq!(result["ok"], false);
        assert!(result["message"].as_str().unwrap().contains("took over"));

        let late_id = captured_id.lock().unwrap().clone().unwrap();
        assert!(!hub.complete_response("c1", "alice", &late_id, Ok(json!({}))));
    }
}
