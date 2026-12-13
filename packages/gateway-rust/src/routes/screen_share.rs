//! Opt-in authenticated lifecycle routes. Media and WebSocket effects remain explicit
//! trusted host ports; state commits precede signaling just as in the TS routes.

#[cfg(test)]
mod approval_error_tests {
    use super::*;

    #[tokio::test]
    async fn host_errors_preserve_message_and_non_error_uses_fallback() {
        for (error, expected) in [
            (
                ScreenShareError::Message("signal failed".into()),
                "signal failed",
            ),
            (
                ScreenShareError::Thrown(json!("failure")),
                "Unknown share session.",
            ),
        ] {
            let response = approval_error(error);
            assert_eq!(response.status(), 404);
            let body = axum::body::to_bytes(response.into_body(), 1024)
                .await
                .unwrap();
            let value: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(value["error"], expected);
        }
    }
}
use super::auth::{self, AuthState, response};
use crate::{
    services::{
        calendar::js_text,
        screen_share::{ScreenShareService, StartOptions},
    },
    text::js_trim,
};
use axum::{
    Router,
    extract::{Path, Request, State},
    response::Response,
    routing::{get, post},
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug)]
pub enum ScreenShareError {
    Message(String),
    Thrown(Value),
}
#[derive(Clone, Debug)]
pub enum ScreenShareEffect {
    Broadcast(Value),
    StartRequest {
        session_id: String,
        host_device_id: String,
        viewer_device_ids: Option<Vec<String>>,
        options: Value,
    },
    Handoff {
        /// The share after the handoff; the host must not reacquire the domain lock.
        session: Value,
        session_id: String,
        control_owner: String,
    },
    Capture,
    Record,
}
pub type ScreenSharePort =
    Arc<dyn Fn(ScreenShareEffect) -> Result<Value, ScreenShareError> + Send + Sync>;

/// Native viewer-control coordinator seam backed by `ScreenShareControlCoordinator`.
pub trait ScreenShareControlPort: Send + Sync {
    fn can_access_node(&self, user_id: &str, node_id: &str) -> bool;
    fn start(
        &self,
        user_id: &str,
        share_id: &str,
        chat_id: &str,
        viewer_id: &str,
        request_id: &str,
    ) -> Result<Value, String>;
    fn cancel(
        &self,
        user_id: &str,
        share_id: &str,
        chat_id: &str,
        viewer_id: &str,
        request_id: &str,
    ) -> Result<(), String>;
    fn stop(&self, user_id: &str, share_id: &str, chat_id: &str, viewer_id: &str, control_id: &str);
    fn act(
        &self,
        user_id: &str,
        share_id: &str,
        chat_id: &str,
        viewer_id: &str,
        control_id: &str,
        input: Value,
    ) -> Result<(), String>;
    fn read_clipboard(
        &self,
        user_id: &str,
        share_id: &str,
        chat_id: &str,
        viewer_id: &str,
        control_id: &str,
    ) -> Result<Option<String>, String>;
    fn write_clipboard(
        &self,
        user_id: &str,
        share_id: &str,
        chat_id: &str,
        viewer_id: &str,
        control_id: &str,
        text: &str,
    ) -> Result<(), String>;
    fn stop_for_share(&self, share_id: &str);
    fn stop_for_viewer(&self, share_id: &str, viewer_id: &str);
    /// Clear local state without sending a WebSocket request.
    fn node_disconnected(&self, node_id: &str);
    fn stop_for_node(
        &self,
        user_id: &str,
        node_id: &str,
        chat_id: &str,
        strict: bool,
    ) -> Result<(), String>;
}

#[derive(Clone)]
pub struct ScreenShareRoutes {
    pub auth: AuthState,
    pub service: Arc<Mutex<ScreenShareService>>,
    pub port: ScreenSharePort,
    pub control: Option<Arc<dyn ScreenShareControlPort>>,
}
impl ScreenShareRoutes {
    pub fn router(self) -> Router {
        Router::new()
            .route("/api/screen-share/state", get(handle))
            .route("/api/screen-share/devices", get(handle))
            .route("/api/screen-share/devices/register", post(handle))
            .route("/api/screen-share/start", post(handle))
            .route("/api/screen-share/chat/{chat_id}", get(chat))
            .route("/api/screen-share/approve", post(handle))
            .route("/api/screen-share/handoff", post(handle))
            .route("/api/screen-share/join", post(handle))
            .route("/api/screen-share/leave", post(handle))
            .route("/api/screen-share/stop", post(handle))
            .route("/api/screen-share/transfer-control", post(handle))
            .route(
                "/api/screen-share/control/{operation}",
                post(control_operation),
            )
            .route("/api/screen-share/capture", post(handle))
            .route("/api/screen-share/record", post(handle))
            .with_state(self)
    }
}
// JSON objects cannot carry callable own toString/valueOf methods. String's
// string-hint conversion therefore fails when the inherited toString is shadowed.
fn string(value: &Value) -> Result<String, String> {
    match value {
        Value::Object(fields) if fields.contains_key("toString") => Err("No default value".into()),
        Value::Array(values) => values
            .iter()
            .map(|v| {
                if v.is_null() {
                    Ok(String::new())
                } else {
                    string(v)
                }
            })
            .collect::<Result<Vec<_>, _>>()
            .map(|items| items.join(",")),
        _ => Ok(js_text(value)),
    }
}
fn field(body: &Value, key: &str) -> Result<String, String> {
    let value = body
        .get(key)
        .filter(|v| !v.is_null())
        .map(string)
        .transpose()?
        .unwrap_or_default();
    Ok(js_trim(&value).into())
}
fn array(body: &Value, key: &str) -> Result<Option<Vec<String>>, String> {
    body.get(key)
        .and_then(Value::as_array)
        .map(|values| values.iter().map(string).collect())
        .transpose()
}
fn caught(error: ScreenShareError, fallback: &str) -> Response {
    response(
        400,
        json!({"error":match error{ScreenShareError::Message(message)=>message,ScreenShareError::Thrown(_)=>fallback.into()}}),
    )
}
fn approval_error(error: ScreenShareError) -> Response {
    let message = match error {
        ScreenShareError::Message(message) => message,
        ScreenShareError::Thrown(_) => "Unknown share session.".into(),
    };
    response(404, json!({"error":message}))
}

fn uncaught(error: ScreenShareError) -> Response {
    // Fastify serializes Error instances and non-Error throws differently.
    match error {
        ScreenShareError::Message(message) => response(
            500,
            json!({"statusCode":500,"error":"Internal Server Error","message":message}),
        ),
        ScreenShareError::Thrown(value) => {
            let code = value
                .get("statusCode")
                .filter(|v| crate::services::calendar::truthy(v))
                .or_else(|| value.get("status"));
            let status = code
                .map(|v| crate::execution::command_timeout::number(Some(v)))
                .filter(|v| v.is_finite() && v.fract() == 0.0 && (400.0..=599.0).contains(v))
                .map(|v| v as u16)
                .unwrap_or(500);
            response(status, value)
        }
    }
}
// Read chat ownership through the database worker, never while holding the
// screen-share domain lock. Both chats and persistent agent threads can own a
// share, matching the TypeScript ControlAccess policy.
pub(crate) async fn authorize_chat(
    auth: &AuthState,
    chat_id: &str,
    user_id: &str,
) -> Result<(), Response> {
    let chat = chat_id.to_owned();
    let user = user_id.to_owned();
    let allowed = auth
        .with_database(move |db| {
            let allowed = db.query_row(
                "SELECT EXISTS(SELECT 1 FROM sessions WHERE id=?1 AND user_id=?2) OR EXISTS(SELECT 1 FROM agent_threads WHERE id=?1 AND user_id=?2)",
                rusqlite::params![chat, user],
                |row| row.get::<_, bool>(0),
            )?;
            Ok(allowed)
        })
        .await;
    match allowed {
        Ok(true) => Ok(()),
        Ok(false) => Err(response(404, json!({"error":"Chat not found."}))),
        Err(_) => Err(auth::internal_error()),
    }
}

// Determine the owning chat only after the route's earlier input checks would
// pass. Session ids and their chat bindings are immutable, so this snapshot is
// safe to authorize before reacquiring the lock for the state transition.
fn chat_for_request(service: &ScreenShareService, path: &str, body: &Value) -> Option<String> {
    if path == "/api/screen-share/start" {
        let host = field(body, "hostDeviceId").ok()?;
        array(body, "viewerDeviceIds").ok()?;
        if host.is_empty() {
            return None;
        }
        // The reference coerces these fields before it checks authorization.
        for key in ["chatId", "nodeId", "reason"] {
            if let Some(value) = body
                .get(key)
                .filter(|v| crate::services::calendar::truthy(v))
            {
                string(value).ok()?;
            }
        }
        let value = body
            .get("chatId")
            .filter(|v| crate::services::calendar::truthy(v))?;
        let chat = js_trim(&string(value).ok()?).to_owned();
        return (!chat.is_empty()).then_some(chat);
    }
    let id = field(body, "sessionId").ok()?;
    if id.is_empty() {
        return None;
    }
    match path {
        "/api/screen-share/approve" | "/api/screen-share/stop" => {}
        "/api/screen-share/handoff" => {
            field(body, "chatId").ok()?;
            if body["controlOwner"] != "agent" && body["controlOwner"] != "user" {
                return None;
            }
        }
        "/api/screen-share/join" | "/api/screen-share/leave" => {
            if field(body, "viewerDeviceId").ok()?.is_empty() {
                return None;
            }
            if path.ends_with("/leave")
                && service.session(&id).is_none_or(|s| s["status"] == "idle")
            {
                return None;
            }
        }
        "/api/screen-share/transfer-control" => {
            if field(body, "controllerDeviceId").ok()?.is_empty() {
                return None;
            }
        }
        _ => return None,
    }
    service.session(&id)?["chatId"]
        .as_str()
        .filter(|chat| !chat.is_empty())
        .map(str::to_owned)
}

async fn chat(
    State(state): State<ScreenShareRoutes>,
    Path(chat_id): Path<String>,
    request: Request,
) -> Response {
    let user = match auth::require_user(&state.auth, request.headers()).await {
        Ok(user) => user,
        Err(error) => return *error,
    };
    if let Err(error) = authorize_chat(&state.auth, &chat_id, &user.id).await {
        return error;
    }
    let service = match state.service.lock() {
        Ok(service) => service,
        Err(_) => return auth::internal_error(),
    };
    match service.chat_session(&chat_id) {
        Some(session) => response(200, json!({"session":session})),
        None => response(404, json!({"error":"No active share for this chat."})),
    }
}

fn start_options(session: &Value) -> Value {
    json!({"chatId":session["chatId"],"nodeId":session["nodeId"],"initiatedBy":session["initiatedBy"],
        "requireConsent":session["pendingApproval"],"reason":session["reason"]})
}

async fn handle(State(state): State<ScreenShareRoutes>, request: Request) -> Response {
    let method = request.method().clone();
    let headers = request.headers().clone();
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(error) => return *error,
    };
    let path = request.uri().path().to_owned();
    let body = match auth::parse_body_for_method(&method, request.into_body(), &headers).await {
        Ok(body) => body,
        Err(error) => return *error,
    };
    let chat = match state.service.lock() {
        Ok(service) => chat_for_request(&service, &path, &body),
        Err(_) => return auth::internal_error(),
    };
    if let Some(chat_id) = chat
        && let Err(error) = authorize_chat(&state.auth, &chat_id, &user.id).await
    {
        return error;
    }
    // Only the lifecycle routes can wait for the control node to acknowledge
    // teardown. Those handlers release the domain lock before the node call.
    if state.control.is_some()
        && matches!(
            path.as_str(),
            "/api/screen-share/start"
                | "/api/screen-share/handoff"
                | "/api/screen-share/leave"
                | "/api/screen-share/stop"
                | "/api/screen-share/transfer-control"
        )
    {
        return tokio::task::spawn_blocking(move || {
            handle_share_request(&state, &path, &body, &user.id)
        })
        .await
        .unwrap_or_else(|_| auth::internal_error());
    }
    handle_share_request(&state, &path, &body, &user.id)
}

fn revoke_share_control(control: &dyn ScreenShareControlPort, user_id: &str, session: &Value) {
    if let Some(id) = session["id"].as_str() {
        control.stop_for_share(id);
    }
    if let (Some(node), Some(chat)) = (session["nodeId"].as_str(), session["chatId"].as_str()) {
        let _ = control.stop_for_node(user_id, node, chat, false);
    }
}

fn handle_share_request(
    state: &ScreenShareRoutes,
    path: &str,
    body: &Value,
    user_id: &str,
) -> Response {
    let mut service = match state.service.lock() {
        Ok(service) => service,
        Err(_) => return auth::internal_error(),
    };
    let invoke = |effect| (state.port)(effect);
    macro_rules! parsed {
        ($result:expr) => {
            match $result {
                Ok(value) => value,
                Err(message) => return uncaught(ScreenShareError::Message(message)),
            }
        };
    }
    match path {
        "/api/screen-share/state" => response(200, service.state()),
        "/api/screen-share/devices" => response(200, json!({"devices":service.state()["devices"]})),
        "/api/screen-share/devices/register" => {
            let id = parsed!(field(body, "id"));
            let name = parsed!(field(body, "name"));
            let platform = body
                .get("platform")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let capabilities = parsed!(array(body, "capabilities")).unwrap_or_default();
            if id.is_empty()
                || name.is_empty()
                || !matches!(platform, "desktop" | "react-native" | "web")
            {
                return response(
                    400,
                    json!({"error":"Invalid device: id, name, and platform (desktop|react-native|web) required."}),
                );
            }
            let device=service.register_device(json!({"id":id,"name":name,"platform":platform,"authorized":true,"capabilities":capabilities}));
            response(200, json!({"ok":true,"device":device}))
        }
        "/api/screen-share/start" => {
            let host = parsed!(field(body, "hostDeviceId"));
            let viewers = parsed!(array(body, "viewerDeviceIds"));
            if host.is_empty() {
                return response(400, json!({"error":"hostDeviceId is required."}));
            }
            let optional = |key: &str| -> Result<Option<String>, String> {
                match body
                    .get(key)
                    .filter(|v| crate::services::calendar::truthy(v))
                {
                    Some(v) => Ok(Some(js_trim(&string(v)?).to_owned())),
                    None => Ok(None),
                }
            };
            let chat_id = parsed!(optional("chatId"));
            let node_id = parsed!(optional("nodeId"));
            let initiated_by_agent = body["initiatedBy"] == "agent";
            let require_consent = chat_id.as_ref().is_some_and(|chat| !chat.is_empty())
                || initiated_by_agent
                || body["requireConsent"] == true;
            // The reference currently forwards reason to the host but does not store it for this route.
            let reason = match body
                .get("reason")
                .filter(|v| crate::services::calendar::truthy(v))
            {
                Some(v) => Some(parsed!(string(v))),
                None => None,
            };
            let previous = chat_id
                .as_deref()
                .and_then(|chat| service.chat_session(chat));
            let mut replaced = None;
            let result = (|| {
                let session = service
                    .start_with_options(
                        &host,
                        viewers.as_deref(),
                        StartOptions {
                            chat_id,
                            node_id,
                            initiated_by_agent,
                            require_consent,
                            reason: None,
                        },
                    )
                    .map_err(ScreenShareError::Message)?;
                if let Some(stopped) = previous
                    .as_ref()
                    .and_then(|previous| previous["id"].as_str())
                    .and_then(|id| service.session(id))
                    .filter(|old| old["status"] == "idle")
                {
                    replaced = Some(stopped.clone());
                    invoke(ScreenShareEffect::Broadcast(stopped))?;
                }
                invoke(ScreenShareEffect::Broadcast(session.clone()))?;
                invoke(ScreenShareEffect::StartRequest {
                    session_id: session["id"].as_str().expect("native id").into(),
                    host_device_id: host,
                    viewer_device_ids: viewers,
                    options: json!({"chatId":session["chatId"],"nodeId":session["nodeId"],"initiatedBy":session["initiatedBy"],"requireConsent":require_consent,"reason":reason}),
                })?;
                Ok(session)
            })();
            drop(service);
            if let (Some(control), Some(stopped)) = (&state.control, replaced) {
                revoke_share_control(control.as_ref(), user_id, &stopped);
            }
            match result {
                Ok(session) => response(200, json!({"ok":true,"session":session})),
                Err(error) => caught(error, "Failed to start screen share."),
            }
        }
        "/api/screen-share/approve" => {
            let id = parsed!(field(body, "sessionId"));
            if id.is_empty() {
                return response(400, json!({"error":"sessionId is required."}));
            }
            let Some(existing) = service.session(&id) else {
                return response(404, json!({"error":"Unknown share session."}));
            };
            if existing["status"] != "sharing"
                || (body["approved"] != true && existing["pendingApproval"] != true)
            {
                return response(
                    409,
                    json!({"error":"Screen share approval is no longer pending."}),
                );
            }
            match service.approve(&id, body["approved"] == true) {
                Ok(session) => match invoke(ScreenShareEffect::Broadcast(session.clone())) {
                    Ok(_) => response(200, json!({"ok":true,"session":session})),
                    Err(error) => approval_error(error),
                },
                Err(message) => response(404, json!({"error":message})),
            }
        }
        "/api/screen-share/handoff" => {
            let id = parsed!(field(body, "sessionId"));
            let chat_id = parsed!(field(body, "chatId"));
            if id.is_empty() {
                return response(400, json!({"error":"sessionId is required."}));
            }
            if body["controlOwner"] != "agent" && body["controlOwner"] != "user" {
                return response(400, json!({"error":"controlOwner must be user or agent."}));
            }
            let Some(existing) = service.session(&id) else {
                return response(404, json!({"error":"Unknown share session."}));
            };
            if existing["chatId"]
                .as_str()
                .is_some_and(|owner| !owner.is_empty() && owner != chat_id)
            {
                return response(
                    403,
                    json!({"error":"This screen share belongs to another chat."}),
                );
            }
            if existing["status"] != "sharing" || existing["pendingApproval"] == true {
                return response(
                    409,
                    json!({"error":"Screen share is not active and approved."}),
                );
            }
            let owner = if body["controlOwner"] == "agent" {
                "agent"
            } else {
                "user"
            };
            let changing = existing["controlOwner"] != owner;
            if changing
                && let Some(control) = &state.control
                && let (Some(node), Some(chat)) =
                    (existing["nodeId"].as_str(), existing["chatId"].as_str())
            {
                drop(service);
                if let Err(message) = control.stop_for_node(user_id, node, chat, true) {
                    return approval_error(ScreenShareError::Message(message));
                }
                service = match state.service.lock() {
                    Ok(service) => service,
                    Err(_) => return auth::internal_error(),
                };
            }
            match service.handoff(&id, owner) {
                Ok(session) => {
                    let effect =
                        invoke(ScreenShareEffect::Broadcast(session.clone())).and_then(|_| {
                            invoke(ScreenShareEffect::Handoff {
                                session: session.clone(),
                                session_id: id.clone(),
                                control_owner: owner.into(),
                            })
                        });
                    drop(service);
                    if changing && let Some(control) = &state.control {
                        control.stop_for_share(&id);
                    }
                    match effect {
                        Ok(_) => response(200, json!({"ok":true,"session":session})),
                        Err(error) => approval_error(error),
                    }
                }
                Err(message) => response(404, json!({"error":message})),
            }
        }
        "/api/screen-share/join" => {
            let id = parsed!(field(body, "sessionId"));
            let viewer = parsed!(field(body, "viewerDeviceId"));
            if id.is_empty() {
                return response(400, json!({"error":"sessionId is required."}));
            }
            if viewer.is_empty() {
                return response(400, json!({"error":"viewerDeviceId is required."}));
            }
            if service.session(&id).is_none() {
                return response(404, json!({"error":"Unknown share session."}));
            }
            let result = (|| {
                let session = service
                    .add_viewer(&id, &viewer)
                    .map_err(ScreenShareError::Message)?;
                invoke(ScreenShareEffect::Broadcast(session.clone()))?;
                if session["pendingApproval"] != true && session["status"] == "sharing" {
                    let viewers = vec![viewer.clone()];
                    let mut options = start_options(&session);
                    options["requireConsent"] = json!(false);
                    invoke(ScreenShareEffect::StartRequest {
                        session_id: id,
                        host_device_id: session["hostDeviceId"].as_str().unwrap_or_default().into(),
                        viewer_device_ids: Some(viewers),
                        options,
                    })?;
                }
                Ok(session)
            })();
            match result {
                Ok(session) => response(200, json!({"ok":true,"session":session})),
                Err(error) => caught(error, "Cannot join this screen share."),
            }
        }
        "/api/screen-share/leave" => {
            let id = parsed!(field(body, "sessionId"));
            let viewer = parsed!(field(body, "viewerDeviceId"));
            if id.is_empty() || viewer.is_empty() {
                return response(
                    400,
                    json!({"error":"sessionId and viewerDeviceId are required."}),
                );
            }
            if service
                .session(&id)
                .is_none_or(|session| session["status"] == "idle")
            {
                return response(404, json!({"error":"Unknown active share session."}));
            }
            let removed = service
                .remove_viewer(&id, &viewer)
                .map_err(ScreenShareError::Message);
            let result = removed.as_ref().map_err(Clone::clone).and_then(|session| {
                invoke(ScreenShareEffect::Broadcast(session.clone()))?;
                Ok(session)
            });
            drop(service);
            if removed.is_ok()
                && let Some(control) = &state.control
            {
                control.stop_for_viewer(&id, &viewer);
            }
            match result {
                Ok(session) => response(200, json!({"ok":true,"session":session})),
                Err(error) => caught(error, "Could not leave the share."),
            }
        }
        "/api/screen-share/stop" => {
            let session_id = parsed!(field(body, "sessionId"));
            let session =
                service.stop_session((!session_id.is_empty()).then_some(session_id.as_str()));
            if session.is_null() {
                return response(200, json!({"ok":true,"session":session}));
            }
            let result = invoke(ScreenShareEffect::Broadcast(session.clone()));
            drop(service);
            if let Some(control) = &state.control {
                revoke_share_control(control.as_ref(), user_id, &session);
            }
            match result {
                Ok(_) => response(200, json!({"ok":true,"session":session})),
                Err(error) => uncaught(error),
            }
        }
        "/api/screen-share/transfer-control" => {
            let controller = parsed!(field(body, "controllerDeviceId"));
            if controller.is_empty() {
                return response(400, json!({"error":"controllerDeviceId is required."}));
            }
            let session_id = parsed!(field(body, "sessionId"));
            let transferred = service
                .transfer_session(
                    &controller,
                    (!session_id.is_empty()).then_some(session_id.as_str()),
                )
                .map_err(ScreenShareError::Message);
            let result = transferred
                .as_ref()
                .map_err(Clone::clone)
                .and_then(|session| {
                    invoke(ScreenShareEffect::Broadcast(session.clone()))?;
                    Ok(session)
                });
            drop(service);
            if let (Some(control), Ok(session)) = (&state.control, &transferred) {
                revoke_share_control(control.as_ref(), user_id, session);
            }
            match result {
                Ok(session) => response(200, json!({"ok":true,"session":session})),
                Err(error) => caught(error, "Failed to transfer control."),
            }
        }
        "/api/screen-share/capture" => match invoke(ScreenShareEffect::Capture) {
            Ok(capture) => response(200, json!({"ok":true,"capture":capture})),
            Err(error) => uncaught(error),
        },
        "/api/screen-share/record" => match invoke(ScreenShareEffect::Record) {
            Ok(recording) => response(200, json!({"ok":true,"recording":recording})),
            Err(error) => uncaught(error),
        },
        _ => unreachable!("registered screen-share path"),
    }
}

async fn control_operation(
    State(state): State<ScreenShareRoutes>,
    Path(operation): Path<String>,
    request: Request,
) -> Response {
    let headers = request.headers().clone();
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(error) => return *error,
    };
    let body = match auth::parse_body(request.into_body(), &headers).await {
        Ok(body) => body,
        Err(error) => return *error,
    };
    let read = |name: &str| -> String {
        body.get(name)
            .and_then(Value::as_str)
            .filter(|value| value.len() <= 256)
            .unwrap_or_default()
            .to_owned()
    };
    let share_id = read("sessionId");
    let chat_id = read("chatId");
    let viewer_id = read("viewerDeviceId");
    let control_id = read("controlId");
    let request_id = read("requestId");
    let is_request_op = matches!(operation.as_str(), "start" | "cancel");
    if share_id.is_empty()
        || chat_id.is_empty()
        || viewer_id.is_empty()
        || (is_request_op && request_id.is_empty())
        || (!is_request_op && control_id.is_empty())
    {
        return response(
            400,
            json!({"error":"Share, chat, viewer and control identifiers are required."}),
        );
    }
    if let Err(error) = authorize_chat(&state.auth, &chat_id, &user.id).await {
        return error;
    }
    let Some(control) = state.control.clone() else {
        return response(503, json!({"error":"Screen control is unavailable."}));
    };
    let share = match state.service.lock() {
        Ok(service) => service.session(&share_id),
        Err(_) => return auth::internal_error(),
    };
    let Some(share) = share.filter(|s| s["chatId"].as_str() == Some(chat_id.as_str())) else {
        return response(404, json!({"error":"Share not found."}));
    };
    let node_id = share["nodeId"].as_str().unwrap_or_default().to_owned();
    if !matches!(operation.as_str(), "stop" | "cancel") && !node_id.is_empty() {
        let authority = control.clone();
        let user_id = user.id.clone();
        let allowed =
            tokio::task::spawn_blocking(move || authority.can_access_node(&user_id, &node_id))
                .await;
        match allowed {
            Ok(true) => {}
            Ok(false) => return response(404, json!({"error":"Node not found."})),
            Err(_) => return auth::internal_error(),
        }
    }
    let user_id = user.id;
    match operation.as_str() {
        "start" => {
            let outcome = tokio::task::spawn_blocking(move || {
                control.start(&user_id, &share_id, &chat_id, &viewer_id, &request_id)
            })
            .await;
            match outcome {
                Ok(Ok(mut payload)) => {
                    if let Some(obj) = payload.as_object_mut() {
                        obj.insert("ok".into(), json!(true));
                    }
                    response(200, payload)
                }
                Ok(Err(error)) => response(409, json!({"error": error})),
                Err(_) => auth::internal_error(),
            }
        }
        "cancel" => {
            let outcome = tokio::task::spawn_blocking(move || {
                control.cancel(&user_id, &share_id, &chat_id, &viewer_id, &request_id)
            })
            .await;
            match outcome {
                Ok(Ok(())) => response(200, json!({"ok": true})),
                Ok(Err(error)) => response(409, json!({"error": error})),
                Err(_) => auth::internal_error(),
            }
        }
        "stop" => {
            let outcome = tokio::task::spawn_blocking(move || {
                control.stop(&user_id, &share_id, &chat_id, &viewer_id, &control_id);
            })
            .await;
            match outcome {
                Ok(()) => response(200, json!({"ok": true})),
                Err(_) => auth::internal_error(),
            }
        }
        "act" => {
            let Some(input) = body.get("input").filter(|v| v.is_object()).cloned() else {
                return response(400, json!({"error":"Input is required."}));
            };
            let outcome = tokio::task::spawn_blocking(move || {
                control.act(
                    &user_id,
                    &share_id,
                    &chat_id,
                    &viewer_id,
                    &control_id,
                    input,
                )
            })
            .await;
            match outcome {
                Ok(Ok(())) => response(200, json!({"ok": true})),
                Ok(Err(error)) => response(409, json!({"error": error})),
                Err(_) => auth::internal_error(),
            }
        }
        "clipboard-read" => {
            let outcome = tokio::task::spawn_blocking(move || {
                control.read_clipboard(&user_id, &share_id, &chat_id, &viewer_id, &control_id)
            })
            .await;
            match outcome {
                Ok(Ok(text)) => response(200, json!({"ok": true, "text": text})),
                Ok(Err(error)) => response(409, json!({"error": error})),
                Err(_) => auth::internal_error(),
            }
        }
        "clipboard-write" => {
            let Some(text) = body.get("text").and_then(Value::as_str).map(str::to_owned) else {
                return response(400, json!({"error":"Clipboard text is required."}));
            };
            let outcome = tokio::task::spawn_blocking(move || {
                control.write_clipboard(
                    &user_id,
                    &share_id,
                    &chat_id,
                    &viewer_id,
                    &control_id,
                    &text,
                )
            })
            .await;
            match outcome {
                Ok(Ok(())) => response(200, json!({"ok": true})),
                Ok(Err(error)) => response(409, json!({"error": error})),
                Err(_) => auth::internal_error(),
            }
        }
        _ => response(404, json!({"error":"Unknown control operation."})),
    }
}
