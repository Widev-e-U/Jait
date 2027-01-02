//! Production skills registry for the composed application.
//!
//! Discovery mirrors the Node scan order (bundled, user, project) and is repeated on demand
//! (throttled), so skills added or removed on disk need no restart. Enabled flags are in-memory,
//! as in the Node registry, and survive rescans. Tool installation validates npm package specs
//! and runs `npm install -g -- <package>` in an isolated environment via a bounded process pool.
mod discovery;

use std::collections::{HashMap, HashSet};
use std::num::NonZeroU16;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::execution::process_runner::{ProcessCancellation, ProcessPool, ProcessRequest};
use crate::integrations::skills::install::{
    SkillAuthority, SkillEffect, SkillEffectResource, run_skill_tool_install, tool_install_request,
};
use crate::integrations::skills::{BinCache, Skill, SkillRegistry, SkillSource, user_skills_dir};
use crate::integrations::skills::{ScopedSkillFileReader, parse_frontmatter};
use crate::routes::auth::AuthState;
use crate::routes::skills::{SkillRecord, SkillRoutes, ToolStatus};
use crate::security::project_source_restrictions::ProjectSourceRestrictions;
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

// A leading /id is deliberate. A word in a stack trace, a plugin alias,
// an agent task or a pin cannot invoke a user's manual workflow.
fn manual_commands(message: &str) -> HashSet<String> {
    message
        .split_whitespace()
        .map_while(|word| {
            word.strip_prefix('/').filter(|id| {
                !id.is_empty() && id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
            })
        })
        .map(str::to_ascii_lowercase)
        .collect()
}

fn eligible(skill: &Skill, commands: &HashSet<String>) -> bool {
    !skill.disable_model_invocation || commands.contains(&skill.id.to_ascii_lowercase())
}

impl LiveSkills {
    fn new(dirs: Vec<(PathBuf, SkillSource)>) -> Self {
        Self {
            dirs,
            records: Vec::new(),
            cached_skills: Vec::new(),
            precomputed_routing: Vec::new(),
            enabled: HashMap::new(),
            scanned: None,
        }
    }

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

    fn is_bundled(&self, skill: &Skill) -> bool {
        matches!(self.dirs.first(), Some((root, SkillSource::Bundled))
            if skill.source == SkillSource::Bundled
            && skill.file_path == root.join(&skill.id).join("SKILL.md"))
    }

    fn enabled(&self, skill: &Skill) -> bool {
        self.enabled
            .get(&skill.id)
            .copied()
            .unwrap_or(skill.enabled)
    }

    fn discover_scoped(
        &self,
        sources: &ProjectSourceRestrictions,
        cancel: &ProcessCancellation,
    ) -> Result<SkillRegistry, String> {
        let mut registry = SkillRegistry::default();
        registry.discover_with_sources(&self.dirs, cancel, sources)?;
        Ok(registry)
    }

    fn installed(
        &mut self,
        sources: &ProjectSourceRestrictions,
        cancel: &ProcessCancellation,
    ) -> Result<Vec<Skill>, String> {
        let scoped;
        let skills = if sources.is_empty() {
            self.refresh_if_stale();
            &self.cached_skills[..]
        } else {
            // A shared snapshot can contain frontmatter from newly restricted sources.
            scoped = self.discover_scoped(sources, cancel)?;
            scoped.list()
        };
        Ok(skills
            .iter()
            .filter(|skill| self.enabled(skill))
            .cloned()
            .map(|mut skill| {
                // Stored overrides can change in either direction between scans.
                skill.enabled = true;
                skill
            })
            .collect())
    }

    fn candidates(
        &mut self,
        commands: &HashSet<String>,
        sources: &ProjectSourceRestrictions,
        cancel: &ProcessCancellation,
    ) -> Result<Vec<thread_router::RoutingSkill>, String> {
        if sources.is_empty() {
            return Ok(self.routing_candidates(commands));
        }
        let skills = self.discover_scoped(sources, cancel)?;
        Ok(self.routing_from(skills.list(), commands))
    }

    fn routing_candidates(
        &mut self,
        commands: &HashSet<String>,
    ) -> Vec<thread_router::RoutingSkill> {
        self.refresh_if_stale();
        self.routing_from(&self.cached_skills, commands)
    }

    fn routing_from(
        &self,
        skills: &[Skill],
        commands: &HashSet<String>,
    ) -> Vec<thread_router::RoutingSkill> {
        skills
            .iter()
            .filter(|skill| self.enabled(skill))
            .filter(|skill| eligible(skill, commands))
            .map(|skill| thread_router::RoutingSkill {
                id: skill.id.clone(),
                name: skill.name.clone(),
                description: skill.description.clone(),
            })
            .collect()
    }

    fn scoped_record(&self, skill: &Skill) -> Result<SkillRecord, String> {
        let mut value = serde_json::to_value(skill).map_err(|error| error.to_string())?;
        value["enabled"] = json!(self.enabled(skill));
        Ok(Arc::new(Mutex::new(value)))
    }

    fn records(&mut self, sources: &ProjectSourceRestrictions) -> Result<Vec<SkillRecord>, String> {
        if sources.is_empty() {
            self.refresh_if_stale();
            return Ok(self
                .records
                .iter()
                .map(|(_, value)| value.clone())
                .collect());
        }
        let registry = self.discover_scoped(sources, &ProcessCancellation::default())?;
        registry
            .list()
            .iter()
            .map(|skill| self.scoped_record(skill))
            .collect()
    }

    fn find(
        &mut self,
        id: &str,
        sources: &ProjectSourceRestrictions,
    ) -> Result<Option<SkillRecord>, String> {
        if sources.is_empty() {
            self.refresh_if_stale();
            return Ok(self
                .records
                .iter()
                .find(|(key, _)| key == id)
                .map(|(_, value)| value.clone()));
        }
        let registry = self.discover_scoped(sources, &ProcessCancellation::default())?;
        registry
            .get(id)
            .map(|skill| self.scoped_record(skill))
            .transpose()
    }

    fn set_enabled(&mut self, id: &str, record: &SkillRecord, enabled: bool) -> Result<(), String> {
        record.lock().map_err(|_| "Skill record lock poisoned")?["enabled"] = json!(enabled);
        if let Some((_, cached)) = self.records.iter().find(|(key, _)| key == id)
            && !Arc::ptr_eq(record, cached)
        {
            cached.lock().map_err(|_| "Skill record lock poisoned")?["enabled"] = json!(enabled);
        }
        self.enabled.insert(id.to_string(), enabled);
        Ok(())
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

// Include the full checklist and privacy rules for an intentionally selected
// workflow. Keep the aggregate byte budget even when several are requested.
const TURN_SKILL_MAX_UTF16: usize = 16_000;
const REQUESTED_SKILL_MAX_UTF16: usize = 32_000;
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

    fn select(
        &self,
        message: &str,
        live: &mut LiveSkills,
        sources: &ProjectSourceRestrictions,
        cancel: &ProcessCancellation,
    ) -> Result<WorkerSelection, String> {
        if self.pins.as_ref().is_some_and(Vec::is_empty) {
            return Ok(WorkerSelection::default());
        }
        let installed = live.installed(sources, cancel)?;
        let ids = match &self.pins {
            Some(pins) => pins.clone(),
            None => thread_router::match_skills(
                message,
                &live.routing_from(&installed, &HashSet::new()),
            ),
        };
        let ids: HashSet<_> = ids.into_iter().collect();
        let mut selected = WorkerSelection::default();
        for skill in installed {
            if skill.disable_model_invocation || !ids.contains(&skill.id) {
                continue;
            }
            if !thread_router::is_core_skill(&skill.id) {
                selected.discoverable.push(skill);
            } else if live.is_bundled(&skill) {
                selected.bundled.push(skill);
            }
        }
        Ok(selected)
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
        let loaded = read_turn_skills(self.bundled.iter(), reader, cancel, &HashSet::new());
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

/// Skill ranking is a separate model request. The main chat provider
/// and access checks for the selected tools are independent of this gate.
fn local_selection(message: &str, commands: &HashSet<String>) -> bool {
    commands
        .iter()
        .any(|id| thread_router::personal_recall::is_source(id))
        || thread_router::personal_recall::needs_personal_sources(message)
        || ["session.search", "chat.traces"]
            .iter()
            .any(|name| message.contains(name))
        || thread_router::has_personal_topic(message)
}

fn may_rank_session(
    db: &rusqlite::Connection,
    owner: &str,
    session: &str,
) -> rusqlite::Result<bool> {
    let ordinary: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sessions WHERE id=?1 AND user_id=?2 AND isolated_context=0)",
        [session, owner],
        |row| row.get(0),
    )?;
    Ok(ordinary && !super::chat_store::fresh_context_pending(db, owner, session)?)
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
        let (scope, sources, can_discover) = auth
            .with_read_database(move |db| {
                let scope = WorkerSkillScope::read(db, &owner, &session, &thread)?;
                let disabled = UserService::new(db).get_disabled_tools(&owner)?;
                let can_discover = !disabled.iter().any(|name| {
                    matches!(
                        name.as_str(),
                        "skills.search" | "skills.read" | "tools.search"
                    )
                });
                Ok((
                    scope,
                    ProjectSourceRestrictions::load(db, &owner)?,
                    can_discover,
                ))
            })
            .await
            .ok()?;
        let live = self.live.clone();
        let reader = self.reader.with_sources(sources.clone());
        let cancellation = context.cancellation.clone();
        let message = message.to_owned();
        tokio::task::spawn_blocking(move || {
            let mut selected = scope
                .select(&message, &mut *live.lock().ok()?, &sources, &cancellation)
                .ok()?;
            if !can_discover {
                selected.discoverable.clear();
            }
            selected.load(&reader, &cancellation)
        })
        .await
        .ok()
        .flatten()
    }

    pub(crate) async fn load(
        &self,
        auth: &AuthState,
        context: &crate::security::consent_executor::ToolExecutionContext,
        persona: Option<&str>,
        message: &str,
    ) -> Option<LoadedTurnSkills> {
        tokio::select! { biased;
            _ = context.cancellation.wait_cancelled() => None,
            block = self.load_for_session(auth, context, persona, message) => block,
        }
    }

    async fn load_for_session(
        &self,
        auth: &AuthState,
        context: &crate::security::consent_executor::ToolExecutionContext,
        persona: Option<&str>,
        message: &str,
    ) -> Option<LoadedTurnSkills> {
        if message == super::execution_sessions::RECOVERY_PROMPT {
            return None;
        }
        let commands = manual_commands(message);
        let owner = context.user_id.clone();
        let session = context.session_id.clone();
        let local = self.system_one.is_none() || local_selection(message, &commands);
        // Use the choice resolved for this turn at both checks. The new
        // agent is only persisted when the first event commits.
        let persona = persona.map(str::to_owned);
        let lookup = (owner.clone(), persona.clone());
        let (sources, settings) = auth
            .with_read_database(move |db| {
                let (owner, persona) = lookup;
                check_turn_profile(db, &owner, persona.as_deref())?;
                let sources = ProjectSourceRestrictions::load(db, &owner)?;
                let settings = if local || !may_rank_session(db, &owner, &session)? {
                    None
                } else {
                    UserService::new(db).get_settings_if_present(&owner)?
                };
                Ok((sources, settings))
            })
            .await
            .ok()?;
        let mut candidates = self
            .discover_candidates(
                message,
                &commands,
                &context.cancellation,
                &sources,
                persona.is_none(),
            )
            .await?;
        if candidates.is_empty() {
            return None;
        }
        let keys: Option<HashMap<String, String>> =
            settings.map(|s| s.api_keys.into_iter().collect());
        let endpoint = keys
            .as_ref()
            .and_then(|keys| system_one::resolve_system_one(Some(keys)));
        let endpoint = if endpoint.is_some() {
            // Discovery can take time on a cold cache. If the policy moved,
            // rebuild the candidate set for local selection before model handoff.
            let latest = ProjectSourceRestrictions::for_owner(&auth.worker(), &owner)
                .await
                .ok()?;
            if latest != sources {
                candidates = self
                    .discover_candidates(
                        message,
                        &commands,
                        &context.cancellation,
                        &latest,
                        persona.is_none(),
                    )
                    .await?;
                None
            } else {
                endpoint
            }
        } else {
            None
        };
        let ranked = if let (Some(keys), Some(system_one), Some(endpoint)) =
            (keys, &self.system_one, endpoint)
        {
            // Preserve priority through System One's 48-candidate input limit.
            let by_id: HashMap<_, _> = candidates.iter().map(|s| (s.id.as_str(), s)).collect();
            let entries: Vec<_> = thread_router::turn_skill_shortlist(message, &candidates)
                .iter()
                .filter_map(|id| by_id.get(id.as_str()))
                .map(|skill| json!({"id": skill.id, "description": format!("{}: {}", skill.name, skill.description)}))
                .collect();
            if entries.is_empty() {
                Some(Vec::new())
            } else {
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
                    .unwrap_or_default();
                Some(
                    ranked
                        .iter()
                        .filter_map(|skill| skill["id"].as_str().map(str::to_owned))
                        .collect::<Vec<_>>(),
                )
            }
        } else {
            None
        };
        let ids = thread_router::select_turn_skills(message, &candidates, ranked.as_deref());
        if ids.is_empty() {
            return None;
        }
        // Ranking can wait on a remote model. Recheck the owner rule,
        // persona and enabled registry before opening selected instructions.
        let sources = auth
            .with_database(move |db| {
                check_turn_profile(db, &owner, persona.as_deref())?;
                Ok(ProjectSourceRestrictions::load(db, &owner)?)
            })
            .await
            .ok()?;
        let live = self.live.clone();
        let reader = self.reader.with_sources(sources.clone());
        let cancellation = context.cancellation.clone();
        let personal = thread_router::personal_recall::needs_personal_sources(message);
        tokio::task::spawn_blocking(move || {
            let installed = live.lock().ok()?.installed(&sources, &cancellation).ok()?;
            let selected = ids
                .iter()
                .filter_map(|id| installed.iter().find(|skill| &skill.id == id));
            let mut loaded = read_turn_skills(selected, &reader, &cancellation, &commands)?;
            if personal && loaded.card.0.iter().any(|entry| entry.id == "history") {
                loaded.block.push_str("\nFor personal reflection, use session.search with userEvidence=true when available. Start with the original broad question or specific topic words. Verify relevant excerpts against dated originals and later corrections. Cite sources, distinguish user statements from inference and flag missing or conflicting evidence. Stay within scope.");
            }
            Some(loaded)
        })
        .await
        .ok()
        .flatten()
    }

    async fn discover_candidates(
        &self,
        message: &str,
        commands: &HashSet<String>,
        cancel: &ProcessCancellation,
        sources: &ProjectSourceRestrictions,
        keyword_prefilter: bool,
    ) -> Option<Vec<thread_router::RoutingSkill>> {
        if sources.is_empty()
            && let Ok(mut live) = self.live.try_lock()
            && live.is_fresh()
        {
            let eligible_words = live
                .cached_skills
                .iter()
                .zip(&live.precomputed_routing)
                .filter(|(skill, _)| live.enabled(skill) && eligible(skill, commands))
                .map(|(_, words)| words);
            if keyword_prefilter
                && !thread_router::precomputed_may_match_any(message, eligible_words)
            {
                return None;
            }
            return Some(live.routing_candidates(commands));
        }
        let live = self.live.clone();
        let commands = commands.clone();
        let cancel = cancel.clone();
        let sources = sources.clone();
        tokio::task::spawn_blocking(move || {
            live.lock()
                .ok()?
                .candidates(&commands, &sources, &cancel)
                .ok()
        })
        .await
        .ok()
        .flatten()
    }
}

/// A prefix may omit required safety checks at the end of a large skill.
/// Send a bounded reference instead of presenting it as complete instructions.
fn bounded_instructions(content: &str, requested: bool) -> &str {
    let budget = if requested {
        REQUESTED_SKILL_MAX_UTF16
    } else {
        TURN_SKILL_MAX_UTF16
    };
    if content.encode_utf16().nth(budget).is_some() {
        "This skill exceeds the inline limit. Read the complete SKILL.md in baseDirectory through an authorized reader before applying it. Discover skills.read if available. If inaccessible, report the limitation and do not apply partial instructions."
    } else {
        content
    }
}

fn read_turn_skills<'a>(
    selected: impl Iterator<Item = &'a Skill>,
    reader: &ScopedSkillFileReader,
    cancellation: &ProcessCancellation,
    commands: &HashSet<String>,
) -> Option<LoadedTurnSkills> {
    let mut block = String::from(TURN_SKILL_HEADER);
    let mut entries = Vec::new();
    for skill in selected {
        if cancellation.is_cancelled() {
            return None;
        }
        if !eligible(skill, commands) {
            continue;
        }
        let id = skill.id.clone();
        let Some(base) = skill.file_path.parent() else {
            continue;
        };
        let Ok(content) = reader.read_utf8(&skill.file_path) else {
            continue;
        };
        // The file can change during ranking or inside the rescan interval.
        // Recheck the same bytes we will use, never reopen a model-supplied path.
        let Ok(current) = parse_frontmatter(&content) else {
            continue;
        };
        if current.disable_model_invocation && !commands.contains(&id.to_ascii_lowercase()) {
            continue;
        }
        let requested = commands.contains(&id.to_ascii_lowercase())
            || (id == "floorplan" && skill.source == SkillSource::Bundled);
        let content = bounded_instructions(&content, requested);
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
    let live = Arc::new(Mutex::new(LiveSkills::new(dirs)));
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
    let get_live = live.clone();
    let set_enabled_live = live.clone();
    let check_bins = bins.clone();
    let install_bins = bins;
    let routes = SkillRoutes {
        auth,
        list: {
            let live = live.clone();
            Arc::new(move |sources| {
                live.lock()
                    .map_err(|_| "Skill registry lock poisoned")?
                    .records(sources)
            })
        },
        get: Arc::new(move |id, sources| {
            get_live
                .lock()
                .map_err(|_| "Skill registry lock poisoned")?
                .find(id, sources)
        }),
        set_enabled: Arc::new(move |id, record, enabled| {
            set_enabled_live
                .lock()
                .map_err(|_| "Skill registry lock poisoned")?
                .set_enabled(id, record, enabled)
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

    impl WorkerSkillScope {
        fn select_unrestricted(&self, message: &str, live: &mut LiveSkills) -> WorkerSelection {
            self.select(
                message,
                live,
                &ProjectSourceRestrictions::default(),
                &ProcessCancellation::default(),
            )
            .unwrap()
        }
    }

    pub(super) fn registry() -> (LiveSkills, ScopedSkillFileReader) {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("gateway/skills");
        let mut live = LiveSkills::new(vec![(root.clone(), SkillSource::Bundled)]);
        live.refresh_if_stale();
        (live, ScopedSkillFileReader::new(vec![root]).unwrap())
    }

    #[test]
    fn manual_only_is_checked_before_ranking_against_live_settings_and_on_worker_pins() {
        let (mut live, _) = registry();
        let item = live
            .cached_skills
            .iter_mut()
            .find(|item| item.id == "debugging")
            .unwrap();
        item.disable_model_invocation = true;
        let has_debugging = |live: &mut LiveSkills, message: &str| {
            live.routing_candidates(&manual_commands(message))
                .iter()
                .any(|skill| skill.id == "debugging")
        };
        for ask in [
            "debugging errors",
            "discuss /debugging",
            "https://x/debugging",
            "/debugging/src",
            "/src/lib.rs /debugging",
        ] {
            assert!(!has_debugging(&mut live, ask));
        }
        assert!(has_debugging(&mut live, "/DEBUGGING help"));
        let scope = WorkerSkillScope {
            pins: Some(vec!["debugging".into()]),
        };
        assert!(
            scope
                .select_unrestricted("/debugging", &mut live)
                .discoverable
                .is_empty()
        );
        live.enabled.insert("debugging".into(), false);
        assert!(!has_debugging(&mut live, "/debugging"));
    }

    #[test]
    fn skill_ranking_respects_context_and_direct_recall() {
        let db = crate::db::open_database(Path::new(":memory:")).unwrap();
        crate::db::migrate_database(&db).unwrap();
        db.execute_batch(
            "INSERT INTO sessions(id,user_id,created_at,last_active_at,isolated_context) VALUES
              ('normal','owner','1','1',0),('fresh','owner','1','1',0),('isolated','owner','1','1',1);
             INSERT INTO fresh_chat_contexts(session_id) VALUES('fresh');"
        ).unwrap();
        assert!(may_rank_session(&db, "owner", "normal").unwrap());
        for id in ["fresh", "isolated", "missing"] {
            assert!(!may_rank_session(&db, "owner", id).unwrap());
        }
        assert!(!may_rank_session(&db, "other", "normal").unwrap());
        for query in [
            "What do you know about me?",
            "Search my previous chats",
            "Was weißt du über mich?",
            "Search session.search for my trip",
            "Check my memory",
            "/history check earlier editor choices",
            "/MEMORY check the preferences",
            "How has my coding style changed?",
        ] {
            assert!(local_selection(query, &manual_commands(query)), "{query}");
        }
        for query in [
            "Debug a memory leak",
            "Profile memory usage in the renderer",
            "Implement this request",
        ] {
            assert!(!local_selection(query, &manual_commands(query)), "{query}");
        }
    }

    #[tokio::test]
    async fn private_turns_skip_the_ranker_while_regular_code_reviews_still_reach_it() {
        use crate::security::consent_executor::{
            ExecutionOrigin, RuntimeMode, ToolExecutionContext,
        };
        use crate::services::system_one::{
            DecisionHttpResponse, DecisionRequest, DecisionTransport,
        };

        // An in-process recorder is the only transport. Include a positive
        // control so that disabled ranking cannot give a false pass.
        #[derive(Default)]
        struct Recorder(Mutex<Vec<String>>);
        impl DecisionTransport for Recorder {
            fn send<'a>(
                &'a self,
                request: DecisionRequest,
            ) -> futures_util::future::BoxFuture<'a, Result<DecisionHttpResponse, String>>
            {
                self.0.lock().unwrap().push(request.body);
                Box::pin(async { Err("offline fixture".into()) })
            }
        }

        let db = crate::db::open_database(Path::new(":memory:")).unwrap();
        crate::db::migrate_database(&db).unwrap();
        db.execute_batch(r#"
            INSERT INTO users (id,username,password_hash,created_at,updated_at)
                VALUES ('owner','owner','fixture','1','1');
            INSERT INTO user_settings(user_id,theme,api_keys,updated_at)
                VALUES ('owner','system','{"SYSTEM_ONE_BASE_URL":"http://localhost/v1","SYSTEM_ONE_MODEL":"test"}','1');
            INSERT INTO sessions(id,user_id,created_at,last_active_at,isolated_context) VALUES
                ('normal','owner','1','1',0),('fresh','owner','1','1',0),('isolated','owner','1','1',1);
            INSERT INTO fresh_chat_contexts(session_id) VALUES('fresh');
        "#).unwrap();
        let auth = AuthState::new(db, "fixture-secret".into()).unwrap();
        let (live, reader) = registry();
        let recorder = Arc::new(Recorder::default());
        let skills = TurnSkills {
            live: Arc::new(Mutex::new(live)),
            reader: Arc::new(reader),
            system_one: Some(Arc::new(system_one::SystemOne::new(recorder.clone()))),
        };
        let mut context = ToolExecutionContext {
            user_id: "owner".into(),
            session_id: "normal".into(),
            action_id: "fixture".into(),
            project_root: PathBuf::from(env!("CARGO_MANIFEST_DIR")),
            origin: ExecutionOrigin::Agent,
            runtime_mode: RuntimeMode::Guarded,
            cancellation: ProcessCancellation::default(),
            on_output: None,
            on_nested_event: None,
        };
        for ask in [
            "What do you know about me?",
            "How has my coding style changed?",
            "What kind of programmer am I?",
            "Was für ein Programmierer bin ich?",
            "What did I say about my editor?",
            "How would you describe me?",
        ] {
            let loaded = skills.load(&auth, &context, None, ask).await.unwrap();
            assert!(loaded.block.contains("userEvidence=true"));
        }
        let review = "Review the pull request for design regressions and accessibility problems.";
        for id in ["fresh", "isolated"] {
            context.session_id = id.into();
            skills.load(&auth, &context, None, review).await;
        }
        context.session_id = "normal".into();
        skills
            .load(&auth, &context, None, &format!("/history {review}"))
            .await;
        // A fast keyword hit at the start must not hide a private question
        // after pasted source, even beyond the ranker's input limit.
        for question in [
            "Search my previous chats",
            "Check my memory",
            "Durchsuche meinen Chatverlauf",
        ] {
            let code = "fn fix() {}\n".repeat(700);
            let mixed = format!("{review}\n{code}{question}");
            assert!(local_selection(&mixed, &manual_commands(&mixed)));
            skills.load(&auth, &context, None, &mixed).await;
        }
        assert!(recorder.0.lock().unwrap().is_empty());
        skills.load(&auth, &context, None, review).await;
        let calls = recorder.0.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert!(calls[0].contains(review));
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn named_source_restrictions_recheck_managed_skills_during_ranking() {
        use crate::security::{
            consent_executor::{ExecutionOrigin, RuntimeMode, ToolExecutionContext},
            project_source_restrictions::insert_fixture_source,
        };
        use crate::services::system_one::{
            DecisionHttpResponse, DecisionRequest, DecisionTransport,
        };

        struct FixtureDirectory(PathBuf);

        impl Drop for FixtureDirectory {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        struct Ranker {
            auth: AuthState,
            restrict: Mutex<Option<PathBuf>>,
            requests: Mutex<Vec<String>>,
        }

        impl DecisionTransport for Ranker {
            fn send<'a>(
                &'a self,
                request: DecisionRequest,
            ) -> futures_util::future::BoxFuture<'a, Result<DecisionHttpResponse, String>>
            {
                let body: serde_json::Value = serde_json::from_str(&request.body).unwrap();
                let (_, questions) = body["messages"][1]["content"]
                    .as_str()
                    .unwrap()
                    .split_once("\n\nQuestions:\n")
                    .unwrap();
                let answers = questions
                    .lines()
                    .map(|question| {
                        let (id, _) = question.split_once(" (yes/no): ").unwrap();
                        (id.to_owned(), json!({"type":"noul","noul":1.0}))
                    })
                    .collect::<serde_json::Map<String, serde_json::Value>>();
                self.requests.lock().unwrap().push(request.body);
                let restrict = self.restrict.lock().unwrap().take();
                Box::pin(async move {
                    if let Some(path) = restrict {
                        self.auth
                            .with_database(move |db| {
                                insert_fixture_source(db, "owner", "project", &path)?;
                                Ok(())
                            })
                            .await
                            .unwrap();
                    }
                    Ok(DecisionHttpResponse {
                        status: 200,
                        body: Ok(json!({"choices":[{"message":{"content":{"answers":answers}}}]})),
                    })
                })
            }
        }

        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/disposable")
            .join(format!("skill-source-policy-{}", uuid::Uuid::new_v4()));
        let skills_root = root.join("skills");
        for id in ["observability", "deployment"] {
            std::fs::create_dir_all(skills_root.join(id)).unwrap();
        }
        let root = FixtureDirectory(root.canonicalize().unwrap());
        let skills_root = root.0.join("skills");
        let primary = root.0.join("original.md");
        let alternate = skills_root.join("observability/SKILL.md");
        std::fs::write(
            &primary,
            "---\nname: Observability\ndescription: Check internal observability notes\n---\nprivate observability instructions",
        ).unwrap();
        std::fs::hard_link(&primary, &alternate).unwrap();
        std::fs::write(
            skills_root.join("deployment/SKILL.md"),
            "---\nname: Deployment\ndescription: Check deployment readiness\n---\nallowed deployment instructions",
        ).unwrap();

        let db = crate::db::open_database(Path::new(":memory:")).unwrap();
        crate::db::migrate_database(&db).unwrap();
        db.execute_batch(r#"
            INSERT INTO users (id,username,password_hash,created_at,updated_at)
                VALUES ('owner','owner','fixture','1','1'),('neighbor','neighbor','fixture','1','1');
            INSERT INTO user_settings(user_id,theme,api_keys,updated_at)
                VALUES ('owner','system','{"SYSTEM_ONE_BASE_URL":"http://localhost/v1","SYSTEM_ONE_MODEL":"test"}','1');
            INSERT INTO sessions(id,user_id,created_at,last_active_at,isolated_context)
                VALUES ('normal','owner','1','1',0);
        "#).unwrap();
        let auth = AuthState::new(db, "fixture-secret".into()).unwrap();
        let mut live = LiveSkills::new(vec![(skills_root.clone(), SkillSource::Project)]);
        live.refresh_if_stale();
        assert_eq!(live.cached_skills.len(), 2, "warm cache before the rule");
        let cached = live.cached_skills.clone();
        let reader = Arc::new(ScopedSkillFileReader::new(vec![skills_root]).unwrap());
        let transport = Arc::new(Ranker {
            auth: auth.clone(),
            restrict: Mutex::new(Some(primary)),
            requests: Mutex::new(Vec::new()),
        });
        let skills = TurnSkills {
            live: Arc::new(Mutex::new(live)),
            reader: reader.clone(),
            system_one: Some(Arc::new(system_one::SystemOne::new(transport.clone()))),
        };
        let context = ToolExecutionContext {
            user_id: "owner".into(),
            session_id: "normal".into(),
            action_id: "fixture".into(),
            project_root: root.0.clone(),
            origin: ExecutionOrigin::Agent,
            runtime_mode: RuntimeMode::Guarded,
            cancellation: ProcessCancellation::default(),
            on_output: None,
            on_nested_event: None,
        };
        let query = "Review the observability and deployment checklist.";
        let loaded = skills.load(&auth, &context, None, query).await.unwrap();
        assert_eq!(loaded.card.0.len(), 1);
        assert_eq!(loaded.card.0[0].id, "deployment");
        assert!(loaded.block.contains("allowed deployment instructions"));
        assert!(!loaded.block.contains("private observability instructions"));

        let sources = ProjectSourceRestrictions::for_owner(&auth.worker(), "owner")
            .await
            .unwrap();
        let reader = reader.with_sources(sources.clone());
        assert_eq!(
            reader.read_utf8(&alternate).unwrap_err().kind(),
            std::io::ErrorKind::PermissionDenied
        );
        let selected = read_turn_skills(
            cached.iter(),
            &reader,
            &context.cancellation,
            &HashSet::new(),
        )
        .unwrap();
        assert_eq!(selected.card.0.len(), 1);
        assert_eq!(selected.card.0[0].id, "deployment");

        let loaded = skills
            .load(&auth, &context, None, &format!("{query} Verify readiness."))
            .await
            .unwrap();
        assert_eq!(loaded.card.0.len(), 1);
        let requests = transport.requests.lock().unwrap();
        assert_eq!(requests.len(), 2);
        assert!(requests[0].contains("internal observability notes"));
        assert!(requests[0].contains("deployment readiness"));
        assert!(!requests[1].contains("internal observability notes"));
        assert!(requests[1].contains("deployment readiness"));
        drop(requests);

        let pins = WorkerSkillScope {
            pins: Some(vec!["observability".into(), "deployment".into()]),
        };
        let neighbor = ProjectSourceRestrictions::for_owner(&auth.worker(), "neighbor")
            .await
            .unwrap();
        let mut live = skills.live.lock().unwrap();
        let scoped = pins
            .select("continue", &mut live, &sources, &context.cancellation)
            .unwrap();
        assert_eq!(scoped.discoverable.len(), 1);
        assert_eq!(scoped.discoverable[0].id, "deployment");
        let allowed = pins
            .select("continue", &mut live, &neighbor, &context.cancellation)
            .unwrap();
        assert_eq!(allowed.discoverable.len(), 2);
    }

    #[test]
    fn edited_skill_is_checked_again_after_ranking() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/disposable")
            .join(format!("skill-metadata-{}", uuid::Uuid::new_v4()));
        let dir = root.join("fixture");
        std::fs::create_dir_all(&dir).unwrap();
        let root = root.canonicalize().unwrap();
        let file = dir.join("SKILL.md");
        let write = |flag: bool| {
            std::fs::write(&file, format!(
            "---\nname: Fixture\ndescription: Check routing\ndisable-model-invocation: {flag}\n---\nOnly use the permitted instructions."
        )).unwrap()
        };
        let cancel = ProcessCancellation::default();
        let reader = ScopedSkillFileReader::new(vec![root.clone()]).unwrap();
        let scan = || {
            crate::integrations::skills::scan_skill_dir(&root, SkillSource::Project, &cancel)
                .unwrap()
        };
        write(false);
        let cached = scan();
        assert_eq!(cached.len(), 1);
        assert!(read_turn_skills(cached.iter(), &reader, &cancel, &HashSet::new()).is_some());
        write(true);
        assert!(read_turn_skills(cached.iter(), &reader, &cancel, &HashSet::new()).is_none());
        let latest = scan();
        assert!(latest[0].disable_model_invocation);
        assert!(read_turn_skills(latest.iter(), &reader, &cancel, &HashSet::new()).is_none());
        let manual = read_turn_skills(
            latest.iter(),
            &reader,
            &cancel,
            &manual_commands("/fixture"),
        )
        .unwrap();
        assert!(
            manual
                .block
                .contains("Only use the permitted instructions.")
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn oversized_skills_are_referenced_instead_of_silently_truncated() {
        let complete = "🐞".repeat(TURN_SKILL_MAX_UTF16 / 2);
        assert_eq!(bounded_instructions(&complete, false), complete);
        let oversized = format!("{complete}x");
        assert_eq!(bounded_instructions(&oversized, true), oversized);
        let text = bounded_instructions(&oversized, false);
        assert!(text.contains("complete SKILL.md") && text.contains("skills.read"));
        assert!(!text.contains("🐞"));
    }

    #[test]
    fn worker_skill_delivery_reads_only_selected_native_files() {
        let (mut live, reader) = registry();
        let scope = WorkerSkillScope { pins: None };
        let selected = scope.select_unrestricted("Lies meine E-Mails", &mut live);
        let loaded = selected
            .load(&reader, &ProcessCancellation::default())
            .unwrap();
        assert_eq!(loaded.card.0.len(), 1);
        assert_eq!(loaded.card.0[0].id, "email");
        assert!(loaded.block.contains("email_accounts"));
        assert!(!loaded.block.contains("calendar_events"));
        assert_eq!(
            scope.select_unrestricted("/calendar", &mut live).bundled[0].id,
            "calendar"
        );
        assert!(
            scope
                .select_unrestricted("/himalaya read my inbox", &mut live)
                .bundled
                .is_empty()
        );
        let plugin = scope.select_unrestricted("/debugging", &mut live);
        assert!(plugin.bundled.is_empty());
        assert_eq!(plugin.discoverable[0].id, "debugging");
    }

    #[test]
    fn worker_skill_pins_respect_registry_and_root() {
        let (mut live, _) = registry();
        let mut scope = WorkerSkillScope { pins: Some(vec![]) };
        assert!(
            scope
                .select_unrestricted("/email", &mut live)
                .bundled
                .is_empty()
        );
        scope.pins = Some(vec!["calendar".into(), "email".into(), "debugging".into()]);
        let pinned = scope.select_unrestricted("continue", &mut live);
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
        assert!(
            scope
                .select_unrestricted("/email", &mut live)
                .bundled
                .is_empty()
        );
        live.enabled.insert("email".into(), true);
        let index = live
            .cached_skills
            .iter()
            .position(|s| s.id == "email")
            .unwrap();
        live.cached_skills[index].source = SkillSource::Plugin;
        assert!(
            scope
                .select_unrestricted("/email", &mut live)
                .bundled
                .is_empty()
        );
        live.cached_skills[index].source = SkillSource::Bundled;
        live.cached_skills[index].file_path = PathBuf::from("other/email/SKILL.md");
        assert!(
            scope
                .select_unrestricted("/email", &mut live)
                .bundled
                .is_empty()
        );
    }

    #[test]
    fn worker_skill_selection_respects_pins_and_live_settings() {
        let (mut live, _) = registry();
        let mut scope = WorkerSkillScope { pins: Some(vec![]) };

        let selected = scope.select_unrestricted("check my email inbox", &mut live);
        assert!(selected.bundled.is_empty());
        assert!(selected.discoverable.is_empty());

        scope.pins = Some(vec!["calendar".into()]);
        let selected = scope.select_unrestricted("check my email inbox", &mut live);
        assert_eq!(selected.bundled.len(), 1);
        assert_eq!(selected.bundled[0].id, "calendar");

        scope.pins = None;
        live.enabled.insert("email".into(), false);
        let selected = scope.select_unrestricted("check my email inbox", &mut live);
        assert!(selected.bundled.iter().all(|skill| skill.id != "email"));
        assert!(
            selected
                .discoverable
                .iter()
                .all(|skill| skill.id != "email")
        );
        let selected = scope.select_unrestricted("show my calendar events", &mut live);
        assert!(selected.bundled.iter().any(|skill| skill.id == "calendar"));

        live.enabled.insert("email".into(), true);
        let selected = scope.select_unrestricted("check my email inbox", &mut live);
        assert!(selected.bundled.iter().any(|skill| skill.id == "email"));
    }

    #[test]
    fn worker_pins_offer_discovery_without_reading_non_core_instructions() {
        let (mut live, reader) = registry();
        let cancel = ProcessCancellation::default();
        let mut scope = WorkerSkillScope {
            pins: Some(vec!["debugging".into(), "email".into(), "debugging".into()]),
        };
        let selection = scope.select_unrestricted("continue", &mut live);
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
        let selected = scope.select_unrestricted("continue", &mut live);
        let only_discovery = selected.load(&reader, &cancel).unwrap();
        assert!(only_discovery.block.contains("<skillDiscovery>"));
        assert!(!only_discovery.block.contains("<skill id="));
        live.enabled.insert("debugging".into(), false);
        assert!(
            scope
                .select_unrestricted("continue", &mut live)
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
