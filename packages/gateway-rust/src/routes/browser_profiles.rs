//! Authenticated HTTP routes for per-user browser profiles (`GET`/`POST /api/browser-profiles`).
//! Mirrors `packages/gateway/src/routes/browser-profiles.ts`.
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
    pub novnc_port: u16,
}

#[derive(Clone, Debug)]
pub struct StartProfileBrowserRequest {
    pub profile_key: String,
    pub viewer_token: String,
    pub setup: &'static str,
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

struct ViewerRecord {
    owner: String,
    token: String,
    container_name: String,
}

struct ActiveSetupSession {
    id: String,
    port: u16,
    container_name: String,
    lease: Arc<ProfileLease>,
    timeout_handle: tokio::task::AbortHandle,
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
    viewers: Mutex<HashMap<u16, ViewerRecord>>,
    sessions: Arc<Mutex<HashMap<String, ActiveSetupSession>>>,
    opening: Mutex<HashSet<String>>,
}

impl BrowserProfileState {
    pub fn new(profiles: BrowserProfiles, launcher: Arc<dyn ProfileBrowserLauncher>) -> Self {
        Self {
            profiles,
            launcher,
            viewers: Mutex::new(HashMap::new()),
            sessions: Arc::new(Mutex::new(HashMap::new())),
            opening: Mutex::new(HashSet::new()),
        }
    }

    // Check owner and credential from the same setup, even across port reuse.
    pub(crate) fn viewer_credentials(&self, port: u16) -> Option<(String, String)> {
        self.viewers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&port)
            .map(|v| (v.owner.clone(), v.token.clone()))
    }

    pub fn private_browser_owner(&self, port: u16) -> Option<String> {
        self.viewers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&port)
            .map(|v| v.owner.clone())
    }

    pub fn private_viewer_token(&self, port: u16) -> Option<String> {
        self.viewers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&port)
            .map(|v| v.token.clone())
    }

    pub fn private_browser_containers(&self) -> Vec<String> {
        self.viewers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .map(|v| v.container_name.clone())
            .collect()
    }

    async fn close_session(&self, owner: &str, expected_id: Option<&str>) -> Result<(), String> {
        let removed = {
            let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            match sessions.get(owner) {
                Some(s) if expected_id.is_none_or(|id| s.id == id) => sessions.remove(owner),
                _ => None,
            }
        };
        let Some(session) = removed else {
            return Ok(());
        };
        // Keep session, viewer and lease until stop succeeds, so a failed stop
        // leaves the profile busy and closable again. The spawn keeps cleanup
        // running even if the client disconnects.
        let launcher = self.launcher.clone();
        let sessions = self.sessions.clone();
        let owner_owned = owner.to_owned();
        let port = session.port;
        let result = tokio::spawn(async move {
            let result = launcher.stop(session.container_name.clone()).await;
            match &result {
                Ok(()) => {
                    // Expiry runs inside the timer itself. Aborting it would cancel cleanup.
                    if Some(session.timeout_handle.id()) != tokio::task::try_id() {
                        session.timeout_handle.abort();
                    }
                    session.lease.release();
                }
                Err(_) => {
                    let mut sessions = sessions.lock().unwrap_or_else(|e| e.into_inner());
                    sessions.entry(owner_owned).or_insert_with(|| session);
                }
            }
            result
        })
        .await
        .map_err(|error| error.to_string())?;
        if result.is_ok() {
            let mut viewers = self.viewers.lock().unwrap_or_else(|e| e.into_inner());
            if viewers.get(&port).is_some_and(|v| v.owner == owner) {
                viewers.remove(&port);
            }
        }
        result
    }

    pub async fn shutdown(&self) {
        let owners: Vec<String> = self
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .keys()
            .cloned()
            .collect();
        for owner in owners {
            let _ = self.close_session(&owner, None).await;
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
    let mut resp = (
        StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
        Json(body),
    )
        .into_response();
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

fn build_response(state: &BrowserProfileState, owner: &str) -> Result<Value, ProfileError> {
    let saved = state.profiles.read(owner)?;
    let profiles: Vec<Value> = saved
        .profiles
        .into_iter()
        .map(|p| {
            let mut item = json!({ "id": p.id, "name": p.name });
            if let Some(busy) = state.profiles.busy(owner, &p.id) {
                item["busy"] = serde_json::to_value(busy).unwrap_or(Value::Null);
            }
            item
        })
        .collect();
    let setup = state
        .sessions
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(owner)
        .map(|s| {
            json!({
                "id": s.id,
                "source": format!("/noVNC/vnc_lite.html?path=api/live-view/{}/websockify", s.port),
            })
        });
    Ok(json!({
        "profiles": profiles,
        "agents": saved.agents,
        "teams": saved.teams,
        "setup": setup,
    }))
}

enum ParsedAction {
    Change(ProfileChange),
    Open { id: String, store: bool },
    Close { id: String },
}

fn valid_uuid(value: &Value) -> Option<String> {
    value
        .as_str()
        .filter(|s| Uuid::parse_str(s).is_ok())
        .map(str::to_owned)
}

fn valid_name(value: &Value) -> Option<String> {
    let trimmed = value.as_str()?.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 64 {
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
        Err(e) => return *e,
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
            {
                let mut opening = routes
                    .state
                    .opening
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                let has_session = routes
                    .state
                    .sessions
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .contains_key(&owner);
                if opening.contains(&owner) || has_session {
                    return no_store_json(409, json!({ "error": "Finish the open setup first." }));
                }
                opening.insert(owner.clone());
            }
            let _reservation = Opening {
                owners: &routes.state.opening,
                owner: &owner,
            };
            let lease = match routes
                .state
                .profiles
                .acquire(&owner, ProfileUse::Private, Some(&id))
            {
                Ok(Some(lease)) => Arc::new(lease),
                Ok(None) => {
                    return no_store_json(409, json!({ "error": "Profile not found." }));
                }
                Err(ProfileError::Conflict(msg)) => {
                    return no_store_json(409, json!({ "error": msg }));
                }
                Err(ProfileError::Io(_)) => {
                    return no_store_json(
                        503,
                        json!({ "error": "Browser unavailable. Check the gateway container runtime and try again." }),
                    );
                }
            };
            let mut token_bytes = [0u8; 32];
            if getrandom::fill(&mut token_bytes).is_err() {
                lease.release();
                return no_store_json(
                    503,
                    json!({ "error": "Browser unavailable. Check the gateway container runtime and try again." }),
                );
            }
            let viewer_token = hex::encode(token_bytes);
            let started = routes
                .state
                .launcher
                .start(StartProfileBrowserRequest {
                    profile_key: lease.key.clone(),
                    viewer_token: viewer_token.clone(),
                    setup: if store { "store" } else { "settings" },
                })
                .await;
            let started = match started {
                Ok(s) => s,
                Err(_) => {
                    lease.release();
                    return no_store_json(
                        503,
                        json!({ "error": "Browser unavailable. Check the gateway container runtime and try again." }),
                    );
                }
            };
            let timeout_state = routes.state.clone();
            let timeout_owner = owner.clone();
            let timeout_id = id.clone();
            let timeout_handle = tokio::spawn(async move {
                tokio::time::sleep(SETUP_TIMEOUT).await;
                let _ = timeout_state
                    .close_session(&timeout_owner, Some(&timeout_id))
                    .await;
            })
            .abort_handle();
            routes
                .state
                .viewers
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(
                    started.novnc_port,
                    ViewerRecord {
                        owner: owner.clone(),
                        token: viewer_token,
                        container_name: started.container_name.clone(),
                    },
                );
            routes
                .state
                .sessions
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(
                    owner.clone(),
                    ActiveSetupSession {
                        id,
                        port: started.novnc_port,
                        container_name: started.container_name,
                        lease,
                        timeout_handle,
                    },
                );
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
        let lease = Arc::new(
            profiles
                .acquire("alice", ProfileUse::Private, Some(&id))
                .unwrap()
                .unwrap(),
        );
        let launcher = Arc::new(Launcher::default());
        let state = Arc::new(BrowserProfileState::new(profiles, launcher.clone()));
        let expiry = state.clone();
        let (tx, rx) = tokio::sync::oneshot::channel();
        let timer = tokio::spawn(async move {
            rx.await.unwrap();
            expiry.close_session("alice", None).await.unwrap();
        });
        state.viewers.lock().unwrap().insert(
            6080,
            ViewerRecord {
                owner: "alice".into(),
                token: "test".into(),
                container_name: "private".into(),
            },
        );
        state.sessions.lock().unwrap().insert(
            "alice".into(),
            ActiveSetupSession {
                id: id.clone(),
                port: 6080,
                container_name: "private".into(),
                lease,
                timeout_handle: timer.abort_handle(),
            },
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
        let lease = Arc::new(
            profiles
                .acquire("alice", ProfileUse::Private, Some(&id))
                .unwrap()
                .unwrap(),
        );
        let launcher = Arc::new(FlakyStop {
            calls: std::sync::atomic::AtomicUsize::new(0),
        });
        let state = Arc::new(BrowserProfileState::new(profiles, launcher.clone()));
        state.viewers.lock().unwrap().insert(
            6081,
            ViewerRecord {
                owner: "alice".into(),
                token: "test".into(),
                container_name: "private".into(),
            },
        );
        let timer = tokio::spawn(async {});
        state.sessions.lock().unwrap().insert(
            "alice".into(),
            ActiveSetupSession {
                id: id.clone(),
                port: 6081,
                container_name: "private".into(),
                lease,
                timeout_handle: timer.abort_handle(),
            },
        );
        assert!(state.close_session("alice", None).await.is_err());
        assert_eq!(state.private_viewer_token(6081).as_deref(), Some("test"));
        assert!(state.profiles.busy("alice", &id).is_some());
        state.close_session("alice", None).await.unwrap();
        assert_eq!(launcher.calls.load(Ordering::SeqCst), 2);
        assert!(state.private_viewer_token(6081).is_none());
        assert!(state.profiles.busy("alice", &id).is_none());
        std::fs::remove_dir_all(root).unwrap();
    }
}
