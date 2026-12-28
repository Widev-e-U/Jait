//! Authenticated update HTTP adapter. Effects are supplied by a host-owned backend.
//! The backend must supervise preparation and cleanup independently of request
//! cancellation, and transfer activation to a controller outside the service.
use super::auth::{self, AuthState, response};
use super::update_failure::describe_update_failure;
use crate::{
    contracts::bounded_json::Utf16Text, db::worker::DatabaseError, text::js_trim,
    update::safe_update::web_version,
};
use axum::{
    Router,
    extract::{FromRequest, Path, Request, State},
    response::Response,
    routing::{get, post},
};
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug)]
pub struct UpdateError {
    pub detail: String,
    pub code: Option<String>,
}
#[derive(Clone, Debug, Deserialize)]
pub struct Release {
    pub tag_name: Option<String>,
    pub name: Option<String>,
    pub published_at: Option<String>,
    pub html_url: Option<String>,
    #[serde(default)]
    pub assets: Vec<ReleaseAsset>,
}
#[derive(Clone, Debug, Deserialize)]
pub struct ReleaseAsset {
    pub name: String,
    pub browser_download_url: String,
}
#[derive(Clone, Debug, Serialize)]
pub struct Commit {
    pub message: String,
    pub sha: String,
    pub date: String,
}

/// Implementations must bound network/process output and time, coalesce concurrent
/// latest checks, and retain ownership of effects and cleanup on cancellation.
/// apply must stage and validate before handing off to an independent rollback
/// controller; it must not install into live files in place.
pub trait UpdateBackend: Send + Sync {
    fn latest(&self) -> BoxFuture<'_, Result<String, UpdateError>>;
    fn releases(&self) -> BoxFuture<'_, Result<Vec<Release>, UpdateError>>;
    fn latest_release(&self) -> BoxFuture<'_, Result<Release, UpdateError>>;
    fn commits(
        &self,
        base: String,
        head: String,
    ) -> BoxFuture<'_, Result<Vec<Commit>, UpdateError>>;
    fn apply(&self, version: String) -> BoxFuture<'_, Result<String, UpdateError>>;
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateNode {
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app_version: Option<String>,
    pub online: bool,
    pub granted: bool,
}

pub trait NodeUpdateDirectory: Send + Sync {
    fn list_update_nodes(
        &self,
        user_id: String,
    ) -> BoxFuture<'_, Result<Vec<UpdateNode>, DatabaseError>>;
}

#[derive(Clone)]
pub struct UpdateRoutes {
    pub auth: AuthState,
    pub backend: Arc<dyn UpdateBackend>,
    pub nodes: Option<Arc<dyn NodeUpdateDirectory>>,
    pub node_dispatch: Arc<Mutex<Option<Arc<crate::ws::WsHub>>>>,
    pub current_version: String,
    pub systemd_managed: bool,
}
impl UpdateRoutes {
    pub fn router(self) -> Router {
        Router::new()
            .route("/api/update/check", get(handle))
            .route("/api/update/nodes", get(list_update_nodes))
            .route("/api/update/nodes/{node_id}/apply", post(apply_node_update))
            .route("/api/update/changelog", get(handle))
            .route("/api/update/apply", post(handle))
            .route("/api/mobile-update/check", get(handle))
            .with_state(self)
    }
}
pub(crate) fn compare_versions(a: &str, b: &str) -> f64 {
    let parse = |s: &str| {
        let value = js_trim(s);
        if value.is_empty() {
            0.0
        } else {
            value.parse::<f64>().unwrap_or(f64::NAN)
        }
    };
    let a: Vec<_> = a.split('.').map(parse).collect();
    let b: Vec<_> = b.split('.').map(parse).collect();
    for i in 0..a.len().max(b.len()) {
        let x = a.get(i).copied().unwrap_or(0.0);
        let y = b.get(i).copied().unwrap_or(0.0);
        if x != y {
            return x - y;
        }
    }
    0.0
}
fn mobile_update_payload(current_version: &str, release: &Release) -> Value {
    let tag = release.tag_name.as_deref().unwrap_or("");
    let latest = tag.strip_prefix('v').unwrap_or(tag);
    let apks: Vec<&ReleaseAsset> = release
        .assets
        .iter()
        .filter(|asset| {
            let name = asset.name.to_lowercase();
            name.ends_with(".apk") && !name.contains("unsigned")
        })
        .collect();
    let preferred = apks
        .iter()
        .copied()
        .find(|asset| asset.name.to_lowercase().contains("android"))
        .or_else(|| apks.first().copied());
    let wear = apks
        .iter()
        .copied()
        .find(|asset| asset.name.to_lowercase().contains("wear"));
    let has_update = !current_version.is_empty()
        && !latest.is_empty()
        && preferred.is_some()
        && compare_versions(latest, current_version) > 0.0;
    json!({
        "currentVersion": current_version,
        "latestVersion": latest,
        "hasUpdate": has_update,
        "downloadUrl": preferred.map(|asset| asset.browser_download_url.clone()),
        "assetName": preferred.map(|asset| asset.name.clone()),
        "wearDownloadUrl": wear.map(|asset| asset.browser_download_url.clone()),
        "wearAssetName": wear.map(|asset| asset.name.clone()),
    })
}
fn query_value(query: &str, key: &str) -> String {
    let mut values = url::form_urlencoded::parse(query.as_bytes()).filter(|(k, _)| k == key);
    let Some((_, value)) = values.next() else {
        return String::new();
    };
    if values.next().is_some() {
        String::new()
    } else {
        value.into_owned()
    }
}
async fn list_update_nodes(State(state): State<UpdateRoutes>, request: Request) -> Response {
    let user = match auth::require_user(&state.auth, request.headers()).await {
        Ok(user) => user,
        Err(reply) => return *reply,
    };
    let Some(directory) = &state.nodes else {
        return response(200, json!({"nodes": []}));
    };
    match directory.list_update_nodes(user.id).await {
        Ok(nodes) => response(200, json!({"nodes": nodes})),
        Err(error) => {
            let error: auth::Error = Box::new(error);
            auth::database_failure(&error)
        }
    }
}

pub(crate) fn valid_release_version(version: &str) -> bool {
    let mut parts = version.split('.');
    (0..3).all(|_| {
        parts
            .next()
            .is_some_and(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
    }) && parts.next().is_none()
}

fn release_version_parts(version: &str) -> Option<[u64; 3]> {
    if !valid_release_version(version) {
        return None;
    }
    let mut parts = version.split('.');
    Some([
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    ])
}

pub(crate) fn validate_remote_update_version(
    current: &str,
    requested: &str,
    latest: &str,
) -> Result<(), &'static str> {
    if !valid_release_version(requested) {
        return Err("Invalid version");
    }
    let (Some(current_parts), Some(requested_parts)) = (
        release_version_parts(current),
        release_version_parts(requested),
    ) else {
        return Err("Requested version is not the latest newer release");
    };
    if latest.trim() != requested || requested_parts <= current_parts {
        return Err("Requested version is not the latest newer release");
    }
    Ok(())
}

pub(crate) async fn latest_release_version() -> Result<String, String> {
    npm_latest().await.map_err(|error| error.detail)
}

#[derive(Deserialize)]
struct NodeUpdateRequest {
    version: String,
}

async fn apply_node_update(
    State(state): State<UpdateRoutes>,
    Path(node_id): Path<String>,
    request: Request,
) -> Response {
    use crate::ws::NodeUpdateError;

    let user = match auth::require_user(&state.auth, request.headers()).await {
        Ok(user) => user,
        Err(reply) => return *reply,
    };
    let version = match axum::Json::<NodeUpdateRequest>::from_request(request, &state).await {
        Ok(axum::Json(body)) if valid_release_version(&body.version) => body.version,
        _ => return response(400, json!({"error": "A valid release version is required"})),
    };
    let Some(hub) = state
        .node_dispatch
        .lock()
        .ok()
        .and_then(|slot| slot.clone())
    else {
        return response(503, json!({"error": "Node control is unavailable"}));
    };
    let result = async {
        let current = hub.node_update_version(&user.id, &node_id).await?;
        let latest = state
            .backend
            .latest()
            .await
            .map_err(|error| NodeUpdateError::Remote(error.detail))?;
        if version != latest || compare_versions(&version, &current) <= 0.0 {
            return Err(NodeUpdateError::StaleRelease);
        }
        hub.request_node_update(&user.id, &node_id, &version).await
    }
    .await;
    match result {
        Ok(()) => response(
            200,
            json!({"ok": true, "newVersion": version, "status": "started"}),
        ),
        Err(error) => response(error.status(), json!({"error": error.message()})),
    }
}

async fn handle(State(state): State<UpdateRoutes>, request: Request) -> Response {
    let headers = request.headers().clone();
    if let Err(r) = auth::require_user(&state.auth, &headers).await {
        return *r;
    }
    let path = request.uri().path().to_owned();
    if path == "/api/update/check" {
        return match state.backend.latest().await {
            Ok(latest) => {
                let latest = js_trim(&latest);
                response(
                    200,
                    json!({"currentVersion":state.current_version,"latestVersion":latest,
                    "hasUpdate":latest != state.current_version && compare_versions(latest, &state.current_version) > 0.0,
                    "canApply":state.systemd_managed}),
                )
            }
            Err(error) => response(
                502,
                json!({"error":"Failed to check for updates","detail":error.detail}),
            ),
        };
    }
    if path == "/api/mobile-update/check" {
        let query = request.uri().query().unwrap_or("");
        let current = query_value(query, "currentVersion");
        return match state.backend.latest_release().await {
            Ok(release) => response(200, mobile_update_payload(&current, &release)),
            Err(error) => response(
                502,
                json!({"error":"Failed to check for updates","detail":error.detail}),
            ),
        };
    }
    if path == "/api/update/changelog" {
        let query = request.uri().query().unwrap_or("");
        let from = query_value(query, "from");
        let to = query_value(query, "to");
        let raw_limit = query_value(query, "limit");
        let limit = if !raw_limit.is_empty() && raw_limit.bytes().all(|b| b.is_ascii_digit()) {
            // Every positive decimal limit exceeds the release count on overflow.
            Some(raw_limit.parse::<usize>().unwrap_or(usize::MAX))
        } else {
            None
        };
        let mut releases = match state.backend.releases().await {
            Ok(releases) => releases,
            Err(error) => {
                return response(
                    502,
                    json!({"error":"Failed to fetch release notes","detail":error.detail}),
                );
            }
        };
        let semver = regex::Regex::new(r"^[0-9]+\.[0-9]+\.[0-9]+$").expect("constant regex");
        releases.retain(|r| {
            r.tag_name
                .as_deref()
                .is_some_and(|tag| semver.is_match(tag.strip_prefix('v').unwrap_or(tag)))
        });
        releases.sort_by(|a, b| {
            compare_versions(
                b.tag_name.as_deref().unwrap_or("").trim_start_matches('v'),
                a.tag_name.as_deref().unwrap_or("").trim_start_matches('v'),
            )
            .partial_cmp(&0.0)
            .unwrap_or(std::cmp::Ordering::Equal)
        });
        let mut notes = Vec::new();
        for (i, release) in releases.iter().enumerate() {
            let tag = release.tag_name.as_deref().unwrap_or("");
            let version = tag.strip_prefix('v').unwrap_or(tag);
            if !to.is_empty() && compare_versions(version, &to) > 0.0 {
                continue;
            }
            if limit.unwrap_or(0) == 0
                && !from.is_empty()
                && compare_versions(version, &from) <= 0.0
            {
                break;
            }
            let previous = releases
                .get(i + 1)
                .and_then(|r| r.tag_name.as_deref())
                .unwrap_or("");
            let previous = previous.strip_prefix('v').unwrap_or(previous);
            let commits = if previous.is_empty() {
                Vec::new()
            } else {
                state
                    .backend
                    .commits(previous.into(), version.into())
                    .await
                    .unwrap_or_default()
            };
            notes.push(json!({"version":version,"name":release.name.as_deref().unwrap_or(tag),"publishedAt":release.published_at.as_deref().unwrap_or(""),"url":release.html_url.clone().unwrap_or_else(||format!("https://github.com/Widev-e-U/Jait/releases/tag/v{version}")),"previousVersion":previous,"commits":commits}));
            if limit.is_some_and(|n| n > 0 && notes.len() >= n) {
                break;
            }
        }
        return response(200, json!({"from":from,"to":to,"releases":notes}));
    }
    let method = request.method().clone();
    let body: Value =
        match auth::parse_body_for_method(&method, request.into_body(), &headers).await {
            Ok(body) => body,
            Err(r) => return *r,
        };
    let version = web_version(body.get("version").and_then(Value::as_str));
    if !state.systemd_managed {
        return response(
            409,
            json!({"error":"Web updates require a systemd-managed gateway. Use jait update from a terminal."}),
        );
    }
    match state.backend.apply(version.to_owned()).await {
        Ok(new_version) => response(
            200,
            json!({"ok":true,"previousVersion":state.current_version,"newVersion":new_version,"message":format!("Updated to {new_version}. Restarting...")}),
        ),
        Err(error) => {
            let failure = describe_update_failure(
                &Utf16Text::from(error.detail.as_str()),
                error.code.as_deref(),
            );
            response(
                500,
                json!({"error":failure.hint.unwrap_or("Update failed"),"code":failure.code,"hint":failure.hint,"detail":failure.detail}),
            )
        }
    }
}

type LatestCheck = futures_util::future::Shared<BoxFuture<'static, Result<String, UpdateError>>>;
type CompareCache = std::collections::HashMap<(String, String), (std::time::Instant, Vec<Commit>)>;

/// Production update backend that reads npm/GitHub metadata and stages verified
/// updates under `<state_dir>/updates/` before handing restart off to systemd.
pub struct NativeUpdateBackend {
    inner: ReadOnlyUpdateBackend,
    state_dir: std::path::PathBuf,
    unit: String,
}

impl NativeUpdateBackend {
    pub fn new(state_dir: std::path::PathBuf) -> Result<Self, UpdateError> {
        let unit = std::env::var("JAIT_UNIT")
            .ok()
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| "jait-gateway".to_owned());
        Ok(Self {
            inner: ReadOnlyUpdateBackend::new()?,
            state_dir,
            unit,
        })
    }
}

struct StageCleanup(std::path::PathBuf);
impl Drop for StageCleanup {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl UpdateBackend for NativeUpdateBackend {
    fn latest(&self) -> BoxFuture<'_, Result<String, UpdateError>> {
        self.inner.latest()
    }
    fn releases(&self) -> BoxFuture<'_, Result<Vec<Release>, UpdateError>> {
        self.inner.releases()
    }
    fn latest_release(&self) -> BoxFuture<'_, Result<Release, UpdateError>> {
        self.inner.latest_release()
    }
    fn commits(
        &self,
        base: String,
        head: String,
    ) -> BoxFuture<'_, Result<Vec<Commit>, UpdateError>> {
        self.inner.commits(base, head)
    }
    fn apply(&self, version: String) -> BoxFuture<'_, Result<String, UpdateError>> {
        let state_dir = self.state_dir.clone();
        let unit = self.unit.clone();
        Box::pin(async move {
            use crate::update::safe_update::{inspect_staged_package, npm_install_args};
            use std::process::Stdio;
            use tokio::io::AsyncReadExt;

            let stage_root = state_dir.join("updates");
            std::fs::create_dir_all(&stage_root).map_err(update_error)?;
            let stage = stage_root.join(format!("stage-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir(&stage).map_err(update_error)?;
            let mut cleanup = Some(StageCleanup(stage.clone()));

            let args = npm_install_args(&stage, &version).map_err(update_error)?;
            let npm_bin = std::env::var("JAIT_UPDATE_NPM_BIN")
                .ok()
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| if cfg!(windows) { "npm.cmd" } else { "npm" }.to_owned());
            let mut npm_cmd = tokio::process::Command::new(&npm_bin);
            npm_cmd
                .args(&args)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .kill_on_drop(true);
            let mut child = npm_cmd.spawn().map_err(update_error)?;
            let mut stderr = child
                .stderr
                .take()
                .ok_or_else(|| update_error("missing stderr"))?
                .take(65537);
            let npm_result = tokio::time::timeout(std::time::Duration::from_secs(120), async {
                let (err, status) = tokio::join!(
                    async {
                        let mut buf = Vec::new();
                        stderr.read_to_end(&mut buf).await.map(|_| buf)
                    },
                    child.wait()
                );
                let (err, status) = (err.map_err(update_error)?, status.map_err(update_error)?);
                if !status.success() {
                    let detail = String::from_utf8_lossy(&err).trim().to_owned();
                    return Err(UpdateError {
                        detail: if detail.is_empty() {
                            format!("npm exited with status {status}")
                        } else {
                            detail
                        },
                        code: status.code().map(|c| c.to_string()),
                    });
                }
                Ok(())
            })
            .await;
            match npm_result {
                Ok(Ok(())) => {}
                Ok(Err(error)) => return Err(error),
                Err(_) => {
                    let _ = child.kill().await;
                    return Err(update_error("Update staging timed out"));
                }
            }

            let candidate = {
                let unix = stage.join("lib/node_modules/@jait/gateway");
                if unix.is_dir() {
                    unix
                } else {
                    stage.join("node_modules/@jait/gateway")
                }
            };
            let new_version = inspect_staged_package(&candidate).map_err(update_error)?;

            // Detached activation (TS `launchSystemdUpdate`): write the plan
            // and launch a transient systemd unit running this executable as
            // the activation controller. The stage and lock transfer to that
            // unit; they are discarded only when launching fails. Passing the
            // stage through `systemctl restart`'s environment cannot work:
            // systemd does not propagate it into the service.
            let live = match std::env::var("JAIT_GATEWAY_LIVE_DIR") {
                Ok(value) if !value.trim().is_empty() => std::path::PathBuf::from(value.trim()),
                _ => crate::update::safe_update::default_live_directory(
                    &std::env::current_exe().map_err(update_error)?,
                ),
            };
            let manifest: Value = serde_json::from_slice(
                &std::fs::read(live.join("package.json")).map_err(update_error)?,
            )
            .map_err(update_error)?;
            if manifest.get("name").and_then(Value::as_str) != Some("@jait/gateway") {
                return Err(update_error(format!(
                    "live gateway package at {} is not @jait/gateway; refusing to stage an update over it",
                    live.display()
                )));
            }
            let previous_version =
                crate::update::safe_update::live_version(&live).map_err(update_error)?;
            let plan = crate::update::safe_update::staged_plan(
                &live,
                &stage,
                new_version.clone(),
                previous_version,
            );
            if std::fs::create_dir(&plan.lock).is_err() {
                let _ = crate::update::safe_update::discard_staged_update(&plan);
                return Err(update_error(
                    crate::update::safe_update::pending_update_message(&plan.lock),
                ));
            }
            let now_millis = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| u64::try_from(d.as_millis()).unwrap_or(0))
                .unwrap_or(0);
            let discard = |plan: &crate::update::safe_update::UpdatePlan| {
                let _ = crate::update::safe_update::discard_staged_update(plan);
            };
            if let Err(error) = std::fs::write(
                plan.lock.join("owner.json"),
                crate::update::safe_update::owner_record(
                    std::process::id(),
                    &crate::update::safe_update::iso_timestamp(now_millis),
                ),
            )
            .and_then(|()| {
                std::fs::write(
                    stage.join("plan.json"),
                    serde_json::to_string(&plan).map_err(std::io::Error::other)?,
                )
            }) {
                discard(&plan);
                return Err(update_error(error));
            }
            let port: u16 = std::env::var("PORT")
                .ok()
                .and_then(|value| value.trim().parse().ok())
                .unwrap_or(8000);
            let runner = std::env::var("JAIT_UPDATE_SYSTEMD_RUN_BIN")
                .ok()
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| "systemd-run".to_owned());
            let executable = std::env::current_exe().map_err(update_error)?;
            let launch_args = crate::update::safe_update::systemd_run_args(
                &format!("jait-update-{now_millis}"),
                &executable,
                &stage.join("plan.json"),
                &unit,
                port,
            );
            let mut launch = tokio::process::Command::new(&runner);
            launch
                .args(&launch_args)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .kill_on_drop(true);
            let launched = launch.spawn();
            let launch_result = match launched {
                Ok(child) => {
                    tokio::time::timeout(
                        std::time::Duration::from_secs(15),
                        child.wait_with_output(),
                    )
                    .await
                }
                Err(error) => {
                    discard(&plan);
                    return Err(update_error(error));
                }
            };
            match launch_result {
                Ok(Ok(output)) if output.status.success() => {
                    if let Some(guard) = cleanup.take() {
                        std::mem::forget(guard);
                    }
                    Ok(new_version)
                }
                Ok(Ok(output)) => {
                    discard(&plan);
                    let detail = String::from_utf8_lossy(&output.stderr).trim().to_owned();
                    Err(UpdateError {
                        detail: if detail.is_empty() {
                            format!("systemd-run exited with status {}", output.status)
                        } else {
                            detail
                        },
                        code: output.status.code().map(|c| c.to_string()),
                    })
                }
                Ok(Err(error)) => {
                    discard(&plan);
                    Err(update_error(error))
                }
                Err(_) => {
                    discard(&plan);
                    Err(update_error("Update activation launch timed out"))
                }
            }
        })
    }
}

/// Stage, validate and activate a requested version for a paired node. This is
/// the same production pipeline used by the gateway web updater and is only
/// reachable after the node-side remote-update capability checks succeed.
pub async fn apply_node_update_version(
    version: &str,
    state_dir: &std::path::Path,
) -> Result<String, String> {
    if !valid_release_version(version) {
        return Err("Invalid version".into());
    }
    let backend =
        NativeUpdateBackend::new(state_dir.to_path_buf()).map_err(|error| error.detail)?;
    backend
        .apply(version.to_owned())
        .await
        .map_err(|error| error.detail)
}

/// Read-only implementation. Activation is deliberately unavailable until a host
/// supplies an independent controller with rollback and health verification.
pub struct ReadOnlyUpdateBackend {
    client: reqwest::Client,
    latest_check: fn() -> BoxFuture<'static, Result<String, UpdateError>>,
    latest: Arc<tokio::sync::Mutex<Option<LatestCheck>>>,
    releases_cache: tokio::sync::Mutex<Option<(std::time::Instant, Vec<Release>)>>,
    compare_cache: tokio::sync::Mutex<CompareCache>,
}

impl ReadOnlyUpdateBackend {
    pub fn new() -> Result<Self, UpdateError> {
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none())
            .user_agent("jait-gateway")
            .build()
            .map_err(update_error)?;
        Ok(Self {
            client,
            latest_check: || Box::pin(npm_latest()),
            latest: Arc::new(tokio::sync::Mutex::new(None)),
            releases_cache: tokio::sync::Mutex::new(None),
            compare_cache: tokio::sync::Mutex::new(std::collections::HashMap::new()),
        })
    }

    async fn github_json(&self, path: &str) -> Result<Value, UpdateError> {
        let response = self
            .client
            .get(format!(
                "https://api.github.com/repos/Widev-e-U/Jait/{path}"
            ))
            .header(reqwest::header::ACCEPT, "application/vnd.github+json")
            .send()
            .await
            .map_err(update_error)?;
        Self::read_github_json(response).await
    }

    async fn read_github_json(response: reqwest::Response) -> Result<Value, UpdateError> {
        use futures_util::StreamExt;
        if !response.status().is_success() {
            return Err(update_error(format_args!(
                "GitHub responded {}",
                response.status().as_u16()
            )));
        }
        let mut stream = response.bytes_stream();
        let mut bytes = Vec::new();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(update_error)?;
            if bytes.len().saturating_add(chunk.len()) > 2 * 1024 * 1024 {
                return Err(update_error("GitHub response exceeds 2 MiB"));
            }
            bytes.extend_from_slice(&chunk);
        }
        serde_json::from_slice(&bytes).map_err(update_error)
    }
}

fn update_error(error: impl std::fmt::Display) -> UpdateError {
    UpdateError {
        detail: error.to_string(),
        code: None,
    }
}

async fn npm_latest() -> Result<String, UpdateError> {
    use std::process::Stdio;
    use tokio::io::AsyncReadExt;
    let mut command = tokio::process::Command::new(if cfg!(windows) { "npm.cmd" } else { "npm" });
    command
        .args(["view", "@jait/gateway", "version"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = command.spawn().map_err(update_error)?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| update_error("missing stdout"))?
        .take(65537);
    let mut stderr = child
        .stderr
        .take()
        .ok_or_else(|| update_error("missing stderr"))?
        .take(65537);
    let result = tokio::time::timeout(std::time::Duration::from_secs(15), async {
        let (out, err, status) = tokio::join!(
            async {
                let mut b = Vec::new();
                stdout.read_to_end(&mut b).await.map(|_| b)
            },
            async {
                let mut b = Vec::new();
                stderr.read_to_end(&mut b).await.map(|_| b)
            },
            child.wait()
        );
        let (out, err, status) = (
            out.map_err(update_error)?,
            err.map_err(update_error)?,
            status.map_err(update_error)?,
        );
        if out.len() > 65536 || err.len() > 65536 {
            return Err(update_error("npm output exceeds 64 KiB"));
        }
        if !status.success() {
            return Err(update_error(String::from_utf8_lossy(&err)));
        }
        Ok(js_trim(&String::from_utf8_lossy(&out)).to_owned())
    })
    .await;
    match result {
        Ok(result) => result,
        Err(_) => {
            let _ = child.kill().await;
            Err(update_error("npm check timed out"))
        }
    }
}

impl UpdateBackend for ReadOnlyUpdateBackend {
    fn latest(&self) -> BoxFuture<'_, Result<String, UpdateError>> {
        use futures_util::FutureExt;
        Box::pin(async move {
            let future = {
                let mut slot = self.latest.lock().await;
                if let Some(future) = &*slot {
                    future.clone()
                } else {
                    let check = (self.latest_check)();
                    let future = async { tokio::spawn(check).await.map_err(update_error)? }
                        .boxed()
                        .shared();
                    *slot = Some(future.clone());
                    let cleanup_future = future.clone();
                    let cleanup_slot = Arc::clone(&self.latest);
                    tokio::spawn(async move {
                        let _ = cleanup_future.await;
                        *cleanup_slot.lock().await = None;
                    });
                    future
                }
            };
            future.await
        })
    }
    fn releases(&self) -> BoxFuture<'_, Result<Vec<Release>, UpdateError>> {
        Box::pin(async move {
            let mut cache = self.releases_cache.lock().await;
            if let Some((at, data)) = &*cache
                && at.elapsed() < std::time::Duration::from_secs(600)
            {
                return Ok(data.clone());
            }
            let data: Vec<Release> =
                serde_json::from_value(self.github_json("releases?per_page=100").await?)
                    .map_err(update_error)?;
            *cache = Some((std::time::Instant::now(), data.clone()));
            Ok(data)
        })
    }
    fn latest_release(&self) -> BoxFuture<'_, Result<Release, UpdateError>> {
        Box::pin(async move {
            serde_json::from_value(self.github_json("releases/latest").await?).map_err(update_error)
        })
    }
    fn commits(
        &self,
        base: String,
        head: String,
    ) -> BoxFuture<'_, Result<Vec<Commit>, UpdateError>> {
        Box::pin(async move {
            if !valid_release_version(&base) || !valid_release_version(&head) {
                return Err(update_error("Invalid release version"));
            }
            let mut cache = self.compare_cache.lock().await;
            let key = (base.clone(), head.clone());
            if let Some((at, data)) = cache.get(&key)
                && at.elapsed() < std::time::Duration::from_secs(1800)
            {
                return Ok(data.clone());
            }
            let value = self
                .github_json(&format!("compare/v{base}...v{head}"))
                .await?;
            let data: Vec<Commit> = value
                .get("commits")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .map(|item| Commit {
                            message: item
                                .pointer("/commit/message")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_owned(),
                            sha: item
                                .get("sha")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_owned(),
                            date: item
                                .pointer("/commit/author/date")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_owned(),
                        })
                        .collect()
                })
                .unwrap_or_default();
            if cache.len() >= 100 {
                cache.clear();
            }
            cache.insert(key, (std::time::Instant::now(), data.clone()));
            Ok(data)
        })
    }
    fn apply(&self, _version: String) -> BoxFuture<'_, Result<String, UpdateError>> {
        Box::pin(async {
            Err(update_error(
                "Update activation requires an independent rollback controller",
            ))
        })
    }
}

#[cfg(test)]
mod native_update_backend_focused_tests {
    use super::*;

    #[tokio::test]
    async fn coalesces_checks_and_cleans_up_after_caller_cancellation() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        fn check() -> BoxFuture<'static, Result<String, UpdateError>> {
            Box::pin(async {
                CALLS.fetch_add(1, Ordering::SeqCst);
                tokio::time::sleep(std::time::Duration::from_millis(40)).await;
                Ok("1.2.3".into())
            })
        }
        CALLS.store(0, Ordering::SeqCst);
        let mut backend = ReadOnlyUpdateBackend::new().unwrap();
        backend.latest_check = check;
        let backend = Arc::new(backend);
        let caller = tokio::spawn({
            let backend = backend.clone();
            async move { backend.latest().await }
        });
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        caller.abort();
        let (a, b) = tokio::join!(backend.latest(), backend.latest());
        assert_eq!(a.unwrap(), "1.2.3");
        assert_eq!(b.unwrap(), "1.2.3");
        assert_eq!(CALLS.load(Ordering::SeqCst), 1);
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        assert_eq!(backend.latest().await.unwrap(), "1.2.3");
        assert_eq!(CALLS.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn github_release_json_rejects_non_success_responses() {
        for status in [200, 302, 429] {
            let response = axum::http::Response::builder()
                .status(status)
                .body(r#"{"tag_name":"v1.4.0"}"#)
                .unwrap()
                .into();
            let result = ReadOnlyUpdateBackend::read_github_json(response).await;
            if status == 200 {
                assert_eq!(result.unwrap()["tag_name"], "v1.4.0");
            } else {
                assert_eq!(
                    result.unwrap_err().detail,
                    format!("GitHub responded {status}")
                );
            }
        }
    }

    #[test]
    fn mobile_payload_prefers_android_apk_and_skips_unsigned_builds() {
        let release = Release {
            tag_name: Some("v1.4.0".into()),
            name: None,
            published_at: None,
            html_url: Some("https://example.invalid/release".into()),
            assets: vec![
                ReleaseAsset {
                    name: "jait-unsigned.apk".into(),
                    browser_download_url: "https://example.invalid/unsigned".into(),
                },
                ReleaseAsset {
                    name: "jait-wear-1.4.0.apk".into(),
                    browser_download_url: "https://example.invalid/wear".into(),
                },
                ReleaseAsset {
                    name: "jait-android-1.4.0.apk".into(),
                    browser_download_url: "https://example.invalid/android".into(),
                },
            ],
        };
        let payload = mobile_update_payload("1.3.0", &release);
        assert_eq!(payload["currentVersion"], "1.3.0");
        assert_eq!(payload["latestVersion"], "1.4.0");
        assert_eq!(payload["hasUpdate"], true);
        assert_eq!(payload["downloadUrl"], "https://example.invalid/android");
        assert_eq!(payload["assetName"], "jait-android-1.4.0.apk");
        assert_eq!(payload["wearDownloadUrl"], "https://example.invalid/wear");
        assert_eq!(payload["wearAssetName"], "jait-wear-1.4.0.apk");
    }

    #[test]
    fn mobile_payload_reports_no_update_without_a_newer_signed_apk() {
        let same = Release {
            tag_name: Some("v1.4.0".into()),
            name: None,
            published_at: None,
            html_url: None,
            assets: vec![ReleaseAsset {
                name: "jait.apk".into(),
                browser_download_url: "https://example.invalid/apk".into(),
            }],
        };
        assert_eq!(mobile_update_payload("1.4.0", &same)["hasUpdate"], false);

        let unsigned_only = Release {
            tag_name: Some("v2.0.0".into()),
            assets: vec![ReleaseAsset {
                name: "Jait-UNSIGNED.apk".into(),
                browser_download_url: "https://example.invalid/unsigned".into(),
            }],
            ..same.clone()
        };
        let payload = mobile_update_payload("1.4.0", &unsigned_only);
        assert_eq!(payload["latestVersion"], "2.0.0");
        assert_eq!(payload["hasUpdate"], false);
        assert_eq!(payload["downloadUrl"], serde_json::Value::Null);

        assert_eq!(mobile_update_payload("", &same)["hasUpdate"], false);
        let whitespace = mobile_update_payload("  ", &same);
        assert_eq!(whitespace["currentVersion"], "  ");
        assert_eq!(whitespace["hasUpdate"], true);
        assert_eq!(mobile_update_payload("\u{feff}", &same)["hasUpdate"], true);
        assert_eq!(mobile_update_payload("\u{85}", &same)["hasUpdate"], false);

        let tag_with_spaces = Release {
            tag_name: Some(" v1.4.0 ".into()),
            ..same
        };
        let payload = mobile_update_payload("1.3.0", &tag_with_spaces);
        assert_eq!(payload["latestVersion"], " v1.4.0 ");
        assert_eq!(payload["hasUpdate"], false);
    }

    #[test]
    fn remote_update_requires_the_latest_strictly_newer_release() {
        for valid in ["1.2.3", "0.0.0", "10.20.30", "01.2.3"] {
            assert!(valid_release_version(valid), "{valid}");
        }
        for invalid in [
            "",
            "1",
            "1.2",
            "1.2.3.4",
            "v1.2.3",
            "1.2.3-beta",
            "1.2.3 ",
            "1.2.x",
        ] {
            assert!(!valid_release_version(invalid), "{invalid}");
            assert_eq!(
                validate_remote_update_version("1.2.3", invalid, "1.2.4"),
                Err("Invalid version"),
                "{invalid}"
            );
        }

        assert_eq!(
            validate_remote_update_version("1.2.3", "1.2.4", "1.2.4"),
            Ok(())
        );
        assert_eq!(
            validate_remote_update_version("1.2.3", "1.3.0", "1.3.0"),
            Ok(())
        );
        assert_eq!(
            validate_remote_update_version("1.2.3", "2.0.0", "2.0.0"),
            Ok(())
        );
        assert_eq!(
            validate_remote_update_version("1.2.3", "1.2.4", " 1.2.4\n"),
            Ok(())
        );
        for (current, requested, latest) in [
            ("1.2.3", "1.2.3", "1.2.3"),
            ("1.2.3", "1.2.2", "1.2.2"),
            ("2.0.0", "1.9.9", "1.9.9"),
            ("1.2.3", "1.2.4", "1.2.5"),
            ("1.2.3", "1.2.4", "v1.2.4"),
            ("1.2.3", "1.2.4", ""),
            ("invalid", "1.2.4", "1.2.4"),
        ] {
            assert_eq!(
                validate_remote_update_version(current, requested, latest),
                Err("Requested version is not the latest newer release"),
                "{current} -> {requested} (latest {latest})"
            );
        }
    }

    #[tokio::test]
    async fn refuses_activation_and_rejects_compare_path_injection() {
        let backend = ReadOnlyUpdateBackend::new().unwrap();
        let err = backend.apply("latest".into()).await.unwrap_err();
        assert!(err.detail.contains("independent rollback controller"));
        assert!(
            backend
                .commits("../x".into(), "1.2.3".into())
                .await
                .is_err()
        );
    }

    struct FakeReleaseBackend {
        release: Release,
    }

    impl UpdateBackend for FakeReleaseBackend {
        fn latest(&self) -> BoxFuture<'_, Result<String, UpdateError>> {
            Box::pin(async { Ok("0.9.0".into()) })
        }
        fn releases(&self) -> BoxFuture<'_, Result<Vec<Release>, UpdateError>> {
            Box::pin(async {
                let mut releases: Vec<_> = ["v0.9.9", "v1.0.0-rc.1", "v0.9.10"]
                    .into_iter()
                    .map(|tag| Release {
                        tag_name: Some(tag.into()),
                        name: None,
                        published_at: None,
                        html_url: None,
                        assets: vec![],
                    })
                    .collect();
                releases.push(self.release.clone());
                Ok(releases)
            })
        }
        fn latest_release(&self) -> BoxFuture<'_, Result<Release, UpdateError>> {
            Box::pin(async { Ok(self.release.clone()) })
        }
        fn commits(
            &self,
            base: String,
            head: String,
        ) -> BoxFuture<'_, Result<Vec<Commit>, UpdateError>> {
            Box::pin(async move {
                if base == "0.9.9" && head == "0.9.10" {
                    return Err(UpdateError {
                        detail: "Previous comparison unavailable".into(),
                        code: None,
                    });
                }
                Ok(vec![Commit {
                    message: format!("Changes from {base} to {head}"),
                    sha: "fixture-commit".into(),
                    date: "2026-01-01T00:00:00Z".into(),
                }])
            })
        }
        fn apply(&self, _version: String) -> BoxFuture<'_, Result<String, UpdateError>> {
            Box::pin(async {
                Err(UpdateError {
                    detail: "fixture backend does not activate".into(),
                    code: None,
                })
            })
        }
    }

    #[tokio::test]
    async fn router_serves_authenticated_mobile_checks_and_release_notes() {
        use crate::security::http_auth::{AuthUser, sign_auth_token};
        use axum::body::{Body, to_bytes};
        use tower::ServiceExt;

        const SECRET: &str = "update-router-fixture-secret";
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/gateway-rust/update-routes")
            .join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&root).expect("fixture dir");
        let db = crate::db::open_database(&root.join("update.sqlite")).expect("db");
        crate::db::migrate_database(&db).expect("migrate");
        db.execute(
            "INSERT INTO users(id, username, password_hash, created_at, updated_at) \
             VALUES ('owner', 'owner', 'unused', '2024-01-01T00:00:00Z', '2024-01-01T00:00:00Z')",
            [],
        )
        .expect("seed user");

        let release = Release {
            tag_name: Some("v1.0.0".into()),
            name: Some("1.0.0".into()),
            published_at: None,
            html_url: None,
            assets: vec![
                ReleaseAsset {
                    name: "jait-unsigned.apk".into(),
                    browser_download_url: "https://example.invalid/unsigned.apk".into(),
                },
                ReleaseAsset {
                    name: "jait-android-release.apk".into(),
                    browser_download_url: "https://example.invalid/android.apk".into(),
                },
                ReleaseAsset {
                    name: "jait-wear-release.apk".into(),
                    browser_download_url: "https://example.invalid/wear.apk".into(),
                },
            ],
        };
        let routes = UpdateRoutes {
            auth: AuthState::new(db, SECRET.to_string()).expect("auth state"),
            backend: Arc::new(FakeReleaseBackend { release }),
            nodes: None,
            node_dispatch: Default::default(),
            current_version: "0.9.0".into(),
            systemd_managed: false,
        };
        let uri = "/api/mobile-update/check?currentVersion=0.9.0";

        let anonymous = routes
            .clone()
            .router()
            .oneshot(
                axum::http::Request::builder()
                    .method("GET")
                    .uri(uri)
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(anonymous.status().as_u16(), 401);

        let token = sign_auth_token(
            &AuthUser {
                id: "owner".into(),
                username: "owner".into(),
            },
            SECRET,
        )
        .expect("token");
        let check = routes
            .clone()
            .router()
            .oneshot(
                axum::http::Request::builder()
                    .uri("/api/update/check")
                    .header("authorization", format!("Bearer {token}"))
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(check.status().as_u16(), 200);
        let check: Value =
            serde_json::from_slice(&to_bytes(check.into_body(), usize::MAX).await.expect("body"))
                .expect("json");
        assert_eq!(check["canApply"], false);
        assert_eq!(check["latestVersion"], "0.9.0");

        let authorized = routes
            .clone()
            .router()
            .oneshot(
                axum::http::Request::builder()
                    .method("GET")
                    .uri(uri)
                    .header("authorization", format!("Bearer {token}"))
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(authorized.status().as_u16(), 200);
        let bytes = to_bytes(authorized.into_body(), usize::MAX)
            .await
            .expect("body");
        let payload: Value = serde_json::from_slice(&bytes).expect("json");
        assert_eq!(payload["currentVersion"], "0.9.0");
        assert_eq!(payload["latestVersion"], "1.0.0");
        assert_eq!(payload["hasUpdate"], true);
        assert_eq!(payload["assetName"], "jait-android-release.apk");
        assert_eq!(
            payload["downloadUrl"],
            "https://example.invalid/android.apk"
        );
        assert_eq!(payload["wearAssetName"], "jait-wear-release.apk");
        assert_eq!(
            payload["wearDownloadUrl"],
            "https://example.invalid/wear.apk"
        );

        let cases: &[(&str, &[&str])] = &[
            ("from=1.0.0", &[]),
            ("from=1.0.0&limit=0", &[]),
            ("from=0.9.9", &["1.0.0", "0.9.10"]),
            ("from=1.0.0&limit=1", &["1.0.0"]),
            (
                "from=1.0.0&limit=18446744073709551616",
                &["1.0.0", "0.9.10", "0.9.9"],
            ),
            ("from=1.0.0&limit=1&to=0.9.10", &["0.9.10"]),
            ("from=1.0.0&limit=1&to=0.9.0", &[]),
        ];
        for &(query, expected) in cases {
            let response = routes
                .clone()
                .router()
                .oneshot(
                    axum::http::Request::builder()
                        .uri(format!("/api/update/changelog?{query}"))
                        .header("authorization", format!("Bearer {token}"))
                        .body(Body::empty())
                        .expect("request"),
                )
                .await
                .expect("response");
            assert_eq!(response.status().as_u16(), 200, "{query}");
            let bytes = to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("body");
            let payload: Value = serde_json::from_slice(&bytes).expect("json");
            let releases = payload["releases"].as_array().expect("release notes");
            let versions: Vec<_> = releases
                .iter()
                .map(|release| release["version"].as_str().expect("release version"))
                .collect();
            assert_eq!(versions.as_slice(), expected, "{query}");
            for release in releases {
                let (previous, commits) = match release["version"].as_str().unwrap() {
                    "1.0.0" => (
                        "0.9.10",
                        json!([{
                            "message":"Changes from 0.9.10 to 1.0.0",
                            "sha":"fixture-commit",
                            "date":"2026-01-01T00:00:00Z"
                        }]),
                    ),
                    "0.9.10" => ("0.9.9", json!([])),
                    _ => ("", json!([])),
                };
                assert_eq!(release["previousVersion"], previous, "{query}");
                assert_eq!(release["commits"], commits, "{query}");
            }
        }
    }
}
