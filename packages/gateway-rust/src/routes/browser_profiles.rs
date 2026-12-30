//! Authenticated HTTP routes for per-user browser profiles (`GET`/`POST /api/browser-profiles`).
//! Mirrors `packages/gateway/src/routes/browser-profiles.ts`.
pub(crate) mod login;
use super::auth::{self, AuthState};
use crate::services::browser_profiles::{
    BrowserProfiles, ProfileChange, ProfileError, ProfileLease, ProfileTarget, ProfileUse,
};
use axum::{
    Json, Router,
    body::Body,
    extract::State,
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use futures_util::future::BoxFuture;
use login::MicrosoftPage;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
    time::Duration,
};
use uuid::Uuid;

const SETUP_TIMEOUT: Duration = Duration::from_secs(30 * 60);

#[derive(Clone, Debug)]
pub struct StartedProfileBrowser {
    pub container_name: String,
    /// The Docker launcher pins teardown to the immutable launch ID.
    pub stop_id: String,
    pub novnc_port: u16,
}

pub struct StartProfileBrowserRequest {
    pub profile_key: String,
    pub viewer_token: String,
    pub setup: &'static str,
    pub(crate) sign_in: Option<MicrosoftPage>,
    pub(crate) ephemeral: bool,
}

pub trait ProfileBrowserLauncher: Send + Sync {
    fn start(
        &self,
        req: StartProfileBrowserRequest,
    ) -> BoxFuture<'static, Result<StartedProfileBrowser, String>>;
    fn stop(&self, container_name: String) -> BoxFuture<'static, Result<(), String>>;
}

/// Default launcher: honors `JAIT_BROWSER_PROFILE_SETUP_CMD` / `JAIT_BROWSER_PROFILE_STOP_CMD`
/// for deterministic integration testing and otherwise fails closed with 503 when no
/// browser container runtime is configured.
pub struct EnvOrUnavailableProfileLauncher;

impl ProfileBrowserLauncher for EnvOrUnavailableProfileLauncher {
    fn start(
        &self,
        req: StartProfileBrowserRequest,
    ) -> BoxFuture<'static, Result<StartedProfileBrowser, String>> {
        Box::pin(async move {
            let cmd = std::env::var("JAIT_BROWSER_PROFILE_SETUP_CMD")
                .ok()
                .filter(|v| !v.trim().is_empty())
                .ok_or_else(|| "Browser container runtime unavailable".to_owned())?;
            let output = tokio::time::timeout(
                Duration::from_secs(15),
                tokio::process::Command::new("sh")
                    .kill_on_drop(true)
                    .arg("-c")
                    .arg(&cmd)
                    .env("JAIT_PROFILE_KEY", &req.profile_key)
                    .env("JAIT_PROFILE_SETUP", req.setup)
                    .env(
                        "JAIT_PROFILE_EPHEMERAL",
                        if req.ephemeral { "1" } else { "0" },
                    )
                    .env(
                        "JAIT_SIGN_IN_URL",
                        req.sign_in.as_ref().map_or("", |s| &s.url),
                    )
                    .env("JAIT_VIEWER_TOKEN", &req.viewer_token)
                    .output(),
            )
            .await
            .map_err(|_| "Browser setup start timed out".to_owned())?
            .map_err(|e| e.to_string())?;
            if !output.status.success() {
                return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
            }
            let parsed: Value = serde_json::from_slice(&output.stdout)
                .map_err(|_| "Invalid browser setup launcher response".to_owned())?;
            let container_name = parsed["containerName"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "Missing containerName".to_owned())?
                .to_owned();
            let novnc_port = parsed["novncPort"]
                .as_u64()
                .and_then(|p| u16::try_from(p).ok())
                .filter(|p| *p > 0)
                .ok_or_else(|| "Missing novncPort".to_owned())?;
            Ok(StartedProfileBrowser {
                stop_id: container_name.clone(),
                container_name,
                novnc_port,
            })
        })
    }

    fn stop(&self, container_name: String) -> BoxFuture<'static, Result<(), String>> {
        Box::pin(async move {
            let Ok(cmd) = std::env::var("JAIT_BROWSER_PROFILE_STOP_CMD") else {
                return Ok(());
            };
            if cmd.trim().is_empty() {
                return Ok(());
            }
            let output = tokio::time::timeout(
                Duration::from_secs(15),
                tokio::process::Command::new("sh")
                    .kill_on_drop(true)
                    .arg("-c")
                    .arg(&cmd)
                    .env("JAIT_PROFILE_CONTAINER", &container_name)
                    .output(),
            )
            .await
            .map_err(|_| "Browser setup stop timed out".to_owned())?
            .map_err(|e| e.to_string())?;
            if !output.status.success() {
                return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
            }
            Ok(())
        })
    }
}

struct ActiveSetupSession {
    id: String,
    port: u16,
    token: String,
    container_name: String,
    stop_id: String,
    lease: Option<ProfileLease>,
    login: bool,
    timeout_handle: tokio::task::AbortHandle,
    closing: tokio::sync::Mutex<()>,
}

// Hold the reservation until the session is published, even across launcher awaits.
struct Opening<'a> {
    owners: &'a Mutex<HashSet<String>>,
    owner: &'a str,
}

impl Drop for Opening<'_> {
    fn drop(&mut self) {
        self.owners
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(self.owner);
    }
}

pub struct BrowserProfileState {
    pub profiles: BrowserProfiles,
    launcher: Arc<dyn ProfileBrowserLauncher>,
    sessions: Mutex<HashMap<String, Arc<ActiveSetupSession>>>,
    closed: tokio::sync::RwLock<bool>,
    opening: Mutex<HashSet<String>>,
}

impl BrowserProfileState {
    pub fn new(profiles: BrowserProfiles, launcher: Arc<dyn ProfileBrowserLauncher>) -> Self {
        Self {
            profiles,
            launcher,
            sessions: Mutex::new(HashMap::new()),
            closed: tokio::sync::RwLock::new(false),
            opening: Mutex::new(HashSet::new()),
        }
    }

    // The viewer and its owning session share a single publication/removal point.
    pub(crate) fn viewer_credentials(&self, port: u16) -> Option<(String, String)> {
        self.sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .find(|(_, s)| s.port == port)
            .map(|(owner, s)| (owner.clone(), s.token.clone()))
    }

    pub fn private_browser_owner(&self, port: u16) -> Option<String> {
        self.viewer_credentials(port).map(|(owner, _)| owner)
    }

    pub fn private_viewer_token(&self, port: u16) -> Option<String> {
        self.viewer_credentials(port).map(|(_, token)| token)
    }

    pub fn private_browser_containers(&self) -> Vec<String> {
        self.sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .map(|s| s.container_name.clone())
            .collect()
    }

    async fn open_session(
        self: &Arc<Self>,
        owner: String,
        id: String,
        store: bool,
    ) -> Result<(), ProfileError> {
        // Once admitted, launch must finish even if the request goes away. Keep
        // the owner and lease until either publication or compensating teardown.
        let (send, receive) = tokio::sync::oneshot::channel();
        let state = self.clone();
        tokio::spawn(async move {
            let closed = state.closed.read().await;
            if *closed || send.is_closed() {
                return;
            }
            match state.start_session(&owner, id, store, None).await {
                Err(error) => {
                    let _ = send.send(Err(error));
                }
                Ok(session) => {
                    if send.send(Ok(())).is_err() {
                        let _ = state.close_active(owner, session).await;
                    }
                }
            }
        });
        receive
            .await
            .map_err(|_| ProfileError::Io("Browser launch interrupted".into()))?
    }

    async fn start_session(
        self: &Arc<Self>,
        owner: &str,
        id: String,
        store: bool,
        sign_in: Option<MicrosoftPage>,
    ) -> Result<Arc<ActiveSetupSession>, ProfileError> {
        {
            let mut opening = self.opening.lock().unwrap_or_else(|e| e.into_inner());
            if self
                .sessions
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .contains_key(owner)
                || !opening.insert(owner.to_owned())
            {
                return Err(ProfileError::Conflict(
                    "Finish the open setup first.".into(),
                ));
            }
        }
        let _reservation = Opening {
            owners: &self.opening,
            owner,
        };
        let login = sign_in.is_some();
        let lease = if login {
            self.profiles.acquire(owner, ProfileUse::Teams, None)?
        } else {
            Some(
                self.profiles
                    .acquire(owner, ProfileUse::Private, Some(&id))?
                    .ok_or_else(|| ProfileError::Conflict("Profile not found.".into()))?,
            )
        };
        let profile_key = if let Some(lease) = &lease {
            lease.key.clone()
        } else {
            let mut random = [0u8; 32];
            getrandom::fill(&mut random).map_err(|e| ProfileError::Io(e.to_string()))?;
            hex::encode(random)
        };
        let mut token_bytes = [0u8; 32];
        getrandom::fill(&mut token_bytes).map_err(|e| ProfileError::Io(e.to_string()))?;
        let token = hex::encode(token_bytes);
        let started = self
            .launcher
            .start(StartProfileBrowserRequest {
                profile_key,
                viewer_token: token.clone(),
                setup: sign_in
                    .as_ref()
                    .map_or(if store { "store" } else { "settings" }, |s| s.mode),
                sign_in,
                ephemeral: lease.is_none(),
            })
            .await
            .map_err(ProfileError::Io)?;
        let port = started.novnc_port;
        {
            let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            if !sessions.values().any(|session| session.port == port) {
                let state = Arc::downgrade(self);
                let timeout_owner = owner.to_owned();
                let session = Arc::new_cyclic(|weak: &std::sync::Weak<ActiveSetupSession>| {
                    let timeout_session = weak.clone();
                    let timeout_handle = tokio::spawn(async move {
                        tokio::time::sleep(SETUP_TIMEOUT).await;
                        if let (Some(state), Some(session)) =
                            (state.upgrade(), timeout_session.upgrade())
                        {
                            let _ = state.close_active(timeout_owner, session).await;
                        }
                    })
                    .abort_handle();
                    ActiveSetupSession {
                        id,
                        port,
                        token,
                        container_name: started.container_name,
                        stop_id: started.stop_id,
                        lease,
                        login,
                        timeout_handle,
                        closing: tokio::sync::Mutex::new(()),
                    }
                });
                sessions.insert(owner.to_owned(), session.clone());
                return Ok(session);
            }
        }
        let _ = self.launcher.stop(started.stop_id).await;
        Err(ProfileError::Io(
            "Browser viewer port already in use".into(),
        ))
    }

    async fn close_session(
        self: &Arc<Self>,
        owner: &str,
        expected_id: Option<&str>,
    ) -> Result<(), String> {
        let session = self
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(owner)
            .filter(|s| expected_id.is_none_or(|id| !s.login && s.id == id))
            .cloned();
        if let Some(session) = session {
            self.close_active(owner.to_owned(), session).await?;
        }
        Ok(())
    }

    async fn close_active(
        self: &Arc<Self>,
        owner: String,
        session: Arc<ActiveSetupSession>,
    ) -> Result<(), String> {
        let state = self.clone();
        let caller = tokio::task::try_id();
        tokio::spawn(async move {
            // Keep the reservation, viewer and lease through a failed stop.
            // A late close must never act on the next launch of the same profile.
            let _closing = session.closing.lock().await;
            if !state
                .sessions
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&owner)
                .is_some_and(|active| Arc::ptr_eq(active, &session))
            {
                return Ok(());
            }
            state.launcher.stop(session.stop_id.clone()).await?;
            if Some(session.timeout_handle.id()) != caller {
                session.timeout_handle.abort();
            }
            let mut sessions = state.sessions.lock().unwrap_or_else(|e| e.into_inner());
            sessions.remove(&owner);
            if let Some(lease) = &session.lease {
                lease.release();
            }
            Ok(())
        })
        .await
        .map_err(|error| error.to_string())?
    }

    pub async fn shutdown(self: &Arc<Self>) {
        // Drain admitted launches before taking the snapshot.
        *self.closed.write().await = true;
        let owners: Vec<String> = self
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .keys()
            .cloned()
            .collect();
        for owner in owners {
            if self.close_session(&owner, None).await.is_err() {
                eprintln!("Private browser shutdown could not confirm stop");
            }
        }
    }
}

#[derive(Clone)]
pub struct BrowserProfileRoutes {
    pub auth: AuthState,
    pub state: Arc<BrowserProfileState>,
}

impl BrowserProfileRoutes {
    pub fn router(self) -> Router {
        Router::new()
            .route(
                "/api/browser-profiles",
                get(get_profiles).post(post_profiles),
            )
            .with_state(self)
    }
}

fn no_store_json(status: u16, body: Value) -> Response {
    let status = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    no_store((status, Json(body)).into_response())
}

fn no_store(mut resp: Response) -> Response {
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

fn inventory(store: &BrowserProfiles, owner: &str) -> Result<Value, ProfileError> {
    let saved = store.read(owner)?;
    let profiles: Vec<Value> = saved
        .profiles
        .into_iter()
        .map(|p| {
            let mut item = json!({ "id": p.id, "name": p.name });
            if let Some(busy) = store.busy(owner, &p.id) {
                item["busy"] = serde_json::to_value(busy).unwrap_or(Value::Null);
            }
            item
        })
        .collect();
    Ok(json!({"profiles":profiles,"agents":saved.agents,"teams":saved.teams}))
}

fn build_response(state: &BrowserProfileState, owner: &str) -> Result<Value, ProfileError> {
    let mut result = inventory(&state.profiles, owner)?;
    let setup = state
        .sessions
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(owner)
        .filter(|s| !s.login)
        .map(|s| {
            json!({
                "id": s.id,
                "source": format!("/noVNC/vnc_lite.html?path=api/live-view/{}/websockify", s.port),
            })
        });
    result["setup"] = json!(setup);
    Ok(result)
}

pub(crate) fn tool_definition() -> Value {
    json!({"name":"browser.profiles","page":"settings","tier":"standard","category":"browser","source":"builtin",
    "description":"List, create, rename or select saved Chromium profiles for agents and Teams. Changes require individual approval. Private setup is available only in Settings.",
    "parameters":{"type":"object","required":["action"],"additionalProperties":false,"properties":{
        "action":{"type":"string","enum":["list","create","rename","select"]},
        "id":{"type":["string","null"],"description":"Profile ID. Use null to select a fresh browser."},
        "name":{"type":"string"},"target":{"type":"string","enum":["agents","teams"]}
    }}})
}

// Keep private setup launch, stop, and viewer URLs outside the agent interface.
pub(crate) fn tool_change(input: &Value) -> Result<Option<ProfileChange>, &'static str> {
    const INVALID: &str = "Invalid browser profile action or arguments.";
    let count = input.as_object().ok_or(INVALID)?.len();
    if input["action"] == "list" && count == 1 {
        return Ok(None);
    }
    match parse_action(input) {
        Some(ParsedAction::Change(change))
            if count
                == if matches!(change, ProfileChange::Create { .. }) {
                    2
                } else {
                    3
                } =>
        {
            Ok(Some(change))
        }
        _ => Err(INVALID),
    }
}

pub(crate) fn execute_tool(store: &BrowserProfiles, owner: &str, input: &Value) -> Value {
    let change = match tool_change(input) {
        Ok(value) => value,
        Err(message) => return json!({"ok":false,"message":message}),
    };
    let message = if change.is_some() {
        "Browser profiles updated."
    } else {
        "Browser profiles"
    };
    match change
        .map(|change| store.update(owner, change))
        .transpose()
        .and_then(|_| inventory(store, owner))
    {
        Ok(data) => json!({"ok":true,"message":message,"data":data}),
        Err(ProfileError::Conflict(message)) => json!({"ok":false,"message":message}),
        Err(ProfileError::Io(_)) => json!({"ok":false,"message":"Browser profiles unavailable."}),
    }
}

enum ParsedAction {
    Change(ProfileChange),
    Open { id: String, store: bool },
    Close { id: String },
}

fn valid_uuid(value: &Value) -> Option<String> {
    // TS zod `z.string().uuid()`: hyphenated 8-4-4-4-12 hex form only.
    // `Uuid::parse_str` would also accept the simple (32-hex), braced,
    // and `urn:uuid:` spellings, which zod rejects as invalid requests.
    let text = value.as_str()?;
    let bytes = text.as_bytes();
    if bytes.len() != 36 {
        return None;
    }
    if !bytes.iter().enumerate().all(|(index, byte)| match index {
        8 | 13 | 18 | 23 => *byte == b'-',
        _ => byte.is_ascii_hexdigit(),
    }) {
        return None;
    }
    Some(text.to_owned())
}

fn valid_name(value: &Value) -> Option<String> {
    // TS zod `z.string().trim().min(1).max(64)`: JS trim (BOM stripped,
    // NEL kept) and a UTF-16-unit length bound.
    let trimmed = crate::text::js_trim(value.as_str()?);
    if trimmed.is_empty() || trimmed.encode_utf16().count() > 64 {
        return None;
    }
    Some(trimmed.to_owned())
}

fn parse_action(body: &Value) -> Option<ParsedAction> {
    let obj = body.as_object()?;
    match obj.get("action")?.as_str()? {
        "create" => Some(ParsedAction::Change(ProfileChange::Create {
            name: valid_name(obj.get("name")?)?,
        })),
        "rename" => Some(ParsedAction::Change(ProfileChange::Rename {
            id: valid_uuid(obj.get("id")?)?,
            name: valid_name(obj.get("name")?)?,
        })),
        "select" => {
            let target = match obj.get("target")?.as_str()? {
                "agents" => ProfileTarget::Agents,
                "teams" => ProfileTarget::Teams,
                _ => return None,
            };
            let id = match obj.get("id")? {
                Value::Null => None,
                other => Some(valid_uuid(other)?),
            };
            Some(ParsedAction::Change(ProfileChange::Select { target, id }))
        }
        "open" => {
            let id = valid_uuid(obj.get("id")?)?;
            let store = match obj.get("store") {
                None => false,
                Some(Value::Bool(b)) => *b,
                _ => return None,
            };
            Some(ParsedAction::Open { id, store })
        }
        "close" => Some(ParsedAction::Close {
            id: valid_uuid(obj.get("id")?)?,
        }),
        _ => None,
    }
}

async fn get_profiles(State(routes): State<BrowserProfileRoutes>, headers: HeaderMap) -> Response {
    let user = match auth::require_user(&routes.auth, &headers).await {
        Ok(u) => u,
        Err(e) => return no_store(*e),
    };
    match build_response(&routes.state, &user.id) {
        Ok(payload) => no_store_json(200, payload),
        Err(ProfileError::Conflict(msg)) => no_store_json(409, json!({ "error": msg })),
        Err(ProfileError::Io(_)) => no_store_json(
            503,
            json!({ "error": "Browser unavailable. Check the gateway container runtime and try again." }),
        ),
    }
}

async fn post_profiles(
    State(routes): State<BrowserProfileRoutes>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let user = match auth::require_user(&routes.auth, &headers).await {
        Ok(u) => u,
        Err(e) => return *e,
    };
    let raw = match axum::body::to_bytes(body, 64 * 1024).await {
        Ok(b) => b,
        Err(_) => {
            return no_store_json(400, json!({ "error": "Invalid browser profile request." }));
        }
    };
    let Ok(val) = serde_json::from_slice::<Value>(&raw) else {
        return no_store_json(400, json!({ "error": "Invalid browser profile request." }));
    };
    let Some(action) = parse_action(&val) else {
        return no_store_json(400, json!({ "error": "Invalid browser profile request." }));
    };
    let owner = user.id;
    match action {
        ParsedAction::Change(change) => {
            if let Err(err) = routes.state.profiles.update(&owner, change) {
                return match err {
                    ProfileError::Conflict(msg) => no_store_json(409, json!({ "error": msg })),
                    ProfileError::Io(_) => no_store_json(
                        503,
                        json!({ "error": "Browser unavailable. Check the gateway container runtime and try again." }),
                    ),
                };
            }
        }
        ParsedAction::Close { id } => {
            if routes.state.close_session(&owner, Some(&id)).await.is_err() {
                return no_store_json(
                    503,
                    json!({ "error": "Browser unavailable. Check the gateway container runtime and try again." }),
                );
            }
        }
        ParsedAction::Open { id, store } => {
            if let Err(error) = routes.state.open_session(owner.clone(), id, store).await {
                return match error {
                    ProfileError::Conflict(msg) => no_store_json(409, json!({ "error": msg })),
                    ProfileError::Io(_) => no_store_json(
                        503,
                        json!({ "error": "Browser unavailable. Check the gateway container runtime and try again." }),
                    ),
                };
            }
        }
    }
    match build_response(&routes.state, &owner) {
        Ok(payload) => no_store_json(200, payload),
        Err(ProfileError::Conflict(msg)) => no_store_json(409, json!({ "error": msg })),
        Err(ProfileError::Io(_)) => no_store_json(
            503,
            json!({ "error": "Browser unavailable. Check the gateway container runtime and try again." }),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[derive(Default)]
    struct Launcher(AtomicBool);

    impl ProfileBrowserLauncher for Launcher {
        fn start(
            &self,
            _: StartProfileBrowserRequest,
        ) -> BoxFuture<'static, Result<StartedProfileBrowser, String>> {
            unreachable!()
        }
        fn stop(&self, name: String) -> BoxFuture<'static, Result<(), String>> {
            assert_eq!(name, "private");
            assert!(!self.0.swap(true, Ordering::SeqCst));
            Box::pin(async {
                tokio::task::yield_now().await;
                Ok(())
            })
        }
    }

    #[tokio::test]
    async fn expiry_revokes_viewer_and_finishes_asynchronous_stop() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/disposable/profile-expiry")
            .join(Uuid::new_v4().to_string());
        let profiles = BrowserProfiles::new(&root);
        profiles
            .update(
                "alice",
                ProfileChange::Create {
                    name: "Private".into(),
                },
            )
            .unwrap();
        let id = profiles.read("alice").unwrap().profiles[0].id.clone();
        let lease = profiles
            .acquire("alice", ProfileUse::Private, Some(&id))
            .unwrap();
        assert!(lease.is_some());
        let launcher = Arc::new(Launcher::default());
        let state = Arc::new(BrowserProfileState::new(profiles, launcher.clone()));
        let expiry = state.clone();
        let (tx, rx) = tokio::sync::oneshot::channel();
        let timer = tokio::spawn(async move {
            rx.await.unwrap();
            expiry.close_session("alice", None).await.unwrap();
        });
        state.sessions.lock().unwrap().insert(
            "alice".into(),
            Arc::new(ActiveSetupSession {
                id: id.clone(),
                port: 6080,
                token: "test".into(),
                container_name: "private".into(),
                stop_id: "private".into(),
                login: false,
                lease,
                timeout_handle: timer.abort_handle(),
                closing: tokio::sync::Mutex::new(()),
            }),
        );
        tx.send(()).unwrap();
        timer.await.unwrap();
        assert!(launcher.0.load(Ordering::SeqCst));
        assert!(state.private_viewer_token(6080).is_none());
        assert!(state.profiles.busy("alice", &id).is_none());
        std::fs::remove_dir_all(root).unwrap();
    }

    struct FlakyStop {
        calls: std::sync::atomic::AtomicUsize,
    }

    impl ProfileBrowserLauncher for FlakyStop {
        fn start(
            &self,
            _: StartProfileBrowserRequest,
        ) -> BoxFuture<'static, Result<StartedProfileBrowser, String>> {
            unreachable!()
        }
        fn stop(&self, _name: String) -> BoxFuture<'static, Result<(), String>> {
            let call = self.calls.fetch_add(1, Ordering::SeqCst);
            Box::pin(async move {
                if call == 0 {
                    Err("stop failed".into())
                } else {
                    Ok(())
                }
            })
        }
    }

    #[tokio::test]
    async fn failed_stop_keeps_session_viewer_and_lease_until_retry_succeeds() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/disposable/profile-failed-stop")
            .join(Uuid::new_v4().to_string());
        let profiles = BrowserProfiles::new(&root);
        profiles
            .update(
                "alice",
                ProfileChange::Create {
                    name: "Private".into(),
                },
            )
            .unwrap();
        let id = profiles.read("alice").unwrap().profiles[0].id.clone();
        profiles
            .update(
                "alice",
                ProfileChange::Select {
                    target: ProfileTarget::Agents,
                    id: Some(id.clone()),
                },
            )
            .unwrap();
        let chat_profiles = profiles.clone();
        let lease = profiles
            .acquire("alice", ProfileUse::Private, Some(&id))
            .unwrap();
        assert!(lease.is_some());
        let launcher = Arc::new(FlakyStop {
            calls: std::sync::atomic::AtomicUsize::new(0),
        });
        let state = Arc::new(BrowserProfileState::new(profiles, launcher.clone()));
        let timer = tokio::spawn(async {});
        state.sessions.lock().unwrap().insert(
            "alice".into(),
            Arc::new(ActiveSetupSession {
                id: id.clone(),
                port: 6081,
                token: "test".into(),
                container_name: "private".into(),
                stop_id: "private".into(),
                login: false,
                lease,
                timeout_handle: timer.abort_handle(),
                closing: tokio::sync::Mutex::new(()),
            }),
        );
        let original = state.sessions.lock().unwrap().get("alice").unwrap().clone();
        assert!(state.close_session("alice", None).await.is_err());
        assert_eq!(state.private_viewer_token(6081).as_deref(), Some("test"));
        assert!(state.profiles.busy("alice", &id).is_some());
        assert!(matches!(
            chat_profiles.acquire("alice", ProfileUse::Agents, None),
            Err(ProfileError::Conflict(_))
        ));
        state.close_session("alice", None).await.unwrap();
        assert_eq!(launcher.calls.load(Ordering::SeqCst), 2);
        assert!(state.private_viewer_token(6081).is_none());
        assert!(state.profiles.busy("alice", &id).is_none());
        let agent_lease = chat_profiles
            .acquire("alice", ProfileUse::Agents, None)
            .unwrap()
            .unwrap();
        state.close_active("alice".into(), original).await.unwrap();
        assert_eq!(launcher.calls.load(Ordering::SeqCst), 2);
        assert_eq!(state.profiles.busy("alice", &id), Some(ProfileUse::Agents));
        drop(agent_lease);
        assert!(state.profiles.busy("alice", &id).is_none());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn valid_name_uses_js_trim_and_utf16_bound_like_ts_zod() {
        // JS trim strips a BOM edge but keeps NEL; zod max(64) counts UTF-16 units.
        assert_eq!(
            valid_name(&json!("\u{feff}Work\u{feff}")).as_deref(),
            Some("Work")
        );
        assert_eq!(valid_name(&json!("\u{85}")).as_deref(), Some("\u{85}"));
        assert_eq!(valid_name(&json!("   ")), None);
        assert_eq!(
            valid_name(&json!("\u{1F600}".repeat(32))).map(|n| n.chars().count()),
            Some(32)
        );
        assert_eq!(valid_name(&json!("\u{1F600}".repeat(33))), None);
        assert_eq!(valid_name(&json!("a".repeat(65))), None);
    }

    #[test]
    fn valid_uuid_requires_zod_hyphenated_form() {
        let hyphenated = "550e8400-e29b-41d4-a716-446655440000";
        assert_eq!(valid_uuid(&json!(hyphenated)).as_deref(), Some(hyphenated));
        assert!(valid_uuid(&json!("550E8400-E29B-41D4-A716-446655440000")).is_some());
        // Forms `Uuid::parse_str` accepts but zod `uuid()` rejects.
        assert_eq!(valid_uuid(&json!("550e8400e29b41d4a716446655440000")), None);
        assert_eq!(
            valid_uuid(&json!("{550e8400-e29b-41d4-a716-446655440000}")),
            None
        );
        assert_eq!(
            valid_uuid(&json!("urn:uuid:550e8400-e29b-41d4-a716-446655440000")),
            None
        );
        assert_eq!(
            valid_uuid(&json!("550e8400-e29b-41d4-a716-44665544000g")),
            None
        );
        assert_eq!(
            valid_uuid(&json!("550e8400-e29b-41d4-a716-44665544000")),
            None
        );
        assert_eq!(valid_uuid(&json!(42)), None);
    }
}
