//! Native port of `packages/gateway/src/services/floorplan.ts`.
//!
//! The map itself is produced by the vendored floorplan skill bundle
//! (`skills/floorplan/scripts/*.mjs`): `scan.mjs` walks a project, the model
//! writes `architecture.json`, and `build.mjs` turns both into `graph.json` and
//! a self-contained `index.html`. Those are ESM programs in the upstream
//! project, so they stay as a runtime dependency and are invoked with the
//! project's Node binary. Everything around them — paths, status, the viewer
//! shim, the flow and health stores, export policy — is native here.

use std::{
    collections::HashMap,
    io::{self, BufReader, Read, Seek},
    path::{Component, Path, PathBuf},
    process::Stdio,
    sync::{Arc, Weak},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use crate::security::scoped_file::ScopedFileRoot;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    process::Command,
    sync::{Mutex, OnceCell},
};

mod blueprint;
mod cached_changes;
mod export_health;
mod export_scripts;
#[cfg(target_os = "linux")]
mod file_labels;
#[cfg(target_os = "linux")]
mod next_pages_screens;
mod overview;
#[cfg(test)]
mod overview_tests;
#[cfg(target_os = "linux")]
mod supabase_routes;
mod worksheets;

/// Map directory name inside a project, matching upstream's convention.
pub const FLOORPLAN_DIR: &str = "floorplan";
const DATA_START: &str = "<script>window.FLOORPLAN = ";
const EXPORT_PARTS: [&str; 4] = ["flows", "notes", "recent", "health"];
const QUERY_TIMEOUT: Duration = Duration::from_secs(60);
const QUERY_SOURCE: &str = concat!(
    include_str!("../../../gateway/skills/floorplan/assets/graph-query.js"),
    "\n",
    include_str!("../../../gateway/skills/floorplan/assets/query-cli.mjs"),
);
const DEFAULT_MAX_OUTPUT_CHARS: usize = 20_000;
/// Jait's embed stylesheet for the viewer, compiled in from the skill bundle
/// (mirrors the Node service reading `assets/jait-embed.css` at serve time).
const JAIT_EMBED_CSS: &str =
    include_str!("../../../gateway/skills/floorplan/assets/jait-embed.css");

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FloorplanScriptRun {
    pub ok: bool,
    pub duration_ms: u64,
    pub output: String,
    pub exit_code: Option<i32>,
    /// Present only on the wire for callers that need to tell a timeout from a
    /// script that chose to fail; the reference shape has no such field.
    #[serde(skip_serializing)]
    pub timed_out: bool,
}

#[derive(Clone, Debug)]
pub struct FloorplanPaths {
    pub root: PathBuf,
    pub map_dir: PathBuf,
    pub scan_file: PathBuf,
    pub architecture_file: PathBuf,
    pub graph_file: PathBuf,
    pub index_file: PathBuf,
    pub flows_file: PathBuf,
    pub dismissed_file: PathBuf,
    pub architecture_backup: PathBuf,
}

#[derive(Clone, Debug)]
pub struct ExportedPage {
    pub html: String,
    pub file_name: String,
}

pub type WsHubSlot = std::sync::Arc<std::sync::Mutex<Option<std::sync::Arc<crate::ws::WsHub>>>>;

pub struct FloorplanService {
    skill_dir: PathBuf,
    node_bin: PathBuf,
    scan_timeout: Duration,
    build_timeout: Duration,
    max_output_chars: usize,
    running: Mutex<HashMap<String, Arc<OnceCell<FloorplanScriptRun>>>>,
    project_script_locks: Mutex<HashMap<PathBuf, Weak<Mutex<()>>>>,
    ws_hub: Option<WsHubSlot>,
    #[cfg(target_os = "linux")]
    desktop_compile_cache: Option<ScopedFileRoot>,
}

impl FloorplanService {
    pub fn new(skill_dir: impl Into<PathBuf>) -> Self {
        Self {
            skill_dir: skill_dir.into(),
            node_bin: std::env::var_os("JAIT_NODE_BIN")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("node")),
            scan_timeout: Duration::from_secs(15 * 60),
            build_timeout: Duration::from_secs(10 * 60),
            max_output_chars: DEFAULT_MAX_OUTPUT_CHARS,
            running: Mutex::new(HashMap::new()),
            project_script_locks: Mutex::new(HashMap::new()),
            ws_hub: None,
            #[cfg(target_os = "linux")]
            desktop_compile_cache: None,
        }
    }

    /// Attach the websocket hub so `floorplan.build` tool runs can tell the
    /// chat to refresh, mirroring the HTTP routes' `floorplan.update`.
    pub fn with_ws_hub(mut self, hub: WsHubSlot) -> Self {
        self.ws_hub = Some(hub);
        self
    }

    pub fn ws_hub(&self) -> Option<WsHubSlot> {
        self.ws_hub.clone()
    }

    /// `JAIT_FLOORPLAN_SKILL_DIR` wins, then the caller's fallback. The fallback
    /// is where the vendored bundle lives in a checkout.
    pub fn from_env(fallback_skill_dir: impl Into<PathBuf>) -> Self {
        let skill_dir = std::env::var_os("JAIT_FLOORPLAN_SKILL_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| fallback_skill_dir.into());
        Self::new(skill_dir)
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn with_desktop_compile_cache(mut self, state_dir: &Path) -> Self {
        self.desktop_compile_cache = crate::update::compile_cache::scoped_desktop_cache(state_dir);
        self
    }

    pub fn with_node_bin(mut self, node_bin: impl Into<PathBuf>) -> Self {
        self.node_bin = node_bin.into();
        self
    }

    pub fn with_timeouts(mut self, scan: Duration, build: Duration) -> Self {
        self.scan_timeout = scan;
        self.build_timeout = build;
        self
    }

    pub fn with_max_output_chars(mut self, max: usize) -> Self {
        self.max_output_chars = max;
        self
    }

    pub fn skill_dir(&self) -> &Path {
        &self.skill_dir
    }

    pub fn paths(&self, project_root: &Path) -> FloorplanPaths {
        let root = resolve_project_root(project_root);
        let map_dir = root.join(FLOORPLAN_DIR);
        FloorplanPaths {
            scan_file: map_dir.join(".cache").join("scan.json"),
            architecture_file: map_dir.join("architecture.json"),
            graph_file: map_dir.join("graph.json"),
            index_file: map_dir.join("index.html"),
            flows_file: map_dir.join("custom-flows.json"),
            dismissed_file: map_dir.join("health-dismissed.json"),
            architecture_backup: map_dir.join(".cache").join("architecture.prev.json"),
            map_dir,
            root,
        }
    }

    pub async fn status(&self, project_root: &Path) -> Value {
        let paths = self.paths(project_root);
        let artifacts = paths.clone();
        let (scan, architecture, graph, index) = tokio::task::spawn_blocking(move || {
            let root = ScopedFileRoot::open(&artifacts.root).ok()?;
            let open = |path: &Path| {
                root.open_regular(path.strip_prefix(&artifacts.root).ok()?)
                    .ok()
            };
            let read = |path: &Path| {
                read_json_with_optional_bom::<Value>(BufReader::new(open(path)?)).ok()
            };
            let index = open(&artifacts.index_file)
                .and_then(|file| file.metadata().ok())
                .map(|metadata| FileStat {
                    size: metadata.len(),
                    modified: metadata.modified().unwrap_or(UNIX_EPOCH),
                });
            Some((
                read(&artifacts.scan_file),
                read(&artifacts.architecture_file),
                read(&artifacts.graph_file),
                index,
            ))
        })
        .await
        .ok()
        .flatten()
        .unwrap_or_default();

        let len_at = |value: &Option<Value>, key: &str| -> u64 {
            value
                .as_ref()
                .and_then(|value| value.get(key))
                .and_then(Value::as_array)
                .map(|items| items.len() as u64)
                .unwrap_or(0)
        };
        // `graph.x ?? architecture.x ?? 0`: only fall back when the key is absent.
        let layered = |key: &str| -> u64 {
            let from_graph = graph.as_ref().and_then(|value| value.get(key));
            let from_architecture = architecture.as_ref().and_then(|value| value.get(key));
            from_graph
                .or(from_architecture)
                .and_then(Value::as_array)
                .map(|items| items.len() as u64)
                .unwrap_or(0)
        };

        let graph_at = graph.as_ref().and_then(|graph| {
            graph
                .get("generatedAt")
                .and_then(Value::as_str)
                .or_else(|| graph.pointer("/meta/generatedAt").and_then(Value::as_str))
                .map(str::to_owned)
        });
        let built_at = match graph_at {
            Some(at) => Some(at),
            None => index.as_ref().map(|index| iso8601(index.modified)),
        };
        let text_at = |value: &Option<Value>, key: &str| -> Value {
            value
                .as_ref()
                .and_then(|value| value.get(key))
                .and_then(Value::as_str)
                .map(|text| Value::String(text.to_string()))
                .unwrap_or(Value::Null)
        };

        json!({
            "projectRoot": paths.root.to_string_lossy(),
            "mapDir": paths.map_dir.to_string_lossy(),
            "hasScan": scan.is_some(),
            "scanAt": scan
                .as_ref()
                .and_then(|value| value.get("generatedAt"))
                .and_then(Value::as_str)
                .map(|at| Value::String(at.to_string()))
                .unwrap_or(Value::Null),
            "hasArchitecture": architecture.is_some(),
            "hasMap": index.is_some() && graph.is_some(),
            "builtAt": built_at.map(Value::String).unwrap_or(Value::Null),
            "sizeBytes": index.as_ref().map(|index| index.size).unwrap_or(0),
            "title": text_at(&architecture, "title"),
            "description": text_at(&architecture, "description"),
            "counts": {
                "files": len_at(&scan, "files"),
                "edges": len_at(&scan, "edges"),
                "endpoints": len_at(&scan, "routes"),
                "subsystems": layered("subsystems"),
                "modules": layered("modules"),
                "risks": len_at(&graph, "risks"),
            },
            "needsArchitecture": scan.is_some() && architecture.is_none(),
        })
    }

    /// Run `scan.mjs` so the agent (or a follow-up build) has a fresh worksheet.
    pub async fn scan(&self, project_root: &Path) -> FloorplanScriptRun {
        let paths = self.paths(project_root);
        let _ = tokio::fs::create_dir_all(paths.map_dir.join(".cache")).await;
        self.run_script("scan.mjs", &[], &paths.root, self.scan_timeout)
            .await
    }

    /// Build `graph.json` + `index.html` from `architecture.json` and the cache.
    pub async fn build(&self, project_root: &Path, claude_md: bool) -> FloorplanScriptRun {
        let paths = self.paths(project_root);
        let _ = tokio::fs::create_dir_all(&paths.map_dir).await;
        self.run_script(
            "build.mjs",
            &build_args(claude_md),
            &paths.root,
            self.build_timeout,
        )
        .await
    }

    /// Refresh a saved blueprint or scan and build a map of the current code.
    pub async fn refresh(&self, project_root: &Path, claude_md: bool) -> FloorplanScriptRun {
        let started = std::time::Instant::now();
        let root = resolve_project_root(project_root);
        let run = self.refresh_project(&root, claude_md).await;
        FloorplanScriptRun {
            duration_ms: started.elapsed().as_millis() as u64,
            ..run
        }
    }

    async fn refresh_project(&self, root: &Path, claude_md: bool) -> FloorplanScriptRun {
        let guard = self.project_script_lock(root).await.lock_owned().await;
        let candidate_root = root.to_path_buf();
        let blueprint =
            tokio::task::spawn_blocking(move || blueprint::Blueprint::read(&candidate_root))
                .await
                .map_err(io::Error::other)
                .and_then(|result| result);
        match blueprint {
            Ok(Some(blueprint)) => {
                let _guard = match blueprint
                    .write_scan(
                        &self.node_bin,
                        &self.skill_dir,
                        root,
                        self.scan_timeout.min(QUERY_TIMEOUT),
                        self.max_output_chars,
                        guard,
                    )
                    .await
                {
                    Ok(guard) => guard,
                    Err(error) => return self.blueprint_failure(error),
                };
                self.run_project_script(
                    "build.mjs",
                    &build_args(claude_md),
                    root,
                    self.build_timeout,
                )
                .await
            }
            Ok(None) => {
                drop(guard);
                let scan = self.scan(root).await;
                if scan.ok {
                    self.build(root, claude_md).await
                } else {
                    scan
                }
            }
            Err(error) => self.blueprint_failure(error),
        }
    }

    fn blueprint_failure(&self, error: io::Error) -> FloorplanScriptRun {
        FloorplanScriptRun {
            ok: false,
            duration_ms: 0,
            output: truncate_chars(error.to_string(), self.max_output_chars),
            exit_code: None,
            timed_out: error.kind() == io::ErrorKind::TimedOut,
        }
    }

    async fn project_script_lock(&self, root: &Path) -> Arc<Mutex<()>> {
        let mut locks = self.project_script_locks.lock().await;
        if let Some(lock) = locks.get(root).and_then(Weak::upgrade) {
            return lock;
        }
        locks.retain(|_, lock| lock.strong_count() > 0);
        let lock = Arc::new(Mutex::new(()));
        locks.insert(root.to_path_buf(), Arc::downgrade(&lock));
        lock
    }

    /// Share the result of overlapping requests for the same project and script.
    async fn run_script(
        &self,
        script: &str,
        args: &[String],
        project_root: &Path,
        timeout: Duration,
    ) -> FloorplanScriptRun {
        let root = self.paths(project_root).root;
        let key = format!("{}::{script}", root.to_string_lossy());
        let cell = {
            let mut running = self.running.lock().await;
            running
                .entry(key.clone())
                .or_insert_with(|| Arc::new(OnceCell::new()))
                .clone()
        };
        let run = cell
            .get_or_init(|| async {
                // A build reads the cache that a scan rewrites. Hold the lock
                // inside the initializer so duplicate requests still share the run.
                let _guard = self.project_script_lock(&root).await.lock_owned().await;
                self.run_project_script(script, args, &root, timeout).await
            })
            .await
            .clone();
        let mut running = self.running.lock().await;
        if running
            .get(&key)
            .map(|entry| Arc::ptr_eq(entry, &cell))
            .unwrap_or(false)
        {
            running.remove(&key);
        }
        run
    }

    async fn run_project_script(
        &self,
        script: &str,
        args: &[String],
        root: &Path,
        timeout: Duration,
    ) -> FloorplanScriptRun {
        let script_path = self.skill_dir.join("scripts").join(script);
        let mut command = Command::new(&self.node_bin);
        command
            .arg(script_path)
            .arg(root.to_string_lossy().to_string())
            .args(args)
            .current_dir(root)
            .stdin(Stdio::null());
        #[cfg(target_os = "linux")]
        if script == "scan.mjs" {
            let skill_dir = self.skill_dir.clone();
            let project = root.to_path_buf();
            if tokio::task::spawn_blocking(move || {
                file_labels::serverless_scanner_supports_origin(&project, &skill_dir)
            })
            .await
            .unwrap_or(false)
            {
                command.arg("--jait-serverless-origin");
            }
        }
        let note_policy = if script == "build.mjs" {
            let agent = std::env::var("FLOORPLAN_AGENT").unwrap_or_default();
            let agent = agent.trim().to_ascii_lowercase();
            if matches!(agent.as_str(), "claude" | "codex" | "none") {
                command.env("FLOORPLAN_AGENT", agent);
            }
            // Callers hold the project script lock through this inspection and the build.
            let root = root.to_path_buf();
            #[cfg(target_os = "linux")]
            let skill_dir = self.skill_dir.clone();
            let (policy, scan) = tokio::task::spawn_blocking(move || {
                let policy = claude_note_policy(&root);
                #[cfg(target_os = "linux")]
                let scan = file_labels::private_scan(&root, &skill_dir);
                #[cfg(not(target_os = "linux"))]
                let scan: Option<std::fs::File> = None;
                (policy, scan)
            })
            .await
            .unwrap_or((ClaudeNotePolicy::Unreadable, None));
            if let Some(scan) = scan {
                command
                    .arg("--scan=/proc/self/fd/0")
                    .stdin(Stdio::from(scan));
            }
            policy
        } else {
            ClaudeNotePolicy::Allow
        };
        if note_policy != ClaudeNotePolicy::Allow {
            // The builder can migrate legacy notes even without an explicit opt-in.
            command.arg("--no-claude-md");
        }
        let mut run = self.run_node_command(command, timeout).await;
        if run.ok && note_policy == ClaudeNotePolicy::OptedOut {
            restore_claude_opt_out_report(&mut run.output, self.max_output_chars);
        }
        run
    }

    async fn run_node_command(
        &self,
        mut command: Command,
        timeout: Duration,
    ) -> FloorplanScriptRun {
        let started = std::time::Instant::now();
        #[cfg(target_os = "linux")]
        if let Some(cache) = &self.desktop_compile_cache {
            command.env(
                crate::update::compile_cache::COMPILE_CACHE_VARIABLE,
                cache.child_working_directory(),
            );
        }
        let spawned = command
            .env("FORCE_COLOR", "0")
            .env("NO_COLOR", "1")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn();
        let mut child = match spawned {
            Ok(child) => child,
            Err(error) => {
                return FloorplanScriptRun {
                    ok: false,
                    duration_ms: started.elapsed().as_millis() as u64,
                    output: error.to_string(),
                    exit_code: None,
                    timed_out: false,
                };
            }
        };
        let mut stdout = child.stdout.take();
        let mut stderr = child.stderr.take();
        let max = self.max_output_chars;

        let collect = async {
            let (out, err, status) = tokio::join!(
                async {
                    match stdout.as_mut() {
                        Some(pipe) => read_capped(pipe, max).await,
                        None => String::new(),
                    }
                },
                async {
                    match stderr.as_mut() {
                        Some(pipe) => read_capped(pipe, max).await,
                        None => String::new(),
                    }
                },
                child.wait(),
            );
            (out, err, status)
        };

        match tokio::time::timeout(timeout, collect).await {
            Ok((out, err, status)) => {
                let mut output = String::new();
                output.push_str(&out);
                output.push_str(&err);
                let output = truncate_chars(output.trim().to_string(), max);
                let exit_code = status.ok().and_then(|status| status.code());
                // Upstream scripts exit 0 even when they bail out with a "✗"
                // line, so that marker counts as failure too.
                let bailed = output
                    .lines()
                    .any(|line| line.trim_start().starts_with('✗'));
                FloorplanScriptRun {
                    ok: exit_code == Some(0) && !bailed,
                    duration_ms: started.elapsed().as_millis() as u64,
                    output,
                    exit_code,
                    timed_out: false,
                }
            }
            Err(_) => FloorplanScriptRun {
                ok: false,
                duration_ms: started.elapsed().as_millis() as u64,
                output: format!("Timed out after {} ms", timeout.as_millis()),
                exit_code: None,
                timed_out: true,
            },
        }
    }

    /// The built page, plus a shim that points its `/api` calls at our routes.
    pub async fn page_html(
        &self,
        project_root: &Path,
        api_base: &str,
        token: &str,
        model: &str,
        theme: Option<&str>,
    ) -> Option<String> {
        let paths = self.paths(project_root);
        let root = paths.root.clone();
        let html = tokio::task::spawn_blocking(move || -> io::Result<String> {
            let scope = ScopedFileRoot::open_canonical(&root)?;
            let mut page = scope.open_regular(&Path::new(FLOORPLAN_DIR).join("index.html"))?;
            let mut html = String::new();
            page.read_to_string(&mut html)?;
            Ok(html)
        })
        .await
        .ok()?
        .ok()?;
        let base = api_base.trim_end_matches('/');
        let shim = page_shim(base, token, model, &paths.root.to_string_lossy(), theme);
        let embed_style = format!(
            "<style id=\"jait-floorplan-embed\">\n{}\n</style>",
            JAIT_EMBED_CSS.replace("</style", "")
        );
        Some(
            match find_ci(&html, "<head", 0).and_then(|start| {
                html[start..]
                    .find('>')
                    .map(|offset| (start, start + offset + 1))
            }) {
                Some((_, end)) => {
                    format!("{}\n{embed_style}\n{shim}{}", &html[..end], &html[end..])
                }
                None => format!("{embed_style}\n{shim}\n{html}"),
            },
        )
    }

    /// Query a graph opened beneath the selected project.
    pub async fn query(&self, project_root: &Path, command: &str, args: &[String]) -> String {
        let root = resolve_project_root(project_root);
        let native_overview = command == "overview" && overview::supports_options(args);
        let max_output_chars = self.max_output_chars;
        let opened = tokio::task::spawn_blocking(move || -> std::io::Result<_> {
            let mut graph = open_query_graph(&root)?;
            let overview = if native_overview {
                let output = overview::read(&mut graph, max_output_chars);
                if output.is_none() {
                    graph.rewind()?;
                }
                output
            } else {
                None
            };
            Ok((graph, overview))
        })
        .await;
        let Ok(Ok((graph, overview))) = opened else {
            return String::new();
        };
        if let Some(overview) = overview {
            return overview;
        }
        let mut process = Command::new(&self.node_bin);
        process
            .args([
                "--input-type=module",
                "--eval",
                QUERY_SOURCE,
                "--",
                "-",
                command,
            ])
            .args(args)
            .env_remove("NODE_OPTIONS")
            .env_remove("NODE_PATH")
            .stdin(Stdio::from(graph));
        self.run_node_command(process, QUERY_TIMEOUT).await.output
    }

    /// Run a bounded native Floorplan query using scoped project files.
    pub(crate) async fn native_file_query(
        &self,
        project_root: &Path,
        command: String,
        args: Vec<String>,
        max_message_bytes: usize,
    ) -> Result<String, &'static str> {
        let root = resolve_project_root(project_root);
        let max_output_bytes = self.max_output_chars.min(max_message_bytes);
        tokio::task::spawn_blocking(move || match command.as_str() {
            "worksheets" => {
                let graph = open_query_graph(&root).map_err(
                    |_| "This project has no built map yet. Run floorplan.scan and floorplan.build.",
                )?;
                worksheets::preview(graph, &args, max_output_bytes)
            }
            "cached-changes" if args.is_empty() => cached_changes::read(&root, max_output_bytes),
            _ => Err("Invalid floor plan arguments"),
        })
        .await
        .map_err(|_| "Could not read the built map.")?
    }

    /// Restore the architecture file a plan replaced, if the skill kept one.
    pub async fn undo_plan(&self, project_root: &Path) -> bool {
        let paths = self.paths(project_root);
        if stat_or_null(&paths.architecture_backup).await.is_none() {
            return false;
        }
        let Ok(backup) = tokio::fs::read(&paths.architecture_backup).await else {
            return false;
        };
        tokio::fs::write(&paths.architecture_file, backup)
            .await
            .is_ok()
    }

    pub fn read_flows(&self, project_root: &Path) -> Value {
        let paths = self.paths(project_root);
        read_json_sync(&paths.flows_file).unwrap_or_else(|| json!({ "flows": [] }))
    }

    pub async fn write_flows(&self, project_root: &Path, flows: &Value) -> std::io::Result<()> {
        let paths = self.paths(project_root);
        tokio::fs::create_dir_all(&paths.map_dir).await?;
        tokio::fs::write(&paths.flows_file, pretty_json(flows)).await
    }

    /// Health findings the user has hidden. The viewer keeps a bare list and
    /// matches records by `id`, so the whole list round-trips untouched.
    pub fn read_dismissed(&self, project_root: &Path) -> Vec<Value> {
        let paths = self.paths(project_root);
        read_json_sync(&paths.dismissed_file)
            .and_then(|value| value.get("dismissed").and_then(Value::as_array).cloned())
            .unwrap_or_default()
    }

    pub async fn write_dismissed(
        &self,
        project_root: &Path,
        dismissed: &[Value],
    ) -> std::io::Result<()> {
        let paths = self.paths(project_root);
        tokio::fs::create_dir_all(&paths.map_dir).await?;
        let payload = json!({ "dismissed": dismissed });
        tokio::fs::write(&paths.dismissed_file, pretty_json(&payload)).await
    }

    /// Path of the built map page, for open-in-new-tab and download actions.
    pub fn index_html_path(&self, project_root: &Path) -> Option<PathBuf> {
        let paths = self.paths(project_root);
        paths.index_file.is_file().then_some(paths.index_file)
    }

    /// A standalone copy of the map page: same viewer, same layout, only the
    /// parts the user picked, and a policy that lets it contact nothing so the
    /// file works from a mail attachment or a USB stick.
    pub async fn export_page(
        &self,
        project_root: &Path,
        include: &[String],
        extra_flows: &[Value],
    ) -> Option<ExportedPage> {
        let paths = self.paths(project_root);
        let html = tokio::fs::read_to_string(&paths.index_file).await.ok()?;
        let start = html.find(DATA_START)?;
        let end = html[start..]
            .find(";</script>")
            .map(|offset| start + offset)?;

        let mut data: serde_json::Map<String, Value> =
            serde_json::from_str(html.get(start + DATA_START.len()..end)?).ok()?;
        let keep: Vec<&str> = include
            .iter()
            .map(String::as_str)
            .filter(|part| EXPORT_PARTS.contains(part))
            .collect();

        let mut flows: Vec<Value> = data
            .get("flows")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if keep.contains(&"flows") {
            flows.extend(extra_flows.iter().cloned());
            data.insert("flows".into(), Value::Array(flows));
        } else {
            data.remove("flows");
        }
        if !keep.contains(&"notes") {
            data.remove("notes");
        }
        if !keep.contains(&"recent") {
            data.remove("recent");
        }
        if keep.contains(&"health") {
            if let Some(health) = data.get_mut("health").and_then(Value::as_object_mut) {
                let root = paths.root.clone();
                let file = paths.dismissed_file.clone();
                let dismissals = tokio::task::spawn_blocking(move || {
                    export_health::read_dismissals(&root, &file)
                })
                .await
                .ok()
                .and_then(Result::ok)
                .unwrap_or_default();
                export_health::apply_dismissals(health, dismissals);
            }
        } else {
            data.remove("health");
        }

        let mut meta = match data.remove("meta") {
            Some(Value::Object(meta)) => meta,
            _ => serde_json::Map::new(),
        };
        meta.insert("root".into(), Value::Null);
        meta.insert("exported".into(), Value::String(iso8601(SystemTime::now())));
        if let Some(Value::Array(repos)) = meta.get("repos").cloned() {
            // A shared file must not carry the remote it came from.
            let scrubbed = repos
                .into_iter()
                .map(|repo| match repo {
                    Value::Object(mut repo) => {
                        repo.remove("remote");
                        Value::Object(repo)
                    }
                    other => other,
                })
                .collect();
            meta.insert("repos".into(), Value::Array(scrubbed));
        }
        data.insert("meta".into(), Value::Object(meta));

        let exported = format!(
            "{}{DATA_START}{}{}",
            &html[..start],
            script_json(&Value::Object(data)),
            &html[end..]
        );
        let name = paths
            .root
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "floorplan".to_string());
        Some(ExportedPage {
            html: with_export_policy(&exported),
            file_name: format!("{name}-map.html"),
        })
    }
}

fn open_query_graph(root: &Path) -> io::Result<std::fs::File> {
    ScopedFileRoot::open(root)?.open_regular(&Path::new(FLOORPLAN_DIR).join("graph.json"))
}

/// `path.resolve`: relative roots come from the process's working directory.
pub fn resolve_project_root(project_root: &Path) -> PathBuf {
    let absolute = if project_root.is_absolute() {
        project_root.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("/"))
            .join(project_root)
    };
    let mut clean = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                clean.pop();
            }
            other => clean.push(other.as_os_str()),
        }
    }
    clean
}

/// `new Date(...).toISOString()` for a file's modification time.
pub fn iso8601(time: SystemTime) -> String {
    let elapsed = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    let millis = elapsed.as_millis() as u64;
    let seconds = millis / 1000;
    let millis_part = millis % 1000;
    let days = (seconds / 86_400) as i64;
    let clock = seconds % 86_400;
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{millis_part:03}Z",
        clock / 3600,
        (clock % 3600) / 60,
        clock % 60
    )
}

/// Howard Hinnant's days-to-civil conversion, valid for the whole epoch range.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = if m <= 2 { y + 1 } else { y };
    (y, m, d)
}

/// JSON for inside a `<script>` block: same value, nothing the parser acts on.
pub fn script_json(value: &Value) -> String {
    let raw = serde_json::to_string(value).unwrap_or_else(|_| "null".to_string());
    let mut out = String::with_capacity(raw.len());
    for character in raw.chars() {
        match character {
            '<' => out.push_str("\\u003c"),
            '>' => out.push_str("\\u003e"),
            '&' => out.push_str("\\u0026"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            other => out.push(other),
        }
    }
    out
}

/// The page's Content-Security-Policy is a list of hashes of its own inline
/// scripts, so re-serialising the data changes that script's hash. Recompute
/// the list, and cut the page off from the network: an exported copy talks to
/// nothing.
pub fn with_export_policy(html: &str) -> String {
    let stripped = strip_policy_tags(html);
    let hashes = export_scripts::inline_script_hashes(&stripped);
    let script_src = if hashes.is_empty() {
        "'none'".to_string()
    } else {
        hashes.join(" ")
    };
    let content = [
        "default-src 'none'".to_string(),
        format!("script-src {script_src}"),
        "style-src 'unsafe-inline'".into(),
        "img-src data:".into(),
        "font-src data:".into(),
        "connect-src 'none'".into(),
        "worker-src blob:".into(),
        "base-uri 'none'".into(),
        "form-action 'none'".into(),
    ]
    .join("; ");
    let tag = format!(
        "<meta http-equiv=\"Content-Security-Policy\" data-floorplan-policy=\"export\" content=\"{content}\">"
    );

    let charset = "<meta charset=\"utf-8\">";
    if let Some(start) = find_ci(&stripped, charset, 0) {
        let mut end = start + charset.len();
        if stripped[end..].starts_with('\n') {
            end += 1;
        }
        return format!("{}{tag}\n{}", &stripped[..end], &stripped[end..]);
    }
    if let Some(start) = find_ci(&stripped, "<head", 0)
        && let Some(offset) = stripped[start..].find('>')
    {
        let end = start + offset + 1;
        return format!("{}\n{tag}\n{}", &stripped[..end], &stripped[end..]);
    }
    format!("{tag}\n{stripped}")
}

fn strip_policy_tags(html: &str) -> String {
    const NEEDLE: &str = "<meta http-equiv=\"Content-Security-Policy\" data-floorplan-policy=\"";
    let mut out = String::with_capacity(html.len());
    let mut cursor = 0usize;
    while let Some(start) = html[cursor..].find(NEEDLE).map(|offset| cursor + offset) {
        out.push_str(&html[cursor..start]);
        match html[start..].find('>') {
            Some(offset) => {
                let mut end = start + offset + 1;
                if html[end..].starts_with('\n') {
                    end += 1;
                }
                cursor = end;
            }
            None => {
                cursor = html.len();
                break;
            }
        }
    }
    out.push_str(&html[cursor..]);
    out
}

fn find_ci(haystack: &str, needle: &str, from: usize) -> Option<usize> {
    if from > haystack.len() {
        return None;
    }
    haystack[from..]
        .to_ascii_lowercase()
        .find(&needle.to_ascii_lowercase())
        .map(|offset| from + offset)
}

fn page_shim(
    base: &str,
    token: &str,
    model: &str,
    project_root: &str,
    theme: Option<&str>,
) -> String {
    let auth = if token.is_empty() {
        String::new()
    } else {
        format!("Bearer {token}")
    };
    let template = r#"<script>(function(){
  // Inside Jait's Architecture tab the viewer wears Jait's theme (see
  // assets/jait-embed.css); standalone it keeps its own.
  var embedTheme = __THEME__;
  document.documentElement.classList.add("jait-embed");
  document.documentElement.setAttribute(
    "data-jait-theme",
    embedTheme === "light" || embedTheme === "dark"
      ? embedTheme
      : window.matchMedia("(prefers-color-scheme: light)").matches ? "light" : "dark",
  );
  var base = __BASE__;
  var auth = __AUTH__;
  // The viewer keys its "ask" bar off FLOORPLAN_SERVER.cli: setting cli makes
  // it stream questions to our /api/ask instead of looking for the Claude app.
  window.FLOORPLAN_SERVER = Object.assign({}, window.FLOORPLAN_SERVER || {}, {
    apiBase: base,
    engine: "jait",
    cli: true,
    change: false,
    model: __MODEL__,
    token: __TOKEN__,
  });
  var projectRoot = __ROOT__;
  // The viewer builds its own /api URLs without a project, so every rewritten
  // call has to carry the project it belongs to.
  function withProject(url) {
    if (!projectRoot) return url;
    if (/[?&]projectRoot=/.test(url)) return url;
    return url + (url.indexOf("?") >= 0 ? "&" : "?") + "projectRoot=" + encodeURIComponent(projectRoot);
  }
  function prefix(url) {
    if (typeof url !== "string") return url;
    if (url.indexOf("/api/") === 0 && url.indexOf(base + "/") !== 0) return base + withProject(url);
    return url;
  }
  function withAuth(init) {
    var next = Object.assign({}, init || {});
    next.headers = Object.assign({}, next.headers || {});
    if (auth) {
      if (next.headers instanceof Headers) next.headers.set("authorization", auth);
      else next.headers.authorization = auth;
    }
    return next;
  }
  var nativeFetch = window.fetch ? window.fetch.bind(window) : null;
  if (nativeFetch) {
    window.fetch = function(input, init) {
      if (typeof input === "string") {
        var url = prefix(input);
        var sameOriginApi = url.indexOf(base + "/") === 0;
        return nativeFetch(url, sameOriginApi ? withAuth(init) : init);
      }
      return nativeFetch(input, init);
    };
  }
  var NativeEventSource = window.EventSource;
  if (NativeEventSource) {
    window.EventSource = function(url, config) {
      return new NativeEventSource(prefix(url), config);
    };
    window.EventSource.prototype = NativeEventSource.prototype;
  }
  if (navigator.sendBeacon) {
    var nativeBeacon = navigator.sendBeacon.bind(navigator);
    navigator.sendBeacon = function(url, data) { return nativeBeacon(prefix(url), data); };
  }
})();</script>"#;
    template
        .replace("__BASE__", &js_string(base))
        .replace("__AUTH__", &js_string(&auth))
        .replace("__MODEL__", &js_string(model))
        .replace("__TOKEN__", &js_string(token))
        .replace("__ROOT__", &js_string(project_root))
        .replace("__THEME__", &js_string(theme.unwrap_or("")))
}

fn js_string(value: &str) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "\"\"".to_string())
}

fn pretty_json(value: &Value) -> String {
    format!(
        "{}\n",
        serde_json::to_string_pretty(value).unwrap_or_else(|_| "null".to_string())
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ClaudeNotePolicy {
    Allow,
    OptedOut,
    Unreadable,
}

fn claude_note_policy(root: &Path) -> ClaudeNotePolicy {
    const OPT_OUT: &[u8] = b"<!-- floorplan:off -->";
    let Ok(root) = ScopedFileRoot::open_canonical(root) else {
        return ClaudeNotePolicy::Unreadable;
    };
    match root.read(Path::new("CLAUDE.local.md")) {
        Ok(note) if note.windows(OPT_OUT.len()).any(|part| part == OPT_OUT) => {
            ClaudeNotePolicy::OptedOut
        }
        Ok(_) => ClaudeNotePolicy::Allow,
        Err(error) if error.kind() == io::ErrorKind::NotFound => ClaudeNotePolicy::Allow,
        Err(_) => ClaudeNotePolicy::Unreadable,
    }
}

fn restore_claude_opt_out_report(output: &mut String, max_chars: usize) {
    // The builder reports its agent, blueprint and unattended decisions just
    // above the Git line. Preserve those reports and any truncated output.
    let Some((before_git, after_git)) = output.rsplit_once("\nGIT  ") else {
        return;
    };
    let last_line = before_git.lines().next_back().unwrap_or_default();
    if !after_git.contains("\n\n✓ wrote ")
        || ["AGENT  ", "BLUEPRINT  ", "CLAUDE.LOCAL.MD  "]
            .iter()
            .any(|prefix| last_line.starts_with(prefix))
    {
        return;
    }
    output.insert_str(before_git.len(), "\nCLAUDE.LOCAL.MD  skipped (opted out)");
    *output = truncate_chars(std::mem::take(output), max_chars);
}

fn build_args(claude_md: bool) -> Vec<String> {
    if claude_md {
        vec!["--claude-md".into()]
    } else {
        Vec::new()
    }
}

fn read_json_with_optional_bom<T: DeserializeOwned>(mut reader: impl Read) -> io::Result<T> {
    const UTF8_BOM: &[u8] = b"\xef\xbb\xbf";
    let mut prefix = Vec::with_capacity(UTF8_BOM.len());
    reader
        .by_ref()
        .take(UTF8_BOM.len() as u64)
        .read_to_end(&mut prefix)?;
    let prefix = prefix.strip_prefix(UTF8_BOM).unwrap_or(&prefix);
    Ok(serde_json::from_reader(Read::chain(prefix, reader))?)
}

fn truncate_chars(value: String, max: usize) -> String {
    if value.chars().count() <= max {
        return value;
    }
    value.chars().take(max).collect()
}

async fn read_capped<R>(reader: &mut R, max: usize) -> String
where
    R: AsyncRead + Unpin,
{
    let mut collected = String::new();
    let mut buffer = [0u8; 8192];
    loop {
        match reader.read(&mut buffer).await {
            Ok(0) => return collected,
            Ok(read) => {
                if collected.len() < max {
                    collected.push_str(&String::from_utf8_lossy(&buffer[..read]));
                }
            }
            Err(_) => return collected,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct FileStat {
    size: u64,
    modified: SystemTime,
}

async fn stat_or_null(path: &Path) -> Option<FileStat> {
    let meta = tokio::fs::metadata(path).await.ok()?;
    if !meta.is_file() {
        return None;
    }
    Some(FileStat {
        size: meta.len(),
        modified: meta.modified().unwrap_or(UNIX_EPOCH),
    })
}

fn read_json_sync(path: &Path) -> Option<Value> {
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_project(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("jait-floorplan-{tag}-{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn service() -> FloorplanService {
        FloorplanService::new("/nonexistent/skills/floorplan")
    }

    #[test]
    fn paths_live_under_the_project_map_dir() {
        let project = Path::new("/tmp/demo");
        let paths = service().paths(project);
        assert_eq!(paths.root, PathBuf::from("/tmp/demo"));
        assert_eq!(paths.map_dir, PathBuf::from("/tmp/demo/floorplan"));
        assert_eq!(
            paths.scan_file,
            PathBuf::from("/tmp/demo/floorplan/.cache/scan.json")
        );
        assert_eq!(
            paths.index_file,
            PathBuf::from("/tmp/demo/floorplan/index.html")
        );
        assert_eq!(
            paths.dismissed_file,
            PathBuf::from("/tmp/demo/floorplan/health-dismissed.json")
        );
    }

    #[test]
    fn relative_roots_resolve_against_the_working_directory() {
        let cwd = std::env::current_dir().unwrap();
        assert_eq!(resolve_project_root(Path::new("demo")), cwd.join("demo"));
        assert_eq!(
            resolve_project_root(Path::new("demo/../other")),
            cwd.join("other")
        );
    }

    #[test]
    fn timestamps_use_the_iso_shape_the_viewer_parses() {
        assert_eq!(iso8601(UNIX_EPOCH), "1970-01-01T00:00:00.000Z");
        assert_eq!(
            iso8601(UNIX_EPOCH + Duration::from_millis(1_700_000_000_123)),
            "2023-11-14T22:13:20.123Z"
        );
    }

    #[test]
    fn script_json_escapes_everything_a_parser_reacts_to() {
        let value = json!({ "note": "</script><b>&\u{2028}" });
        let encoded = script_json(&value);
        assert!(!encoded.contains('<'));
        assert!(!encoded.contains('>'));
        assert!(!encoded.contains('&'));
        assert!(encoded.contains("\\u003c"));
        assert!(encoded.contains("\\u2028"));
        assert_eq!(serde_json::from_str::<Value>(&encoded).unwrap(), value);
    }

    #[tokio::test]
    async fn lookup_reads_the_owned_graph_with_the_bundled_command() {
        let project = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/floorplan-query-tests")
            .join(uuid::Uuid::new_v4().to_string());
        let paths = service().paths(&project);
        std::fs::create_dir_all(&paths.map_dir).unwrap();
        let service = service().with_node_bin("node");
        assert_eq!(service.query(&paths.root, "overview", &[]).await, "");
        let graph = json!({
            "project": {"name": "Fixture map"},
            "nodes": [{"id": "gateway", "label": "Gateway", "kind": "subsystem"}],
            "files": [],
            "links": []
        });
        std::fs::write(&paths.graph_file, graph.to_string()).unwrap();
        std::fs::write(
            paths.map_dir.join("query.mjs"),
            "// A generated viewer asset.\n",
        )
        .unwrap();
        let output = service.query(&paths.root, "overview", &[]).await;
        std::fs::remove_dir_all(&paths.root).unwrap();
        let view: Value =
            serde_json::from_str(&output).unwrap_or_else(|_| panic!("Invalid overview: {output}"));
        assert_eq!(view["project"], "Fixture map");
        assert_eq!(view["systems"][0]["id"], "n:gateway");
        assert_eq!(view["counts"], json!({"files": 0, "endpoints": 0}));
    }

    #[tokio::test]
    async fn an_unbuilt_project_reports_empty_counts() {
        let project = temp_project("status");
        let status = service().status(&project).await;
        assert_eq!(status["projectRoot"], json!(project.to_string_lossy()));
        assert_eq!(status["hasScan"], json!(false));
        assert_eq!(status["hasMap"], json!(false));
        assert_eq!(status["needsArchitecture"], json!(false));
        assert_eq!(status["sizeBytes"], json!(0));
        assert_eq!(status["counts"]["files"], json!(0));
        assert_eq!(status["title"], Value::Null);
        std::fs::remove_dir_all(&project).ok();
    }

    #[tokio::test]
    async fn a_scan_without_architecture_asks_for_one() {
        let project = temp_project("scan");
        let paths = service().paths(&project);
        std::fs::create_dir_all(paths.scan_file.parent().unwrap()).unwrap();
        std::fs::write(
            &paths.scan_file,
            serde_json::to_string(&json!({
                "generatedAt": "2024-01-01T00:00:00.000Z",
                "files": [1, 2, 3],
                "edges": [1],
                "routes": [1, 2],
            }))
            .unwrap(),
        )
        .unwrap();

        let status = service().status(&project).await;
        assert_eq!(status["hasScan"], json!(true));
        assert_eq!(status["scanAt"], json!("2024-01-01T00:00:00.000Z"));
        assert_eq!(status["needsArchitecture"], json!(true));
        assert_eq!(status["counts"]["files"], json!(3));
        assert_eq!(status["counts"]["endpoints"], json!(2));
        std::fs::remove_dir_all(&project).ok();
    }

    #[tokio::test]
    async fn a_built_map_reports_its_shape_and_size() {
        let project = temp_project("built");
        let paths = service().paths(&project);
        std::fs::create_dir_all(&paths.map_dir).unwrap();
        std::fs::write(
            &paths.graph_file,
            serde_json::to_string(&json!({
                "generatedAt": "2024-02-02T00:00:00.000Z",
                "subsystems": [1, 2],
                "modules": [1, 2, 3],
                "risks": [1],
            }))
            .unwrap(),
        )
        .unwrap();
        std::fs::write(
            &paths.architecture_file,
            serde_json::to_string(&json!({
                "title": "Demo",
                "description": "A demo project",
                "subsystems": [1],
                "modules": [1, 2],
            }))
            .unwrap(),
        )
        .unwrap();
        std::fs::write(&paths.index_file, "<html></html>").unwrap();

        let status = service().status(&project).await;
        assert_eq!(status["hasMap"], json!(true));
        assert_eq!(status["title"], json!("Demo"));
        assert_eq!(status["description"], json!("A demo project"));
        assert_eq!(status["builtAt"], json!("2024-02-02T00:00:00.000Z"));
        assert_eq!(status["counts"]["subsystems"], json!(2));
        assert_eq!(status["counts"]["modules"], json!(3));
        assert_eq!(status["counts"]["risks"], json!(1));
        assert_eq!(status["sizeBytes"], json!(13));
        std::fs::remove_dir_all(&project).ok();
    }

    #[tokio::test]
    async fn page_html_needs_a_built_page_and_points_it_here() {
        let project = temp_project("page");
        assert!(
            service()
                .page_html(&project, "/api/floorplan", "tok", "Jait", Some("dark"))
                .await
                .is_none()
        );

        let paths = service().paths(&project);
        std::fs::create_dir_all(&paths.map_dir).unwrap();
        std::fs::write(
            &paths.index_file,
            "<html><head><title>x</title></head></html>",
        )
        .unwrap();
        let html = service()
            .page_html(&project, "/api/floorplan/", "tok", "Jait", Some("dark"))
            .await
            .unwrap();
        assert!(html.contains("window.FLOORPLAN_SERVER"));
        // The embed wears Jait's theme: stylesheet inlined, class + theme set by the shim.
        assert!(html.contains("<style id=\"jait-floorplan-embed\">"));
        assert!(html.contains("html.jait-embed[data-jait-theme=\"dark\"]"));
        assert!(html.contains("html.jait-embed #ask { display: none; }"));
        assert!(html.contains("html.jait-embed #stage { background-image: none; }"));
        assert!(html.contains("classList.add(\"jait-embed\")"));
        assert!(html.contains("var embedTheme = \"dark\";"));
        assert!(html.contains("var base = \"/api/floorplan\";"));
        assert!(html.contains("var auth = \"Bearer tok\";"));
        assert!(html.contains(&format!(
            "var projectRoot = {};",
            js_string(&project.to_string_lossy())
        )));
        // The shim lands inside <head>, before the page's own content.
        let head = html.find("</head>").unwrap();
        assert!(html.find("window.FLOORPLAN_SERVER").unwrap() < head);
        std::fs::remove_dir_all(&project).ok();
    }

    #[tokio::test]
    async fn flows_and_dismissals_round_trip() {
        let project = temp_project("stores");
        let service = service();
        assert_eq!(service.read_flows(&project), json!({ "flows": [] }));
        assert!(service.read_dismissed(&project).is_empty());

        let flows = json!({ "flows": [{ "id": "f1", "steps": [] }] });
        service.write_flows(&project, &flows).await.unwrap();
        assert_eq!(service.read_flows(&project), flows);

        let dismissed = vec![json!({ "id": "h1", "at": "2024-01-01T00:00:00.000Z" })];
        service.write_dismissed(&project, &dismissed).await.unwrap();
        assert_eq!(service.read_dismissed(&project), dismissed);
        std::fs::remove_dir_all(&project).ok();
    }

    #[tokio::test]
    async fn undo_restores_a_kept_architecture_file() {
        let project = temp_project("undo");
        let service = service();
        assert!(!service.undo_plan(&project).await);

        let paths = service.paths(&project);
        std::fs::create_dir_all(paths.architecture_backup.parent().unwrap()).unwrap();
        std::fs::write(&paths.architecture_file, "{\"title\":\"new\"}").unwrap();
        std::fs::write(&paths.architecture_backup, "{\"title\":\"old\"}").unwrap();
        assert!(service.undo_plan(&project).await);
        assert_eq!(
            std::fs::read_to_string(&paths.architecture_file).unwrap(),
            "{\"title\":\"old\"}"
        );
        std::fs::remove_dir_all(&project).ok();
    }

    fn map_page(data: &str) -> String {
        format!(
            "<html><head><meta charset=\"utf-8\">\n<meta http-equiv=\"Content-Security-Policy\" data-floorplan-policy=\"view\" content=\"default-src 'none'\">\n</head><body><script>window.FLOORPLAN = {data};</script></body></html>"
        )
    }

    #[tokio::test]
    async fn exports_keep_only_the_chosen_parts() {
        let project = temp_project("export");
        let service = service();
        let paths = service.paths(&project);
        std::fs::create_dir_all(&paths.map_dir).unwrap();
        std::fs::write(
            &paths.index_file,
            map_page(&script_json(&json!({
                "flows": [{ "id": "saved" }],
                "notes": { "a": 1 },
                "recent": [1],
                "health": { "findings": [] },
                "meta": { "root": "/secret", "repos": [{ "name": "r", "remote": "git@x" }] },
            }))),
        )
        .unwrap();

        let page = service
            .export_page(&project, &["flows".into()], &[json!({ "id": "extra" })])
            .await
            .unwrap();
        assert_eq!(
            page.file_name,
            format!(
                "{}-map.html",
                project.file_name().unwrap().to_string_lossy()
            )
        );
        assert!(
            !page
                .html
                .contains("Content-Security-Policy\" data-floorplan-policy=\"view\"")
        );
        assert!(page.html.contains("data-floorplan-policy=\"export\""));
        assert!(page.html.contains("connect-src 'none'"));
        let start = page.html.find(DATA_START).unwrap() + DATA_START.len();
        let end = page.html[start..].find(";</script>").unwrap() + start;
        let data: Value = serde_json::from_str(&page.html[start..end]).unwrap();
        assert_eq!(data["flows"].as_array().unwrap().len(), 2);
        assert!(data.get("notes").is_none());
        assert!(data.get("recent").is_none());
        assert!(data.get("health").is_none());
        assert_eq!(data["meta"]["root"], Value::Null);
        assert!(data["meta"]["exports"].is_null());
        assert!(data["meta"]["repos"][0].get("remote").is_none());
        std::fs::remove_dir_all(&project).ok();
    }

    #[tokio::test]
    async fn export_declines_a_page_without_map_data() {
        let project = temp_project("export-empty");
        let service = service();
        let paths = service.paths(&project);
        std::fs::create_dir_all(&paths.map_dir).unwrap();
        assert!(service.export_page(&project, &[], &[]).await.is_none());
        std::fs::write(&paths.index_file, "<html></html>").unwrap();
        assert!(service.export_page(&project, &[], &[]).await.is_none());
        std::fs::remove_dir_all(&project).ok();
    }

    #[test]
    fn export_policy_hashes_each_inline_script() {
        let html = "<html><head><meta charset=\"utf-8\">\n</head><body>\
<script>var a = 1;</script><script src=\"x.js\"></script><script>var b = 2;</script>\
</body></html>";
        let exported = with_export_policy(html);
        let tag = exported
            .split("content=\"")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap();
        let hashes: Vec<&str> = tag.matches("'sha256-").collect();
        assert_eq!(hashes.len(), 2, "one hash per inline script, none for src");
        assert!(tag.contains("connect-src 'none'"));
        assert!(
            exported
                .contains("<meta charset=\"utf-8\">\n<meta http-equiv=\"Content-Security-Policy\"")
        );
    }

    #[test]
    fn inline_scripts_normalise_lone_carriage_returns() {
        // The browser normalises line endings before hashing, while export retains the HTML.
        let crlf = with_export_policy("<html><body><script>a\r\nb</script></body></html>");
        let cr = with_export_policy("<html><body><script>a\rb</script></body></html>");
        let lf = with_export_policy("<html><body><script>a\nb</script></body></html>");
        let policy = lf.lines().next().unwrap();
        assert!(cr.starts_with(policy));
        assert!(crlf.starts_with(policy));
        assert!(cr.ends_with("<script>a\rb</script></body></html>"));
        assert!(crlf.ends_with("<script>a\r\nb</script></body></html>"));
    }

    #[test]
    fn export_policy_falls_back_when_there_is_no_charset() {
        let exported = with_export_policy("<html><head></head></html>");
        assert!(exported.contains("<head>\n<meta http-equiv=\"Content-Security-Policy\""));
        let bare = with_export_policy("just text");
        assert!(bare.starts_with("<meta http-equiv=\"Content-Security-Policy\""));
    }

    #[test]
    fn script_src_attributes_are_recognised() {
        let hashes = export_scripts::inline_script_hashes;
        assert!(hashes(r#"<script src="x.js">outside</script>"#).is_empty());
        assert!(hashes("<script src=x.js>outside</script>").is_empty());
        assert!(hashes("<script src>outside</script>").is_empty());
        let inline = hashes("<script>inside</script>");
        assert_eq!(inline.len(), 1);
        assert_eq!(
            hashes(r#"<script type="module" data-src = "x">inside</script>"#),
            inline
        );
        assert_eq!(hashes(r#"<script type="module">inside</script>"#), inline);
    }

    #[test]
    fn export_policy_hashes_only_html_script_elements() {
        let inline = "<script>const first = 'one';</script><script>const second = 'two';</script>";
        let html = format!(
            "<p>İstanbul</p><!-- <script>comment</script> -->\
             <style>.example::before {{ content: '<script>style</script>' }}</style>\
             <title><script>title</script></title>\
             <textarea><script>textarea</script></textarea>\
             <script-note>element text</script-note>\
             {inline}<script>const first = 'one';</script>"
        );
        let expected = with_export_policy(inline);
        let actual = with_export_policy(&html);
        assert_eq!(actual.lines().next(), expected.lines().next());
        assert!(actual.ends_with(&html));
    }

    #[tokio::test]
    async fn export_policy_hashes_inline_text_after_quoted_attribute() {
        let project = temp_project("export-quoted-attribute");
        let service = service();
        let paths = service.paths(&project);
        std::fs::create_dir_all(&paths.map_dir).unwrap();
        let script = r#"<script type="text/javascript" data-note="left > right">const marker = "inside";</script>"#;
        let html = map_page("{}").replace("</body>", &format!("{script}</body>"));
        std::fs::write(&paths.index_file, html).unwrap();

        let page = service.export_page(&project, &[], &[]).await.unwrap();
        let policy = page
            .html
            .lines()
            .find(|line| line.contains("data-floorplan-policy=\"export\""))
            .unwrap();
        assert!(policy.contains("'sha256-bVKgtyX1kqnSCy7VjNINxDr8b1zaNc0OOsaiVqBwHp0='"));
        assert_eq!(policy.matches("'sha256-").count(), 2);
        assert!(policy.contains("connect-src 'none'"));
        assert!(page.html.contains(script));
        std::fs::remove_dir_all(&project).unwrap();
    }

    #[test]
    fn export_policy_hashes_complete_escaped_script_text() {
        let html = "<script><!-- <script>first marker</script> second marker --></SCRIPT >\
                    <script>third marker</script>";
        assert_eq!(
            export_scripts::inline_script_hashes(html),
            [
                "'sha256-zicnjCNfxwaxAvVmLVshVRkdaTuDp4w2jxbXa588sWU='",
                "'sha256-B9TzkS/jyuhEy54fByRERuSoXXZoNnqqbyR3w6vfKQ0='",
            ]
        );
    }
}
