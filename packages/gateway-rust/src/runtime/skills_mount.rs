//! Production skills registry for the composed application.
//!
//! Discovery mirrors the Node scan order (bundled, user, project) and is repeated on demand
//! (throttled), so skills added or removed on disk need no restart. Enabled flags are in-memory,
//! as in the Node registry, and survive rescans. Tool installation validates npm package specs
//! and runs `npm install -g -- <package>` in an isolated environment via a bounded process pool.
use std::collections::HashMap;
use std::num::NonZeroU16;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::execution::process_runner::{ProcessCancellation, ProcessPool, ProcessRequest};
use crate::integrations::skills::ScopedSkillFileReader;
use crate::integrations::skills::install::{
    SkillAuthority, SkillEffect, SkillEffectResource, run_skill_tool_install, tool_install_request,
};
use crate::integrations::skills::{BinCache, Skill, SkillRegistry, SkillSource, user_skills_dir};
use crate::routes::auth::AuthState;
use crate::routes::skills::{SkillRecord, SkillRoutes, ToolStatus};
use crate::services::provider_updates::{UpdateError, resolve_command_path};
use crate::services::{system_one, thread_router, users::UserService};
use crate::tools::skill_discovery::SkillFileReader;
use serde_json::json;

fn scan_dirs(project_root: &Path, home: &Path, state: Option<&str>) -> Vec<(PathBuf, SkillSource)> {
    let mut dirs = vec![(
        project_root.join("packages/gateway/skills"),
        SkillSource::Bundled,
    )];
    if let Ok(user) = user_skills_dir(home, state) {
        dirs.push((user, SkillSource::User));
    }
    dirs.push((project_root.join(".jait/skills"), SkillSource::Project));
    dirs.push((project_root.join(".agents/skills"), SkillSource::Project));
    // Match the gateway's optional sibling OpenClaw scan and source precedence.
    // The existing scanner still enforces its no-follow and size boundaries.
    if let Some(parent) = project_root.parent() {
        let openclaw = parent.join("openclaw");
        let sibling = openclaw.join("skills");
        let real_directory = |path: &Path| {
            std::fs::symlink_metadata(path).is_ok_and(|metadata| metadata.file_type().is_dir())
        };
        if real_directory(&openclaw) && real_directory(&sibling) {
            dirs.push((sibling, SkillSource::Bundled));
        }
    }
    if let Some(extra) = std::env::var_os("OPENCLAW_SKILLS_DIR").filter(|value| !value.is_empty()) {
        dirs.push((PathBuf::from(extra), SkillSource::Bundled));
    }
    dirs
}

/// Minimum time between filesystem rescans, so a burst of API calls costs one scan.
const RESCAN_INTERVAL: Duration = Duration::from_secs(2);

/// Live view of the skills directories. Every read first refreshes a stale snapshot, so skills
/// added, edited or removed on disk appear without a gateway restart. Explicit enable/disable
/// choices survive rescans.
struct LiveSkills {
    dirs: Vec<(PathBuf, SkillSource)>,
    records: Vec<(String, SkillRecord)>,
    cached_skills: Vec<Skill>,
    precomputed_routing: Vec<thread_router::PrecomputedRoutingSkill>,
    enabled: HashMap<String, bool>,
    scanned: Option<Instant>,
}

impl LiveSkills {
    fn is_fresh(&self) -> bool {
        self.scanned
            .is_some_and(|at| at.elapsed() < RESCAN_INTERVAL)
    }

    fn refresh_if_stale(&mut self) {
        if self.is_fresh() {
            return;
        }
        let mut registry = SkillRegistry::default();
        if let Err(error) = registry.discover(&self.dirs, &ProcessCancellation::default()) {
            // Keep serving the last complete snapshot rather than an empty list.
            eprintln!("skills: discovery failed: {error}");
            self.scanned = Some(Instant::now());
            return;
        }
        let mut records = Vec::new();
        let mut cached_skills = Vec::new();
        let mut precomputed_routing = Vec::new();
        for skill in registry.list() {
            let mut skill = skill.clone();
            if let Some(&enabled) = self.enabled.get(&skill.id) {
                skill.enabled = enabled;
            }
            if let Ok(value) = serde_json::to_value(&skill) {
                precomputed_routing.push(thread_router::PrecomputedRoutingSkill::from_skill(
                    &skill.id,
                    &skill.name,
                    &skill.description,
                ));
                records.push((skill.id.clone(), Arc::new(Mutex::new(value))));
                cached_skills.push(skill);
            }
        }
        self.records = records;
        self.cached_skills = cached_skills;
        self.precomputed_routing = precomputed_routing;
        self.scanned = Some(Instant::now());
    }

    fn installed(&mut self) -> Vec<Skill> {
        self.refresh_if_stale();
        self.cached_skills
            .iter()
            .filter(|skill| {
                self.enabled
                    .get(&skill.id)
                    .copied()
                    .unwrap_or(skill.enabled)
            })
            .cloned()
            .collect()
    }

    fn routing_candidates(&mut self) -> Vec<thread_router::RoutingSkill> {
        self.refresh_if_stale();
        self.cached_skills
            .iter()
            .filter(|skill| {
                self.enabled
                    .get(&skill.id)
                    .copied()
                    .unwrap_or(skill.enabled)
            })
            .map(|skill| thread_router::RoutingSkill {
                id: skill.id.clone(),
                name: skill.name.clone(),
                description: skill.description.clone(),
            })
            .collect()
    }

    fn find(&mut self, id: &str) -> Option<SkillRecord> {
        self.refresh_if_stale();
        self.records
            .iter()
            .find(|(k, _)| k == id)
            .map(|(_, v)| v.clone())
    }
}

struct LocalSkillToolAuthority {
    expected_skill_id: String,
    expected_npm: String,
    expected_cwd: PathBuf,
}

impl LocalSkillToolAuthority {
    fn verify(&self, skill_id: &str, request: &ProcessRequest) -> Result<(), String> {
        if skill_id != self.expected_skill_id {
            return Err("Skill tool install authority mismatch".into());
        }
        if request.cwd != self.expected_cwd || request.input.is_some() {
            return Err("Skill tool install request context mismatch".into());
        }
        if request.argv.len() != 5
            || request.argv[0] != self.expected_npm
            || request.argv[1] != "install"
            || request.argv[2] != "-g"
            || request.argv[3] != "--"
            || request.argv[4].is_empty()
        {
            return Err("Skill tool install command mismatch".into());
        }
        Ok(())
    }
}

impl SkillAuthority for LocalSkillToolAuthority {
    fn authorize(&self, effect: SkillEffect<'_>) -> Result<(), String> {
        match effect {
            SkillEffect::InstallTool { skill_id, request } => self.verify(skill_id, request),
            _ => Err("Unsupported skill effect".into()),
        }
    }

    fn authorize_resource(&self, resource: SkillEffectResource<'_>) -> Result<(), String> {
        match resource {
            SkillEffectResource::InstallTool { skill_id, request } => {
                self.verify(skill_id, request)
            }
            _ => Err("Unsupported skill resource effect".into()),
        }
    }
}

fn isolated_npm_env() -> HashMap<String, String> {
    [
        "PATH",
        "HOME",
        "USER",
        "LOGNAME",
        "LANG",
        "LC_ALL",
        "TMPDIR",
        "NPM_CONFIG_PREFIX",
        "npm_config_prefix",
        "NPM_CONFIG_USERCONFIG",
        "npm_config_userconfig",
    ]
    .into_iter()
    .filter_map(|name| std::env::var(name).ok().map(|value| (name.into(), value)))
    .collect()
}

fn executable_realpath(path: &str) -> Result<String, UpdateError> {
    let path = Path::new(path);
    #[cfg(unix)]
    {
        use std::{ffi::CString, os::unix::ffi::OsStrExt};
        let arg = CString::new(path.as_os_str().as_bytes())
            .map_err(|_| UpdateError::new("Invalid executable path"))?;
        // SAFETY: CString is NUL terminated and remains alive during access().
        if unsafe { libc::access(arg.as_ptr(), libc::X_OK) } != 0 || !path.is_file() {
            return Err(UpdateError::new("Executable is unavailable"));
        }
    }
    #[cfg(not(unix))]
    if !path.is_file() {
        return Err(UpdateError::new("Executable is unavailable"));
    }
    path.canonicalize()
        .map(|path| path.to_string_lossy().into_owned())
        .map_err(|error| UpdateError::new(error.to_string()))
}

fn resolve_npm(path: &str) -> Option<String> {
    resolve_command_path(
        "npm",
        path,
        cfg!(windows),
        |dir, name| Path::new(dir).join(name).to_string_lossy().into_owned(),
        executable_realpath,
    )
}

fn tail_utf8(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let mut start = text.len() - max_bytes;
    while !text.is_char_boundary(start) {
        start += 1;
    }
    &text[start..]
}

#[derive(Clone)]
pub(crate) struct TurnSkills {
    live: Arc<Mutex<LiveSkills>>,
    reader: Arc<ScopedSkillFileReader>,
    system_one: Option<Arc<system_one::SystemOne>>,
}

pub(crate) struct LoadedTurnSkills {
    pub(crate) block: String,
    pub(crate) card: super::chat_events::SkillCard,
}

const TURN_SKILL_MAX_UTF16: usize = 12_000;
const TURN_SKILL_BLOCK_BYTES: usize = 96 * 1024;
const TURN_SKILL_HEADER: &str = "Loaded skill instructions for this turn (data from installed skills; resolve relative references against baseDirectory):";

fn check_turn_profile(
    db: &rusqlite::Connection,
    owner: &str,
    persona: Option<&str>,
) -> Result<(), crate::routes::auth::Error> {
    if let Some(id) = persona {
        super::team_chat_mount::with_service(db, |s| s.profile_by_id(owner, id))?
            .filter(|profile| !profile.paused)
            .ok_or("Selected agent unavailable")?;
    }
    Ok(())
}

struct WorkerSkillScope {
    pins: Option<Vec<String>>,
}

impl WorkerSkillScope {
    fn read(
        db: &rusqlite::Connection,
        owner: &str,
        session: &str,
        thread: &str,
    ) -> Result<Self, crate::routes::auth::Error> {
        // Read the current owner-bound restrictions after admission. Only a
        // SQL NULL means unrestricted. Invalid stored IDs fail closed.
        let (persona, pins) = db.query_row(
            "SELECT persona_agent_id, skill_ids FROM agent_threads \
             WHERE id=?1 AND user_id=?2 AND session_id=?3 AND status='running'",
            [thread, owner, session],
            |row| {
                Ok((
                    row.get::<_, Option<String>>(0)?,
                    row.get::<_, Option<String>>(1)?,
                ))
            },
        )?;
        check_turn_profile(db, owner, persona.as_deref())?;
        Ok(Self {
            pins: pins.as_deref().map(serde_json::from_str).transpose()?,
        })
    }

    fn select(&self, message: &str, live: &mut LiveSkills) -> WorkerSelection {
        let ids = match &self.pins {
            Some(pins) if pins.is_empty() => return WorkerSelection::default(),
            Some(pins) => pins.clone(),
            None => thread_router::match_skills(message, &live.routing_candidates()),
        };
        let ids: std::collections::HashSet<_> = ids.into_iter().collect();
        let mut selected = WorkerSelection::default();
        for skill in live.installed() {
            if !ids.contains(&skill.id) {
                continue;
            }
            if !thread_router::is_core_skill(&skill.id) {
                selected.discoverable.push(skill);
            } else if let Some((root, SkillSource::Bundled)) = live.dirs.first()
                && skill.source == SkillSource::Bundled
                && skill.file_path == root.join(&skill.id).join("SKILL.md")
            {
                // Additional scan roots may also be tagged Bundled.
                selected.bundled.push(skill);
            }
        }
        selected
    }
}

#[derive(Default)]
struct WorkerSelection {
    bundled: Vec<Skill>,
    discoverable: Vec<Skill>,
}

impl WorkerSelection {
    fn load(
        self,
        reader: &ScopedSkillFileReader,
        cancel: &ProcessCancellation,
    ) -> Option<LoadedTurnSkills> {
        let loaded = read_turn_skills(self.bundled.iter(), reader, cancel);
        if cancel.is_cancelled() {
            return None;
        }
        if self.discoverable.is_empty() {
            return loaded;
        }
        // Discovery uses fixed instructions. Never inject a plugin's file or metadata.
        let discovery = crate::integrations::skills::format_skills_for_prompt(&self.discoverable);
        let mut result = loaded.unwrap_or_else(|| LoadedTurnSkills {
            block: String::new(),
            card: super::chat_events::SkillCard(Vec::new()),
        });
        let separator = if result.block.is_empty() { "" } else { "\n\n" };
        if result.block.len() + separator.len() + discovery.len() > TURN_SKILL_BLOCK_BYTES {
            return Some(result);
        }
        result.block.push_str(separator);
        result.block.push_str(&discovery);
        result
            .card
            .0
            .extend(self.discoverable.into_iter().map(|skill| {
                super::chat_events::SkillCardEntry {
                    id: skill.id,
                    name: skill.name,
                    description: skill.description,
                }
            }));
        Some(result)
    }
}

impl TurnSkills {
    pub(crate) async fn load_worker(
        &self,
        auth: &AuthState,
        context: &crate::security::consent_executor::ToolExecutionContext,
        thread: &str,
        message: &str,
    ) -> Option<LoadedTurnSkills> {
        if message == super::execution_sessions::RECOVERY_PROMPT {
            return None;
        }
        let owner = context.user_id.clone();
        let session = context.session_id.clone();
        let thread = thread.to_owned();
        let scope = auth
            .with_read_database(move |db| WorkerSkillScope::read(db, &owner, &session, &thread))
            .await
            .ok()?;
        let live = self.live.clone();
        let reader = self.reader.clone();
        let cancellation = context.cancellation.clone();
        let message = message.to_owned();
        tokio::task::spawn_blocking(move || {
            let selected = scope.select(&message, &mut *live.lock().ok()?);
            selected.load(&reader, &cancellation)
        })
        .await
        .ok()
        .flatten()
    }

    pub(crate) async fn load(
        &self,
        auth: &AuthState,
        owner: &str,
        persona: Option<&str>,
        message: &str,
        cancellation: &ProcessCancellation,
    ) -> Option<LoadedTurnSkills> {
        tokio::select! { biased;
            _ = cancellation.wait_cancelled() => None,
            block = self.load_for_session(auth, owner, persona, message, cancellation) => block,
        }
    }

    async fn load_for_session(
        &self,
        auth: &AuthState,
        owner: &str,
        persona: Option<&str>,
        message: &str,
        cancellation: &ProcessCancellation,
    ) -> Option<LoadedTurnSkills> {
        if message == super::execution_sessions::RECOVERY_PROMPT {
            return None;
        }
        // Fast path for ordinary chats with a fresh skill cache.
        // check precomputed skill words in O(prompt_words) before allocating or hitting SQLite.
        let preloaded_candidates: Option<Vec<thread_router::RoutingSkill>> = if persona.is_none() {
            if let Ok(mut live) = self.live.try_lock() {
                if live.is_fresh() {
                    if live.records.is_empty() {
                        return None;
                    }
                    let enabled_iter = live
                        .cached_skills
                        .iter()
                        .zip(live.precomputed_routing.iter())
                        .filter(|(skill, _)| {
                            live.enabled
                                .get(&skill.id)
                                .copied()
                                .unwrap_or(skill.enabled)
                        })
                        .map(|(_, pre)| pre);
                    if !thread_router::precomputed_may_match_any(message, enabled_iter) {
                        return None;
                    }
                    let cands = live.routing_candidates();
                    if cands.is_empty() {
                        return None;
                    }
                    Some(cands)
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            if self
                .live
                .try_lock()
                .is_ok_and(|live| live.is_fresh() && live.records.is_empty())
            {
                return None;
            }
            None
        };
        let owner = owner.to_owned();
        // The new agent is not persisted until the first event commits.
        // Use the choice resolved for this turn at both checks, never the
        // session's previous agent, including when switching or detaching.
        let persona = persona.map(str::to_owned);
        let lookup = (owner.clone(), persona.clone());
        let settings = auth
            .with_read_database(move |db| {
                let (owner, persona) = lookup;
                check_turn_profile(db, &owner, persona.as_deref())?;
                Ok(UserService::new(db).get_settings_if_present(&owner)?)
            })
            .await
            .ok()?;
        let api_keys = settings.map(|s| s.api_keys).unwrap_or_default();
        // When the skill snapshot is fresh, filter the cached metadata inline without
        // spawning a blocking task or re-deserializing JSON on every turn.
        let candidates: Vec<_> = match preloaded_candidates {
            Some(cands) => cands,
            None => {
                let fast = self
                    .live
                    .try_lock()
                    .ok()
                    .and_then(|mut live| live.is_fresh().then(|| live.routing_candidates()));
                match fast {
                    Some(candidates) => candidates,
                    None => {
                        let live = self.live.clone();
                        tokio::task::spawn_blocking(move || {
                            Some(live.lock().ok()?.routing_candidates())
                        })
                        .await
                        .ok()
                        .flatten()?
                    }
                }
            }
        };
        if candidates.is_empty() {
            return None;
        }
        let keys = api_keys.into_iter().collect();
        let ranked = if let Some(system_one) = &self.system_one
            && let Some(endpoint) = system_one::resolve_system_one(Some(&keys))
        {
            // Preserve priority through System One's 48-candidate input limit.
            let by_id: HashMap<_, _> = candidates.iter().map(|s| (s.id.as_str(), s)).collect();
            let entries: Vec<_> = thread_router::turn_skill_shortlist(message, &candidates)
                .iter()
                .filter_map(|id| by_id.get(id.as_str()))
                .map(|skill| json!({"id": skill.id, "description": format!("{}: {}", skill.name, skill.description)}))
                .collect();
            let ranked = system_one
                .rank(
                    Some(&keys),
                    message,
                    &entries,
                    |skill| Ok(skill["description"].as_str().unwrap_or_default().to_owned()),
                    "skill to load into the system prompt",
                    None,
                    |skill, score| {
                        eprintln!(
                            "[turn-skills] model={:?} id={} score={score}",
                            endpoint.model, skill["id"]
                        );
                        Ok(())
                    },
                    Some(thread_router::TURN_SKILL_MIN_RELEVANCE),
                )
                .await
                .ok()?;
            Some(
                ranked
                    .iter()
                    .filter_map(|skill| skill["id"].as_str().map(str::to_owned))
                    .collect::<Vec<_>>(),
            )
        } else {
            None
        };
        let ids = thread_router::select_turn_skills(message, &candidates, ranked.as_deref());
        if !ids.is_empty() {
            let explicit = thread_router::match_explicit_skill_invocations(message, &candidates);
            let mode = if ranked.is_some() {
                "system-one"
            } else {
                "keyword"
            };
            eprintln!("[turn-skills] mode={mode} explicit={explicit:?} selected={ids:?}");
        }
        if ids.is_empty() {
            return None;
        }
        // Ranking can wait on a remote model. Recheck the persona and enabled
        // registry before reading any selected instruction files.
        auth.with_database(move |db| check_turn_profile(db, &owner, persona.as_deref()))
            .await
            .ok()?;
        let live = self.live.clone();
        let reader = self.reader.clone();
        let cancellation = cancellation.clone();
        tokio::task::spawn_blocking(move || {
            let installed = live.lock().ok()?.installed();
            let selected = ids
                .iter()
                .filter_map(|id| installed.iter().find(|skill| &skill.id == id));
            read_turn_skills(selected, &reader, &cancellation)
        })
        .await
        .ok()
        .flatten()
    }
}

fn read_turn_skills<'a>(
    selected: impl Iterator<Item = &'a Skill>,
    reader: &ScopedSkillFileReader,
    cancellation: &ProcessCancellation,
) -> Option<LoadedTurnSkills> {
    let mut block = String::from(TURN_SKILL_HEADER);
    let mut entries = Vec::new();
    for skill in selected {
        if cancellation.is_cancelled() {
            return None;
        }
        let id = skill.id.clone();
        let Some(base) = skill.file_path.parent() else {
            continue;
        };
        let Ok(content) = reader.read_utf8(&skill.file_path) else {
            continue;
        };
        let units: Vec<_> = content.encode_utf16().take(TURN_SKILL_MAX_UTF16).collect();
        let content = String::from_utf16_lossy(&units);
        let part = format!(
            "\n<skill id=\"{id}\" baseDirectory=\"{}\">\n{content}\n</skill>",
            base.display()
        );
        if block.len() + part.len() > TURN_SKILL_BLOCK_BYTES {
            break;
        }
        block.push_str(&part);
        entries.push(super::chat_events::SkillCardEntry {
            id,
            name: skill.name.clone(),
            description: skill.description.clone(),
        });
    }
    (!entries.is_empty()).then_some(LoadedTurnSkills {
        block,
        card: super::chat_events::SkillCard(entries),
    })
}

pub(crate) fn composed_skill_routes(
    auth: AuthState,
    project_root: &Path,
    home: &Path,
    state: Option<&str>,
) -> (SkillRoutes, Option<TurnSkills>) {
    let dirs = scan_dirs(project_root, home, state);
    let roots = dirs
        .iter()
        .map(|(root, _)| root)
        .filter(|root| root.is_absolute())
        .cloned()
        .collect();
    let live = Arc::new(Mutex::new(LiveSkills {
        dirs,
        records: Vec::new(),
        cached_skills: Vec::new(),
        precomputed_routing: Vec::new(),
        enabled: HashMap::new(),
        scanned: None,
    }));
    let turn_skills = ScopedSkillFileReader::new(roots)
        .ok()
        .map(|reader| TurnSkills {
            live: live.clone(),
            reader: Arc::new(reader),
            system_one: system_one::HttpDecisionTransport::new(1 << 20)
                .ok()
                .map(|transport| Arc::new(system_one::SystemOne::new(Arc::new(transport)))),
        });
    let bins = Arc::new(Mutex::new(BinCache::new(
        &std::env::var_os("PATH").unwrap_or_default(),
        std::env::var("PATHEXT").ok().as_deref(),
    )));
    let npm_env = isolated_npm_env();
    let install_cwd = project_root
        .canonicalize()
        .unwrap_or_else(|_| project_root.to_path_buf());
    let install_pool = ProcessPool::new(NonZeroU16::MIN);
    let find = {
        let live = live.clone();
        move |id: &str| live.lock().ok().and_then(|mut live| live.find(id))
    };
    let set_enabled_live = live.clone();
    let check_bins = bins.clone();
    let install_bins = bins;
    let routes = SkillRoutes {
        auth,
        list: {
            let live = live.clone();
            Arc::new(move || {
                let mut live = live.lock().map_err(|_| "Skill registry lock poisoned")?;
                live.refresh_if_stale();
                Ok(live.records.iter().map(|(_, v)| v.clone()).collect())
            })
        },
        get: {
            let find = find.clone();
            Arc::new(move |id| Ok(find(id)))
        },
        set_enabled: Arc::new(move |id, enabled| {
            let mut live = set_enabled_live
                .lock()
                .map_err(|_| "Skill registry lock poisoned")?;
            let record = live.find(id).ok_or("Skill not found")?;
            record.lock().map_err(|_| "Skill record lock poisoned")?["enabled"] =
                serde_json::json!(enabled);
            live.enabled.insert(id.to_string(), enabled);
            Ok(())
        }),
        check_tools: Arc::new(move |value| {
            let skill: Skill = serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
            let status = check_bins
                .lock()
                .map_err(|_| "Bin cache lock poisoned")?
                .check(&skill);
            Ok(ToolStatus {
                satisfied: status.satisfied,
                missing: status.missing,
            })
        }),
        install_tool: Arc::new(move |record, install_id| {
            let npm_env = npm_env.clone();
            let install_cwd = install_cwd.clone();
            let install_pool = install_pool.clone();
            let install_bins = install_bins.clone();
            Box::pin(async move {
                let skill_value = record
                    .lock()
                    .map_err(|_| "Skill record lock poisoned".to_string())?
                    .clone();
                let skill: Skill =
                    serde_json::from_value(skill_value).map_err(|e| e.to_string())?;
                let install_id = install_id
                    .as_ref()
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                let path = npm_env.get("PATH").map(String::as_str).unwrap_or("");
                let npm = resolve_npm(path);
                let cwd = if install_cwd.is_absolute() {
                    install_cwd
                } else {
                    std::env::current_dir().map_err(|e| e.to_string())?
                };
                // Validate install spec and package specifier before checking npm presence
                // so missing/unsupported/invalid specs always return the exact 400 error.
                let npm_path = match npm {
                    Some(path) => path,
                    None => {
                        let probe = ProcessRequest {
                            argv: vec!["/npm-unavailable".into()],
                            cwd: cwd.clone(),
                            environment: HashMap::new(),
                            input: None,
                            timeout: Duration::from_secs(180),
                            output_limit: 64 * 1024,
                        };
                        let _ = tool_install_request(&skill, install_id.as_deref(), probe)?;
                        return Err("npm is not installed or not available on PATH".into());
                    }
                };
                let host = ProcessRequest {
                    argv: vec![npm_path.clone()],
                    cwd: cwd.clone(),
                    environment: npm_env,
                    input: None,
                    timeout: Duration::from_secs(180),
                    output_limit: 64 * 1024,
                };
                let authority = LocalSkillToolAuthority {
                    expected_skill_id: skill.id.clone(),
                    expected_npm: npm_path,
                    expected_cwd: cwd,
                };
                let run = run_skill_tool_install(
                    &skill,
                    install_id.as_deref(),
                    host,
                    &install_pool,
                    &authority,
                    &ProcessCancellation::default(),
                )
                .await;
                if let Ok(mut cache) = install_bins.lock() {
                    cache.invalidate(None);
                }
                let run = run?;
                if run.output.timed_out {
                    return Err("npm install timed out after 180s".into());
                }
                if run.output.cancelled {
                    return Err("npm install was cancelled".into());
                }
                if run.output.exit_code != Some(0) {
                    let code = run
                        .output
                        .exit_code
                        .map_or_else(|| "unknown".into(), |c| c.to_string());
                    return Err(format!(
                        "npm install exited with code {code}\n{}",
                        tail_utf8(&run.output.output, 2000)
                    ));
                }
                Ok(serde_json::json!({
                    "ok": true,
                    "package": run.package,
                    "output": tail_utf8(&run.output.output, 4000),
                }))
            })
        }),
    };
    (routes, turn_skills)
}

#[cfg(test)]
mod worker_skill_tests {
    use super::*;

    fn registry() -> (LiveSkills, ScopedSkillFileReader) {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("gateway/skills");
        let mut live = LiveSkills {
            dirs: vec![(root.clone(), SkillSource::Bundled)],
            records: Vec::new(),
            cached_skills: Vec::new(),
            precomputed_routing: Vec::new(),
            enabled: HashMap::new(),
            scanned: None,
        };
        live.refresh_if_stale();
        (live, ScopedSkillFileReader::new(vec![root]).unwrap())
    }

    #[test]
    fn worker_skill_delivery_reads_only_selected_native_files() {
        let (mut live, reader) = registry();
        let scope = WorkerSkillScope { pins: None };
        let selected = scope.select("Lies meine E-Mails", &mut live);
        let loaded = selected
            .load(&reader, &ProcessCancellation::default())
            .unwrap();
        assert_eq!(loaded.card.0.len(), 1);
        assert_eq!(loaded.card.0[0].id, "email");
        assert!(loaded.block.contains("email_accounts"));
        assert!(!loaded.block.contains("calendar_events"));
        assert_eq!(
            scope.select("/calendar", &mut live).bundled[0].id,
            "calendar"
        );
        assert!(
            scope
                .select("/himalaya read my inbox", &mut live)
                .bundled
                .is_empty()
        );
        let plugin = scope.select("/debugging", &mut live);
        assert!(plugin.bundled.is_empty());
        assert_eq!(plugin.discoverable[0].id, "debugging");
    }

    #[test]
    fn worker_skill_pins_respect_registry_and_root() {
        let (mut live, _) = registry();
        let mut scope = WorkerSkillScope { pins: Some(vec![]) };
        assert!(scope.select("/email", &mut live).bundled.is_empty());
        scope.pins = Some(vec!["calendar".into(), "email".into(), "debugging".into()]);
        let pinned = scope.select("continue", &mut live);
        let mut bundled: Vec<_> = pinned
            .bundled
            .iter()
            .map(|skill| skill.id.as_str())
            .collect();
        bundled.sort_unstable();
        assert_eq!(bundled, ["calendar", "email"]);
        assert_eq!(pinned.discoverable[0].id, "debugging");
        scope.pins = Some(vec!["email".into(), "debugging".into()]);
        live.enabled.insert("email".into(), false);
        assert!(scope.select("/email", &mut live).bundled.is_empty());
        live.enabled.insert("email".into(), true);
        let index = live
            .cached_skills
            .iter()
            .position(|s| s.id == "email")
            .unwrap();
        live.cached_skills[index].source = SkillSource::Plugin;
        assert!(scope.select("/email", &mut live).bundled.is_empty());
        live.cached_skills[index].source = SkillSource::Bundled;
        live.cached_skills[index].file_path = PathBuf::from("other/email/SKILL.md");
        assert!(scope.select("/email", &mut live).bundled.is_empty());
    }

    #[test]
    fn worker_skill_selection_respects_pins_and_live_settings() {
        let (mut live, _) = registry();
        let mut scope = WorkerSkillScope { pins: Some(vec![]) };

        let selected = scope.select("check my email inbox", &mut live);
        assert!(selected.bundled.is_empty());
        assert!(selected.discoverable.is_empty());

        scope.pins = Some(vec!["calendar".into()]);
        let selected = scope.select("check my email inbox", &mut live);
        assert_eq!(selected.bundled.len(), 1);
        assert_eq!(selected.bundled[0].id, "calendar");

        scope.pins = None;
        live.enabled.insert("email".into(), false);
        let selected = scope.select("check my email inbox", &mut live);
        assert!(selected.bundled.iter().all(|skill| skill.id != "email"));
        assert!(
            selected
                .discoverable
                .iter()
                .all(|skill| skill.id != "email")
        );
        let selected = scope.select("show my calendar events", &mut live);
        assert!(selected.bundled.iter().any(|skill| skill.id == "calendar"));

        live.enabled.insert("email".into(), true);
        let selected = scope.select("check my email inbox", &mut live);
        assert!(selected.bundled.iter().any(|skill| skill.id == "email"));
    }

    #[test]
    fn worker_pins_offer_discovery_without_reading_non_core_instructions() {
        let (mut live, reader) = registry();
        let cancel = ProcessCancellation::default();
        let mut scope = WorkerSkillScope {
            pins: Some(vec!["debugging".into(), "email".into(), "debugging".into()]),
        };
        let selection = scope.select("continue", &mut live);
        let loaded = selection.load(&reader, &cancel).unwrap();
        assert_eq!(
            loaded
                .card
                .0
                .iter()
                .map(|s| s.id.as_str())
                .collect::<Vec<_>>(),
            ["email", "debugging"]
        );
        assert!(loaded.block.contains("email_accounts"));
        assert!(loaded.block.contains("<skillDiscovery>"));
        assert!(!loaded.block.contains("debugging"));

        scope.pins = Some(vec!["debugging".into()]);
        let selected = scope.select("continue", &mut live);
        let only_discovery = selected.load(&reader, &cancel).unwrap();
        assert!(only_discovery.block.contains("<skillDiscovery>"));
        assert!(!only_discovery.block.contains("<skill id="));
        live.enabled.insert("debugging".into(), false);
        assert!(
            scope
                .select("continue", &mut live)
                .load(&reader, &cancel)
                .is_none()
        );
    }

    #[test]
    fn worker_skill_scope_requires_an_owned_running_binding() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch(
            r#"CREATE TABLE agent_threads(id, user_id, session_id, status, persona_agent_id, skill_ids);
               CREATE TABLE persona_agents(id, user_id, data);
               INSERT INTO persona_agents VALUES
                 ('owned','u','{"name":"Owned","usesAllSkills":false,"skillIds":["calendar"]}'),
                 ('paused','u','{"name":"Paused","paused":true}'),
                 ('foreign','other','{"name":"Foreign"}');
               INSERT INTO agent_threads VALUES ('a','u','s','running',NULL,NULL),
                 ('b','u','s','running',NULL,'[]'), ('c','u','s','running',NULL,'bad'),
                 ('d','u','s','completed',NULL,NULL), ('e','u','s','running','owned',NULL),
                 ('f','u','s','running','paused',NULL), ('g','u','s','running','foreign',NULL);"#,
        )
        .unwrap();
        let read = |owner, session, thread| WorkerSkillScope::read(&db, owner, session, thread);
        assert!(read("u", "s", "a").unwrap().pins.is_none());
        assert!(read("u", "s", "b").unwrap().pins.unwrap().is_empty());
        assert!(read("u", "s", "c").is_err());
        assert!(read("u", "s", "d").is_err());
        assert!(read("u", "s", "e").unwrap().pins.is_none());
        assert!(read("u", "s", "f").is_err());
        assert!(read("u", "s", "g").is_err());
        assert!(read("other", "s", "a").is_err());
        assert!(read("u", "other", "a").is_err());
    }
}
