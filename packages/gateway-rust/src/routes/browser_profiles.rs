//! Native `/api/browser-profiles` routes (mirrors `routes/browser-profiles.ts`).
//! Private setup containers stay outside the surface registry and chat tools.

use super::{
    auth::{self, AuthState},
    preview_proxy::PreviewPortRegistry,
};
use crate::{
    security::profile_browser::{BrowserSetupMode, PROFILE_BROWSER_SCRIPT, profile_browser_args},
    services::browser_profiles::{
        BrowserProfileLease, BrowserProfiles, ProfileAction, ProfileError, parse_profile_action,
    },
};
use axum::{
    Router,
    body::Body,
    extract::State,
    http::{HeaderMap, HeaderValue, Method, header},
    response::Response,
    routing::get,
};
use futures_util::future::BoxFuture;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    net::{Ipv4Addr, SocketAddr, TcpListener},
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{process::Command, sync::Mutex as AsyncMutex, task::JoinHandle};

const SANDBOX_BROWSER_IMAGE: &str = "jait/sandbox-browser:recovery-v3";
const BROWSER_SANDBOX_NAME_PREFIX: &str = "jait-browser-sb-";
const PRIVATE_SETUP_TTL: Duration = Duration::from_secs(30 * 60);

#[derive(Clone, Debug)]
pub struct ProfileBrowserLaunch {
    pub profile_key: String,
    pub viewer_token: String,
    pub setup: BrowserSetupMode,
}

#[derive(Clone, Debug)]
pub struct StartedProfileBrowser {
    pub container_name: String,
    pub novnc_port: u16,
}

pub trait ProfileBrowserLauncher: Send + Sync {
    fn start_profile_browser(
        &self,
        request: ProfileBrowserLaunch,
    ) -> BoxFuture<'static, Result<StartedProfileBrowser, String>>;
    fn stop_profile_browser(
        &self,
        container_name: String,
    ) -> BoxFuture<'static, Result<(), String>>;
}

#[derive(Clone, Default)]
pub struct ContainerProfileBrowserLauncher;

impl ContainerProfileBrowserLauncher {
    fn binary() -> String {
        match std::env::var("JAIT_CONTAINER_RUNTIME")
            .ok()
            .map(|v| v.trim().to_ascii_lowercase())
            .as_deref()
        {
            Some("podman") => "podman".into(),
            Some("docker") => "docker".into(),
            _ => "docker".into(),
        }
    }

    fn reserve_local_port() -> Result<u16, String> {
        let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
            .map_err(|e| format!("Failed to reserve local port: {e}"))?;
        listener
            .local_addr()
            .map(|addr| addr.port())
            .map_err(|e| format!("Failed to inspect reserved port: {e}"))
    }

    async fn run_cmd(
        binary: &str,
        args: &[String],
        timeout: Duration,
    ) -> Result<(i32, String), String> {
        let mut cmd = Command::new(binary);
        cmd.args(args)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        let output = tokio::time::timeout(timeout, cmd.output())
            .await
            .map_err(|_| {
                format!(
                    "Container command timed out after {}ms",
                    timeout.as_millis()
                )
            })?
            .map_err(|e| format!("Container runtime failed: {e}"))?;
        let mut combined = String::from_utf8_lossy(&output.stdout).into_owned();
        combined.push_str(&String::from_utf8_lossy(&output.stderr));
        Ok((output.status.code().unwrap_or(-1), combined))
    }

    async fn wait_http_ready(port: u16, timeout: Duration) -> Result<(), String> {
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(2))
            .build()
            .map_err(|e| e.to_string())?;
        let url = format!("http://127.0.0.1:{port}/vnc_lite.html");
        let deadline = tokio::time::Instant::now() + timeout;
        while tokio::time::Instant::now() < deadline {
            if let Ok(resp) = client.get(&url).send().await
                && resp.status().is_success()
            {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        Err(format!("HTTP endpoint {url} did not become ready"))
    }
}

impl ProfileBrowserLauncher for ContainerProfileBrowserLauncher {
    fn start_profile_browser(
        &self,
        request: ProfileBrowserLaunch,
    ) -> BoxFuture<'static, Result<StartedProfileBrowser, String>> {
        Box::pin(async move {
            let profile_args = profile_browser_args(&request.profile_key, Some(request.setup))?;
            let port = Self::reserve_local_port()?;
            let binary = Self::binary();
            let container_name = format!("{BROWSER_SANDBOX_NAME_PREFIX}{}", request.profile_key);
            let created_at = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0)
                .to_string();

            let mut args = vec![
                "run".into(),
                "-d".into(),
                "--rm".into(),
                "--name".into(),
                container_name.clone(),
                "--label".into(),
                "jait.kind=browser-sandbox".into(),
                "--label".into(),
                format!("jait.createdAt={created_at}"),
            ];
            args.extend(profile_args);
            args.extend([
                "-e".into(),
                format!("JAIT_VIEWER_TOKEN={}", request.viewer_token),
                "-p".into(),
                format!("127.0.0.1:{port}:6080"),
                SANDBOX_BROWSER_IMAGE.into(),
                "bash".into(),
                "-c".into(),
                PROFILE_BROWSER_SCRIPT.into(),
            ]);

            let (code, output) = Self::run_cmd(&binary, &args, Duration::from_secs(30)).await?;
            if code != 0 {
                return Err(format!("Failed to start sandbox browser: {output}"));
            }
            if let Err(err) = Self::wait_http_ready(port, Duration::from_secs(15)).await {
                let _ = Self::run_cmd(
                    &binary,
                    &["rm".into(), "-f".into(), container_name],
                    Duration::from_secs(15),
                )
                .await;
                return Err(err);
            }
            Ok(StartedProfileBrowser {
                container_name,
                novnc_port: port,
            })
        })
    }

    fn stop_profile_browser(
        &self,
        container_name: String,
    ) -> BoxFuture<'static, Result<(), String>> {
        Box::pin(async move {
            let binary = Self::binary();
            let (code, output) = Self::run_cmd(
                &binary,
                &["stop".into(), "--time".into(), "8".into(), container_name],
                Duration::from_secs(15),
            )
            .await?;
            if code != 0 && !output.to_ascii_lowercase().contains("no such container") {
                return Err("Could not close the profile browser.".into());
            }
            Ok(())
        })
    }
}

struct PrivateSetupSession {
    id: String,
    owner: String,
    port: u16,
    container_name: String,
    lease: BrowserProfileLease,
    timer: Mutex<Option<JoinHandle<()>>>,
    close_gate: AsyncMutex<bool>,
}

#[derive(Clone)]
pub struct BrowserProfilesState {
    profiles: BrowserProfiles,
    live_ports: PreviewPortRegistry,
    launcher: Arc<dyn ProfileBrowserLauncher>,
    sessions: Arc<Mutex<HashMap<String, Arc<PrivateSetupSession>>>>,
    opening: Arc<Mutex<HashSet<String>>>,
}

impl BrowserProfilesState {
    pub fn new(
        profiles: BrowserProfiles,
        live_ports: PreviewPortRegistry,
        launcher: Arc<dyn ProfileBrowserLauncher>,
    ) -> Self {
        Self {
            profiles,
            live_ports,
            launcher,
            sessions: Arc::new(Mutex::new(HashMap::new())),
            opening: Arc::new(Mutex::new(HashSet::new())),
        }
    }

    pub fn profiles(&self) -> &BrowserProfiles {
        &self.profiles
    }

    pub async fn close_all(&self) {
        let active: Vec<Arc<PrivateSetupSession>> = self
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .cloned()
            .collect();
        for session in active {
            let _ = self.close_session(&session).await;
        }
    }

    async fn close_session(&self, session: &Arc<PrivateSetupSession>) -> Result<(), String> {
        let mut closed = session.close_gate.lock().await;
        if *closed {
            return Ok(());
        }
        self.launcher
            .stop_profile_browser(session.container_name.clone())
            .await?;
        if let Some(handle) = session
            .timer
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            handle.abort();
        }
        self.live_ports.unregister_private_viewer(session.port);
        {
            let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            if sessions
                .get(&session.owner)
                .is_some_and(|current| Arc::ptr_eq(current, session))
            {
                sessions.remove(&session.owner);
            }
        }
        session.lease.release();
        *closed = true;
        Ok(())
    }
}

struct OpeningGuard {
    owner: String,
    opening: Arc<Mutex<HashSet<String>>>,
}

impl Drop for OpeningGuard {
    fn drop(&mut self) {
        self.opening
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.owner);
    }
}

#[derive(Clone)]
pub struct BrowserProfilesRoutes {
    pub auth: AuthState,
    pub state: BrowserProfilesState,
}

impl BrowserProfilesRoutes {
    pub fn router(self) -> Router {
        Router::new()
            .route("/api/browser-profiles", get(handle).post(handle))
            .with_state(self)
    }
}

fn no_store(status: u16, body: Value) -> Response {
    let mut response = auth::response(status, body);
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

fn generate_viewer_token() -> Result<String, String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| format!("Failed to generate viewer token: {e}"))?;
    Ok(hex::encode(bytes))
}

async fn handle(
    State(routes): State<BrowserProfilesRoutes>,
    method: Method,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let user = match auth::require_user(&routes.auth, &headers).await {
        Ok(u) => u,
        Err(e) => return *e,
    };
    let owner = user.id;

    if method == Method::POST {
        let parsed_body = match auth::parse_body(body, &headers).await {
            Ok(v) => v,
            Err(_) => return no_store(400, json!({"error": "Invalid browser profile request."})),
        };
        let Some(change) = parse_profile_action(&parsed_body) else {
            return no_store(400, json!({"error": "Invalid browser profile request."}));
        };
        match change {
            ProfileAction::Open { id, store } => {
                let guard = {
                    let mut opening = routes
                        .state
                        .opening
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    let sessions = routes
                        .state
                        .sessions
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    if opening.contains(&owner) || sessions.contains_key(&owner) {
                        return no_store(409, json!({"error": "Finish the open setup first."}));
                    }
                    opening.insert(owner.clone());
                    OpeningGuard {
                        owner: owner.clone(),
                        opening: routes.state.opening.clone(),
                    }
                };
                let lease = match routes.state.profiles.acquire(
                    &owner,
                    crate::services::browser_profiles::ProfileUse::Private,
                    Some(&id),
                ) {
                    Ok(Some(lease)) => lease,
                    Ok(None) => return no_store(409, json!({"error": "Profile not found."})),
                    Err(ProfileError::Conflict(msg)) => {
                        return no_store(409, json!({"error": msg}));
                    }
                    Err(ProfileError::Io(_)) => {
                        return no_store(
                            503,
                            json!({"error": "Browser unavailable. Check the gateway container runtime and try again."}),
                        );
                    }
                };
                let token = match generate_viewer_token() {
                    Ok(t) => t,
                    Err(_) => {
                        lease.release();
                        return no_store(
                            503,
                            json!({"error": "Browser unavailable. Check the gateway container runtime and try again."}),
                        );
                    }
                };
                let started = match routes
                    .state
                    .launcher
                    .start_profile_browser(ProfileBrowserLaunch {
                        profile_key: lease.key().to_owned(),
                        viewer_token: token.clone(),
                        setup: if store {
                            BrowserSetupMode::Store
                        } else {
                            BrowserSetupMode::Settings
                        },
                    })
                    .await
                {
                    Ok(started) => started,
                    Err(_) => {
                        lease.release();
                        return no_store(
                            503,
                            json!({"error": "Browser unavailable. Check the gateway container runtime and try again."}),
                        );
                    }
                };
                let session = Arc::new(PrivateSetupSession {
                    id,
                    owner: owner.clone(),
                    port: started.novnc_port,
                    container_name: started.container_name.clone(),
                    lease,
                    timer: Mutex::new(None),
                    close_gate: AsyncMutex::new(false),
                });
                routes.state.live_ports.register_private_viewer(
                    &owner,
                    started.novnc_port,
                    token,
                    started.container_name,
                );
                routes
                    .state
                    .sessions
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(owner.clone(), session.clone());
                let state_for_timer = routes.state.clone();
                let session_for_timer = session.clone();
                let handle = tokio::spawn(async move {
                    tokio::time::sleep(PRIVATE_SETUP_TTL).await;
                    let _ = state_for_timer.close_session(&session_for_timer).await;
                });
                *session.timer.lock().unwrap_or_else(|e| e.into_inner()) = Some(handle);
                drop(guard);
            }
            ProfileAction::Close { id } => {
                let maybe_session = routes
                    .state
                    .sessions
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .get(&owner)
                    .filter(|s| s.id == id)
                    .cloned();
                if let Some(session) = maybe_session
                    && routes.state.close_session(&session).await.is_err()
                {
                    return no_store(
                        503,
                        json!({"error": "Browser unavailable. Check the gateway container runtime and try again."}),
                    );
                }
            }
            ProfileAction::Change(change) => match routes.state.profiles.update(&owner, change) {
                Ok(()) => {}
                Err(ProfileError::Conflict(msg)) => return no_store(409, json!({"error": msg})),
                Err(ProfileError::Io(_)) => {
                    return no_store(
                        503,
                        json!({"error": "Browser unavailable. Check the gateway container runtime and try again."}),
                    );
                }
            },
        }
    }

    let settings = match routes.state.profiles.read(&owner) {
        Ok(s) => s,
        Err(_) => {
            return no_store(
                503,
                json!({"error": "Browser unavailable. Check the gateway container runtime and try again."}),
            );
        }
    };
    let profiles: Vec<Value> = settings
        .profiles
        .into_iter()
        .map(|p| {
            let busy = routes.state.profiles.busy(&owner, &p.id);
            let mut obj = json!({
                "id": p.id,
                "name": p.name,
            });
            if let Some(use_kind) = busy {
                obj["busy"] = serde_json::to_value(use_kind).unwrap_or(Value::Null);
            }
            obj
        })
        .collect();
    let setup = routes
        .state
        .sessions
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&owner)
        .map(|session| {
            json!({
                "id": session.id,
                "source": format!("/noVNC/vnc_lite.html?path=api/live-view/{}/websockify", session.port),
            })
        });
    no_store(
        200,
        json!({
            "profiles": profiles,
            "agents": settings.agents,
            "teams": settings.teams,
            "setup": setup,
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        routes::auth::AuthState,
        security::http_auth::{AuthUser, sign_auth_token},
        services::browser_profiles::ProfileUse,
    };
    use axum::http::Request;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use tower::ServiceExt;

    struct TestDir(PathBuf);
    impl TestDir {
        fn new() -> Self {
            let dir = std::env::temp_dir()
                .join(format!("jait-browser-profiles-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
        fn path(&self) -> &std::path::Path {
            &self.0
        }
    }
    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    struct MockLauncher {
        fail_next: AtomicBool,
        starts: AtomicUsize,
        stops: AtomicUsize,
        last_launch: Mutex<Option<ProfileBrowserLaunch>>,
    }

    impl MockLauncher {
        fn new() -> Self {
            Self {
                fail_next: AtomicBool::new(false),
                starts: AtomicUsize::new(0),
                stops: AtomicUsize::new(0),
                last_launch: Mutex::new(None),
            }
        }
    }

    impl ProfileBrowserLauncher for MockLauncher {
        fn start_profile_browser(
            &self,
            request: ProfileBrowserLaunch,
        ) -> BoxFuture<'static, Result<StartedProfileBrowser, String>> {
            let should_fail = self.fail_next.swap(false, Ordering::AcqRel);
            *self.last_launch.lock().unwrap() = Some(request);
            self.starts.fetch_add(1, Ordering::AcqRel);
            Box::pin(async move {
                if should_fail {
                    Err("runtime unavailable".into())
                } else {
                    Ok(StartedProfileBrowser {
                        container_name: "test".into(),
                        novnc_port: 45120,
                    })
                }
            })
        }

        fn stop_profile_browser(
            &self,
            _container_name: String,
        ) -> BoxFuture<'static, Result<(), String>> {
            self.stops.fetch_add(1, Ordering::AcqRel);
            Box::pin(async { Ok(()) })
        }
    }

    async fn setup_fixture() -> (
        Router,
        BrowserProfilesState,
        PreviewPortRegistry,
        Arc<MockLauncher>,
        String,
        String,
        TestDir,
    ) {
        let dir = TestDir::new();
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        crate::db::migrations::migrate_database(&conn).unwrap();
        conn.execute(
            "INSERT INTO users(id, username, password_hash, role, created_at) VALUES(?1, ?1, 'x', 'admin', '2026-01-01T00:00:00Z')",
            ["alice"],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO users(id, username, password_hash, role, created_at) VALUES(?1, ?1, 'x', 'user', '2026-01-01T00:00:00Z')",
            ["bob"],
        )
        .unwrap();
        let secret = "browser-profile-test-secret".to_owned();
        let auth = AuthState::new(conn, secret.clone()).unwrap();
        let live_ports = PreviewPortRegistry::default();
        let launcher = Arc::new(MockLauncher::new());
        let state = BrowserProfilesState::new(
            BrowserProfiles::new(dir.path()),
            live_ports.clone(),
            launcher.clone(),
        );
        let router = BrowserProfilesRoutes {
            auth,
            state: state.clone(),
        }
        .router();
        let alice = sign_auth_token(
            &AuthUser {
                id: "alice".into(),
                username: "alice".into(),
            },
            &secret,
        )
        .unwrap();
        let bob = sign_auth_token(
            &AuthUser {
                id: "bob".into(),
                username: "bob".into(),
            },
            &secret,
        )
        .unwrap();
        (router, state, live_ports, launcher, alice, bob, dir)
    }

    async fn call(router: &Router, token: Option<&str>, payload: Option<Value>) -> (u16, Value) {
        let mut builder = Request::builder().uri("/api/browser-profiles");
        if let Some(t) = token {
            builder = builder.header("authorization", format!("Bearer {t}"));
        }
        let req = match payload {
            Some(v) => builder
                .method("POST")
                .header("content-type", "application/json")
                .body(Body::from(v.to_string()))
                .unwrap(),
            None => builder.method("GET").body(Body::empty()).unwrap(),
        };
        let resp = router.clone().oneshot(req).await.unwrap();
        let status = resp.status().as_u16();
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let json: Value = serde_json::from_slice(&bytes).unwrap();
        (status, json)
    }

    #[tokio::test]
    async fn scopes_profiles_and_excludes_sessions_during_private_setup() {
        let (router, state, live_ports, launcher, alice, bob, dir) = setup_fixture().await;
        assert_eq!(call(&router, None, None).await.0, 401);

        let (status, created) = call(
            &router,
            Some(&alice),
            Some(json!({"action": "create", "name": "Work"})),
        )
        .await;
        assert_eq!(status, 200);
        let id = created["profiles"][0]["id"].as_str().unwrap().to_owned();

        let (_, bob_list) = call(&router, Some(&bob), None).await;
        assert_eq!(bob_list["profiles"], json!([]));
        assert_eq!(
            call(
                &router,
                Some(&bob),
                Some(json!({"action": "select", "target": "agents", "id": id}))
            )
            .await
            .0,
            409
        );
        assert_eq!(
            call(
                &router,
                Some(&alice),
                Some(json!({"action": "create", "name": "  "}))
            )
            .await
            .0,
            400
        );

        assert_eq!(
            call(
                &router,
                Some(&alice),
                Some(json!({"action": "select", "target": "teams", "id": id}))
            )
            .await
            .0,
            200
        );
        assert_eq!(
            call(
                &router,
                Some(&alice),
                Some(json!({"action": "rename", "id": id, "name": "Office"}))
            )
            .await
            .0,
            200
        );
        let reloaded = BrowserProfiles::new(dir.path()).read("alice").unwrap();
        assert_eq!(reloaded.profiles[0].name, "Office");
        assert_eq!(reloaded.teams.as_deref(), Some(id.as_str()));
        assert_eq!(reloaded.agents, None);

        let (status, opened) = call(
            &router,
            Some(&alice),
            Some(json!({"action": "open", "id": id, "store": true})),
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(
            live_ports.private_viewer_owner(45120).as_deref(),
            Some("alice")
        );
        let viewer_token = live_ports.private_viewer_token(45120).unwrap();
        assert!(!opened.to_string().contains(&viewer_token));
        assert_eq!(opened["profiles"][0]["busy"], "private");

        // Another user cannot close alice's setup.
        assert_eq!(
            call(
                &router,
                Some(&bob),
                Some(json!({"action": "close", "id": id}))
            )
            .await
            .0,
            200
        );
        assert_eq!(launcher.stops.load(Ordering::Acquire), 0);
        assert!(
            state
                .profiles()
                .acquire("alice", ProfileUse::Teams, None)
                .is_err()
        );

        // Owner closes setup and viewer token is revoked.
        assert_eq!(
            call(
                &router,
                Some(&alice),
                Some(json!({"action": "close", "id": id}))
            )
            .await
            .0,
            200
        );
        assert_eq!(live_ports.private_viewer_owner(45120), None);
        let lease = state
            .profiles()
            .acquire("alice", ProfileUse::Teams, None)
            .unwrap()
            .unwrap();
        assert_eq!(
            lease.key(),
            launcher
                .last_launch
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .profile_key
        );
        assert_eq!(
            call(
                &router,
                Some(&alice),
                Some(json!({"action": "open", "id": id}))
            )
            .await
            .0,
            409
        );
        lease.release();

        // Failed start releases the lease, and close_all cleans active setups.
        launcher.fail_next.store(true, Ordering::Release);
        assert_eq!(
            call(
                &router,
                Some(&alice),
                Some(json!({"action": "open", "id": id}))
            )
            .await
            .0,
            503
        );
        assert_eq!(
            call(
                &router,
                Some(&alice),
                Some(json!({"action": "open", "id": id}))
            )
            .await
            .0,
            200
        );
        state.close_all().await;
        assert_eq!(state.profiles().busy("alice", &id), None);
    }
}
