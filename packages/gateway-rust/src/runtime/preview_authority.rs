//! One explicit consent decision authorizes one local preview launch.
use super::{blocking::BlockingLane, preview_origin_relay::loopback_destinations};
use crate::{
    db::{
        identifiers::uuidv7,
        worker::{DatabaseWorker, OperationError},
    },
    execution::process_runner::ProcessRequest,
    integrations::skills::filesystem::Directory,
    routes::auth::AuthState,
    security::{
        consent_manager::{ConsentManager, ConsentRequestPolicy, DecisionVia, RequestConsent},
        contracts::Risk,
        sandbox_manager::PreviewBrowserAuthority,
        tool_permissions::{ConsentLevel, PolicySource},
    },
    services::{
        preview_process::{ApprovedPreviewLaunch, LaunchAuthority, PreviewLaunch},
        preview_runner::ProjectSnapshot,
        projects::ProjectService,
        sessions::{SessionRecord, SessionService},
    },
    tools::core_io::HostError,
};
use futures_util::future::BoxFuture;
use serde_json::json;
use std::{
    collections::HashSet,
    fs,
    future::Future,
    io,
    os::unix::fs::MetadataExt,
    path::{Component, Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

const PROMPT_TIMEOUT_MS: f64 = 25_000.0;
const SESSION_LOOKUP_TIMEOUT: Duration = Duration::from_secs(1);
const LIFETIME: Duration = Duration::from_secs(30 * 60);
const MAX_COMMAND_BYTES: usize = 4096;

/// Rechecks the local chat bound to a managed browser. The caller supplies the
/// authenticated owner and chat from an admitted launch and retains responsibility
/// for the preview generation, origin, local Docker host and launch consent.
pub struct LocalPreviewSessionAuthority {
    database: DatabaseWorker,
    owner: String,
    session_id: String,
}

impl LocalPreviewSessionAuthority {
    pub fn new(database: DatabaseWorker, owner: String, session_id: String) -> Self {
        Self {
            database,
            owner,
            session_id,
        }
    }

    pub async fn capture_allowed(&self) -> bool {
        let owner = self.owner.clone();
        let session_id = self.session_id.clone();
        let check = self.database.run(move |db| {
            let session = require_local_session(db, &owner, &session_id)?;
            let Some(metadata) = session.metadata else {
                return Ok(true);
            };
            let metadata: serde_json::Value = serde_json::from_str(&metadata)?;
            // Missing flags are legacy non-private chats. A malformed privacy
            // flag is never a grant to read page content.
            Ok(metadata.is_object()
                && metadata
                    .get("secretSafe")
                    .is_none_or(|value| value == false))
        });
        matches!(
            tokio::time::timeout(SESSION_LOOKUP_TIMEOUT, check).await,
            Ok(Ok(true))
        )
    }
}

impl PreviewBrowserAuthority for LocalPreviewSessionAuthority {
    fn authorize_start(&self) -> BoxFuture<'_, Result<(), HostError>> {
        let owner = self.owner.clone();
        let session_id = self.session_id.clone();
        Box::pin(async move {
            let check = self
                .database
                .run(move |db| require_local_session(db, &owner, &session_id).map(|_| ()));
            match tokio::time::timeout(SESSION_LOOKUP_TIMEOUT, check).await {
                Ok(Ok(())) => Ok(()),
                _ => Err(HostError::Error(
                    "Preview chat is no longer authorized".into(),
                )),
            }
        })
    }
}

fn require_local_session(
    db: &rusqlite::Connection,
    owner: &str,
    session_id: &str,
) -> Result<SessionRecord, OperationError> {
    if owner.trim().is_empty() || session_id.trim().is_empty() {
        return Err(scope_denied().into());
    }
    let session = SessionService::new(db)
        .get(session_id, Some(owner))?
        .filter(|session| session.status.as_deref() == Some("active"))
        .ok_or_else(scope_denied)?;
    if !session.has_local_node() {
        return Err(scope_denied().into());
    }
    Ok(session)
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct LocalWorkspaceBinding {
    project_id: String,
    project_root: String,
    session_path: Option<String>,
}

impl LocalWorkspaceBinding {
    fn load(
        db: &rusqlite::Connection,
        owner: &str,
        session_id: &str,
    ) -> Result<Self, OperationError> {
        let session = require_local_session(db, owner, session_id)?;
        let project_id = session.project_id.ok_or_else(scope_denied)?;
        let project = ProjectService::new(db)
            .get(&project_id, Some(owner))?
            .filter(|project| project.status.as_deref() == Some("active"))
            .filter(|project| project.node_id.as_deref() == Some("gateway"))
            .ok_or_else(scope_denied)?;
        Ok(Self {
            project_id,
            project_root: project.root_path.ok_or_else(scope_denied)?,
            session_path: session.project_path,
        })
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn is_current(
        &self,
        db: &rusqlite::Connection,
        owner: &str,
        session_id: &str,
    ) -> bool {
        Self::load(db, owner, session_id).is_ok_and(|current| &current == self)
    }
}

/// Resolves only active, owned gateway projects. No working-directory fallback.
#[derive(Clone)]
pub struct LocalPreviewScope {
    auth: AuthState,
    filesystem: BlockingLane,
}

impl LocalPreviewScope {
    pub fn new(auth: AuthState, filesystem: BlockingLane) -> Self {
        Self { auth, filesystem }
    }

    pub async fn resolve(
        &self,
        owner: String,
        session_id: String,
        requested: Option<PathBuf>,
    ) -> io::Result<PathBuf> {
        self.with_project(owner, session_id, requested, |_, _, selected| Ok(selected))
            .await
    }

    /// Keep a descriptor for the authorized directory across an asynchronous check.
    #[cfg(target_os = "linux")]
    pub(crate) async fn pin(
        &self,
        owner: String,
        session_id: String,
        requested: PathBuf,
    ) -> io::Result<PinnedLocalWorkspace> {
        self.with_project(owner, session_id, Some(requested), |binding, _, path| {
            let directory = crate::security::scoped_file::ScopedFileRoot::open_canonical(&path)?;
            Ok(PinnedLocalWorkspace {
                binding,
                path,
                directory: Arc::new(directory),
            })
        })
        .await
    }

    /// Collect development metadata only within the authorized session directory.
    pub async fn snapshot(
        &self,
        owner: String,
        session_id: String,
        requested: Option<PathBuf>,
    ) -> io::Result<ProjectSnapshot> {
        self.with_project(owner, session_id, requested, |_, session, selected| {
            project_snapshot(session, selected)
        })
        .await
    }

    async fn with_project<T: Send + 'static>(
        &self,
        owner: String,
        session_id: String,
        requested: Option<PathBuf>,
        operation: impl FnOnce(LocalWorkspaceBinding, PathBuf, PathBuf) -> io::Result<T>
        + Send
        + 'static,
    ) -> io::Result<T> {
        let binding = self
            .auth
            .with_database(move |db| Ok(LocalWorkspaceBinding::load(db, &owner, &session_id)?))
            .await
            .map_err(|_| scope_denied())?;

        self.filesystem
            .run(move || {
                let project_root = canonical_directory(Path::new(&binding.project_root))?;
                let session_root = match binding
                    .session_path
                    .as_deref()
                    .filter(|path| !path.is_empty())
                {
                    Some(path) => canonical_directory(Path::new(path))?,
                    None => project_root.clone(),
                };
                let selected = match requested {
                    Some(path) => canonical_directory(&path)?,
                    None => session_root.clone(),
                };
                if !session_root.starts_with(&project_root) || !selected.starts_with(&session_root)
                {
                    return Err(scope_denied());
                }
                operation(binding, session_root, selected)
            })
            .await?
    }

    pub fn launch_authority(&self, consent: ConsentManager) -> LaunchAuthority {
        let scope = self.clone();
        local_launch_authority(consent, move |launch| {
            let scope = scope.clone();
            async move {
                let root = scope
                    .resolve(
                        launch.owner_id,
                        launch.session_id,
                        Some(launch.root.clone()),
                    )
                    .await?;
                if root != launch.root {
                    return Err(scope_denied());
                }
                Ok(())
            }
        })
    }
}

#[cfg(target_os = "linux")]
pub(crate) struct PinnedLocalWorkspace {
    pub(crate) binding: LocalWorkspaceBinding,
    pub(crate) path: PathBuf,
    pub(crate) directory: Arc<crate::security::scoped_file::ScopedFileRoot>,
}

#[cfg(target_os = "linux")]
impl PinnedLocalWorkspace {
    pub(crate) fn matches(&self, current: &Self) -> io::Result<bool> {
        Ok(self.path == current.path && self.directory.same_directory(&current.directory)?)
    }
}

const LOCK_FILES: &[&str] = &[
    "bun.lock",
    "bun.lockb",
    "pnpm-lock.yaml",
    "package-lock.json",
];
const FRAMEWORK_FILES: &[&str] = &[
    "vite.config.ts",
    "vite.config.js",
    "next.config.ts",
    "next.config.js",
    "next.config.mjs",
    "nuxt.config.ts",
    "nuxt.config.js",
    "astro.config.mjs",
    "astro.config.ts",
];
const MANIFEST_LIMIT: usize = 512 * 1024;
const WORKSPACE_ENTRIES_LIMIT: usize = 64;
const DIRECTORY_DEPTH_LIMIT: usize = 64;

fn find_markers(directory: &Directory, names: &[&str]) -> io::Result<HashSet<String>> {
    let mut found = HashSet::new();
    for &name in names {
        if directory.exists(name)? {
            found.insert(name.to_owned());
        }
    }
    Ok(found)
}

fn read_snapshot(
    directory: &Directory,
    root: PathBuf,
    ancestor_locks: Vec<HashSet<String>>,
) -> io::Result<ProjectSnapshot> {
    let package = match directory.read_single_link("package.json", MANIFEST_LIMIT) {
        Ok(data) => serde_json::from_slice(&data).ok(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    let mut files = find_markers(directory, LOCK_FILES)?;
    files.extend(find_markers(directory, FRAMEWORK_FILES)?);
    Ok(ProjectSnapshot {
        root,
        package,
        files,
        ancestor_locks,
        applications: Vec::new(),
    })
}

fn project_snapshot(session_root: PathBuf, selected: PathBuf) -> io::Result<ProjectSnapshot> {
    let relative = selected
        .strip_prefix(&session_root)
        .map_err(|_| scope_denied())?;
    let mut directory = Directory::open(&session_root)?;
    let mut ancestor_locks = Vec::new();
    for (depth, component) in relative.components().enumerate() {
        if depth >= DIRECTORY_DEPTH_LIMIT {
            return Err(io::Error::other("Preview project path is too deep"));
        }
        let Component::Normal(name) = component else {
            return Err(scope_denied());
        };
        ancestor_locks.push(find_markers(&directory, LOCK_FILES)?);
        directory = directory.child(name.to_str().ok_or_else(scope_denied)?, false)?;
    }
    ancestor_locks.reverse();
    let mut snapshot = read_snapshot(&directory, selected, ancestor_locks)?;
    if snapshot
        .package
        .as_ref()
        .and_then(|package| package.get("workspaces"))
        .is_none()
        || crate::services::preview_runner::detect_framework(&snapshot, None).is_some()
    {
        return Ok(snapshot);
    }
    if !directory.exists("apps")? {
        return Ok(snapshot);
    }
    let apps = directory.child("apps", false)?;
    let mut inherited_locks = vec![
        find_markers(&apps, LOCK_FILES)?,
        find_markers(&directory, LOCK_FILES)?,
    ];
    inherited_locks.extend(snapshot.ancestor_locks.iter().cloned());
    for name in apps.names(WORKSPACE_ENTRIES_LIMIT)? {
        let app = match apps.child(&name, false) {
            Ok(app) => app,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotADirectory | io::ErrorKind::NotFound
                ) || error.raw_os_error() == Some(libc::ELOOP) =>
            {
                continue;
            }
            Err(error) => return Err(error),
        };
        snapshot.applications.push(read_snapshot(
            &app,
            snapshot.root.join("apps").join(name),
            inherited_locks.clone(),
        )?);
    }
    Ok(snapshot)
}

fn canonical_directory(path: &Path) -> io::Result<PathBuf> {
    if !path.is_absolute() {
        return Err(scope_denied());
    }
    let canonical = path.canonicalize().map_err(|_| scope_denied())?;
    if !fs::metadata(&canonical).is_ok_and(|metadata| metadata.is_dir()) {
        return Err(scope_denied());
    }
    Ok(canonical)
}

fn scope_denied() -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        "Preview project is no longer authorized",
    )
}

struct PendingPreviewConsent {
    manager: ConsentManager,
    id: String,
}

impl Drop for PendingPreviewConsent {
    fn drop(&mut self) {
        if let Some(claim) = self.manager.claim_cancelled(&self.id) {
            let manager = self.manager.clone();
            tokio::task::spawn_blocking(move || {
                let _ = manager.finalize_cancelled(claim);
            });
        }
    }
}

/// `check_scope` checks the current owner, session and allowed project root for
/// the exact launch. It must be bounded and safe to call on the spawn path.
pub fn local_launch_authority<F>(
    consent: ConsentManager,
    check_scope: impl Fn(PreviewLaunch) -> F + Send + Sync + 'static,
) -> LaunchAuthority
where
    F: Future<Output = io::Result<()>> + Send + 'static,
{
    let check_scope = Arc::new(check_scope);
    Arc::new(move |launch| {
        let consent = consent.clone();
        let check_scope = check_scope.clone();
        Box::pin(async move {
            let addresses = loopback_destinations(&launch.url, launch.port)?;
            if launch.command.is_empty()
                || launch.command.len() > MAX_COMMAND_BYTES
                || launch.command.contains('\0')
            {
                return Err("Invalid preview command".into());
            }
            check_scope(launch.clone())
                .await
                .map_err(|_| "Preview project is no longer authorized")?;
            let identity = directory_identity(&launch.root)
                .map_err(|_| "Preview project directory is unavailable")?;
            let mut environment: std::collections::HashMap<String, String> =
                ["PATH", "LANG", "LC_ALL"]
                    .into_iter()
                    .filter_map(|key| std::env::var(key).ok().map(|value| (key.into(), value)))
                    .collect();
            environment.insert("PORT".into(), launch.port.to_string());
            environment.insert("HOST".into(), "localhost".into());
            environment.insert("HOSTNAME".into(), "localhost".into());
            environment.insert("BROWSER".into(), "none".into());
            let process = ProcessRequest {
                argv: vec!["/bin/sh".into(), "-c".into(), launch.command.clone()],
                cwd: launch.root.clone(),
                environment,
                input: None,
                timeout: LIFETIME,
                output_limit: 256 * 1024,
            };
            let action_id = format!("preview-start:{}", uuidv7());
            let description = "Run a local project command as the gateway user";
            let mut handle = consent.request_consent(RequestConsent {
                action_id: action_id.clone(),
                tool_name: "preview.start".into(),
                session_id: launch.session_id.clone(),
                summary: description.into(),
                preview: json!({
                    "command": launch.command,
                    "projectRoot": launch.root,
                    "destination": launch.url.as_str(),
                    "node": "local",
                })
                .as_object()
                .expect("preview consent fields form an object")
                .clone(),
                risk: Risk::High,
                policy: ConsentRequestPolicy {
                    consent_level: ConsentLevel::Dangerous,
                    description: description.into(),
                    known_tool: true,
                    source: PolicySource::Profile,
                },
                timeout_ms: Some(PROMPT_TIMEOUT_MS),
            })?;
            let pending = PendingPreviewConsent {
                manager: consent,
                id: handle.id.clone(),
            };
            let decision = handle.wait().await?;
            if !decision.approved
                || decision.request_id != pending.id
                || decision.action_id != action_id
                || !matches!(
                    decision.decided_via,
                    DecisionVia::Click | DecisionVia::Voice
                )
            {
                return Err("Preview launch was not explicitly approved".into());
            }
            let exact = Arc::new(process.clone());
            Ok(ApprovedPreviewLaunch {
                process,
                addresses,
                expires_at: Instant::now() + LIFETIME,
                revalidate: Box::new(move |request| {
                    let scope = check_scope(launch.clone());
                    let exact = exact.clone();
                    Box::pin(async move {
                        scope.await?;
                        if request.cwd != exact.cwd
                            || request.argv != exact.argv
                            || request.environment != exact.environment
                            || request.input != exact.input
                            || request.timeout != exact.timeout
                            || request.output_limit != exact.output_limit
                            || directory_identity(&exact.cwd)? != identity
                        {
                            return Err(io::Error::new(
                                io::ErrorKind::PermissionDenied,
                                "Preview launch changed after approval",
                            ));
                        }
                        Ok(())
                    })
                }),
            })
        })
    })
}

fn directory_identity(root: &Path) -> io::Result<(u64, u64)> {
    let metadata = fs::symlink_metadata(root)?;
    if !metadata.is_dir() || root.canonicalize()? != root {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Preview requires a canonical directory",
        ));
    }
    Ok((metadata.dev(), metadata.ino()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        path::PathBuf,
        sync::atomic::{AtomicBool, Ordering},
    };
    use url::Url;

    struct Fixture(PathBuf);

    impl Fixture {
        fn new() -> Self {
            let directory = std::env::var_os("JAIT_DISPOSABLE_DIR")
                .map(PathBuf::from)
                .unwrap_or_else(|| {
                    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.jait/artifacts/disposable")
                })
                .join(format!("preview-authority-{}", uuidv7()));
            fs::create_dir_all(&directory).unwrap();
            Self(directory.canonicalize().unwrap())
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn launch(root: PathBuf) -> PreviewLaunch {
        PreviewLaunch {
            owner_id: "preview-owner".into(),
            session_id: "preview-session".into(),
            root,
            command: "printf 'preview ready'".into(),
            url: Url::parse("http://localhost:4321/ready").unwrap(),
            port: 4321,
        }
    }

    #[tokio::test]
    async fn preview_scope_rechecks_owner_node_and_canonical_path() {
        use crate::{
            db::migrate_database,
            services::{projects::CreateProject, sessions::CreateSession},
        };
        use std::{num::NonZeroU16, os::unix::fs::symlink};

        let fixture = Fixture::new();
        let project_root = fixture.0.join("project");
        let workspace = project_root.join("workspace");
        let outside = fixture.0.join("outside");
        fs::create_dir_all(&workspace).unwrap();
        fs::create_dir(&outside).unwrap();
        symlink(&outside, workspace.join("escape")).unwrap();
        let frontend = workspace.join("apps/frontend");
        fs::create_dir_all(&frontend).unwrap();
        fs::write(project_root.join("pnpm-lock.yaml"), "out of scope").unwrap();
        fs::write(workspace.join("bun.lock"), "workspace lock").unwrap();
        fs::write(
            workspace.join("package.json"),
            r#"{"workspaces":["apps/*"]}"#,
        )
        .unwrap();
        fs::write(
            frontend.join("package.json"),
            r#"{"scripts":{"dev":"vite"},"devDependencies":{"vite":"*"}}"#,
        )
        .unwrap();
        symlink(&outside, workspace.join("apps/escaped-app")).unwrap();
        fs::write(workspace.join("apps/README.md"), "not an app").unwrap();

        let db = rusqlite::Connection::open_in_memory().unwrap();
        migrate_database(&db).unwrap();
        db.execute_batch("INSERT INTO users(id,username,password_hash,created_at,updated_at) VALUES ('owner','owner','fixture','now','now'),('other','other','fixture','now','now');").unwrap();
        let project = ProjectService::new(&db)
            .create(CreateProject {
                user_id: Some("owner".into()),
                title: Some("Local fixture".into()),
                root_path: Some(project_root.to_str().unwrap().into()),
                node_id: Some("gateway".into()),
                ..Default::default()
            })
            .unwrap();
        let session = SessionService::new(&db)
            .create(CreateSession {
                user_id: Some("owner".into()),
                project_id: Some(project.id),
                project_path: Some(workspace.to_str().unwrap().into()),
                ..Default::default()
            })
            .unwrap()
            .id;
        let auth = AuthState::new(db, "preview-test-secret".repeat(3)).unwrap();
        let scope =
            LocalPreviewScope::new(auth.clone(), BlockingLane::new(NonZeroU16::new(1).unwrap()));
        assert_eq!(
            scope
                .resolve("owner".into(), session.clone(), None)
                .await
                .unwrap(),
            workspace
        );
        assert!(
            scope
                .resolve("other".into(), session.clone(), None)
                .await
                .is_err()
        );
        for path in [
            project_root,
            workspace.join("escape"),
            PathBuf::from("relative"),
        ] {
            assert!(
                scope
                    .resolve("owner".into(), session.clone(), Some(path))
                    .await
                    .is_err()
            );
        }
        let snapshot = scope
            .snapshot("owner".into(), session.clone(), None)
            .await
            .unwrap();
        assert_eq!(snapshot.applications.len(), 1);
        assert!(snapshot.ancestor_locks.is_empty());
        let frontend_snapshot =
            crate::services::preview_runner::resolve_preview_project(&snapshot).unwrap();
        assert_eq!(frontend_snapshot.root, frontend);
        assert_eq!(
            crate::services::preview_runner::detect_preview_command(
                frontend_snapshot,
                None,
                4900,
                None
            )
            .unwrap(),
            "bun run vite --host 0.0.0.0 --port 4900"
        );
        fs::remove_file(frontend.join("package.json")).unwrap();
        fs::write(outside.join("package.json"), "{}").unwrap();
        symlink(outside.join("package.json"), frontend.join("package.json")).unwrap();
        assert!(
            scope
                .snapshot("owner".into(), session.clone(), Some(frontend))
                .await
                .is_err()
        );
        #[cfg(target_os = "linux")]
        {
            let pinned = scope
                .pin("owner".into(), session.clone(), workspace.clone())
                .await
                .unwrap();
            let same = scope
                .pin("owner".into(), session.clone(), workspace.clone())
                .await
                .unwrap();
            assert!(pinned.matches(&same).unwrap());
            fs::rename(&workspace, fixture.0.join("old-workspace")).unwrap();
            fs::create_dir(&workspace).unwrap();
            let replacement = scope
                .pin("owner".into(), session.clone(), workspace.clone())
                .await
                .unwrap();
            assert!(!pinned.matches(&replacement).unwrap());
        }
        let changed_session = session.clone();
        auth.with_database(move |db| {
            SessionService::new(db).update_chat_selection(
                &changed_session,
                json!({"nodeId": "remote-node"}).as_object().unwrap(),
                Some("owner"),
            )?;
            Ok(())
        })
        .await
        .unwrap();
        assert!(scope.resolve("owner".into(), session, None).await.is_err());
        auth.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn preview_browser_authority_reads_the_current_local_chat() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        crate::db::migrate_database(&db).unwrap();
        db.execute_batch(
            "INSERT INTO users(id,username,password_hash,created_at,updated_at) VALUES
                ('owner','owner','fixture','now','now'),('other','other','fixture','now','now');
             INSERT INTO sessions(id,user_id,created_at,last_active_at,status)
                VALUES ('chat','owner','now','now','active');",
        )
        .unwrap();
        let database = DatabaseWorker::new(db, std::num::NonZeroU16::new(4).unwrap()).unwrap();
        let authority =
            LocalPreviewSessionAuthority::new(database.clone(), "owner".into(), "chat".into());
        assert!(authority.authorize_start().await.is_ok());
        for (owner, chat) in [("other", "chat"), ("", "chat"), ("owner", "missing")] {
            let unauthorized =
                LocalPreviewSessionAuthority::new(database.clone(), owner.into(), chat.into());
            assert!(unauthorized.authorize_start().await.is_err());
        }

        for (metadata, authorized) in [
            (r#"{"chat":{"nodeId":"paired-node"}}"#, false),
            (r#"{"chat":{"nodeId":true}}"#, false),
            ("invalid JSON", false),
            (r#"{"chat":{"nodeId":null}}"#, true),
            (r#"{"chat":{"nodeId":"gateway"}}"#, true),
        ] {
            database
                .run(move |db| {
                    db.execute(
                        "UPDATE sessions SET metadata=?1 WHERE id='chat'",
                        [metadata],
                    )?;
                    Ok(())
                })
                .await
                .unwrap();
            assert_eq!(authority.authorize_start().await.is_ok(), authorized);
        }

        for change in [
            "UPDATE sessions SET status='archived' WHERE id='chat'",
            "UPDATE sessions SET status='active',user_id='other' WHERE id='chat'",
            "DELETE FROM sessions WHERE id='chat'",
        ] {
            database
                .run(move |db| {
                    db.execute_batch(change)?;
                    Ok(())
                })
                .await
                .unwrap();
            assert!(authority.authorize_start().await.is_err());
        }
        database.shutdown().await.unwrap();
        assert!(authority.authorize_start().await.is_err());
    }

    async fn pending_request(
        consent: &ConsentManager,
    ) -> crate::security::consent_manager::ConsentRequest {
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                if let Some(request) = consent.list_pending(Some("preview-session")).first() {
                    return request.snapshot();
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("an owned preview prompt must be queued")
    }

    #[tokio::test]
    async fn exact_consent_requires_an_explicit_decision_and_live_scope() {
        let fixture = Fixture::new();
        let root = fixture.0.join("project");
        fs::create_dir(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let consent = ConsentManager::default();
        let revoked = Arc::new(AtomicBool::new(false));
        let scope = revoked.clone();
        let authority = local_launch_authority(consent.clone(), move |launch| {
            let scope = scope.clone();
            async move {
                if launch.owner_id == "preview-owner"
                    && launch.session_id == "preview-session"
                    && !scope.load(Ordering::Acquire)
                {
                    Ok(())
                } else {
                    Err(io::ErrorKind::PermissionDenied.into())
                }
            }
        });
        let mut foreign = launch(root.clone());
        foreign.owner_id = "other-owner".into();
        assert!((authority)(foreign).await.is_err());
        assert_eq!(consent.pending_count(), 0);

        let automatic = tokio::spawn((authority)(launch(root.clone())));
        let request = pending_request(&consent).await;
        assert!(
            consent
                .approve(&request.id, Some(DecisionVia::Auto), None)
                .unwrap()
        );
        assert!(automatic.await.unwrap().is_err());

        let explicit = tokio::spawn((authority)(launch(root.clone())));
        let request = pending_request(&consent).await;
        assert_eq!(request.tool_name, "preview.start");
        assert_eq!(request.preview["projectRoot"], json!(root));
        assert_eq!(request.preview["command"], "printf 'preview ready'");
        assert_eq!(
            request.preview["destination"],
            "http://localhost:4321/ready"
        );
        assert!(
            consent
                .approve(&request.id, Some(DecisionVia::Click), None)
                .unwrap()
        );
        let approval = explicit.await.unwrap().unwrap();
        assert!((approval.revalidate)(&approval.process).await.is_ok());
        let mut changed = approval.process.clone();
        changed.argv.push("different".into());
        assert!((approval.revalidate)(&changed).await.is_err());
        revoked.store(true, Ordering::Release);
        assert!((approval.revalidate)(&approval.process).await.is_err());
        revoked.store(false, Ordering::Release);
        fs::rename(&root, fixture.0.join("old-project")).unwrap();
        fs::create_dir(&root).unwrap();
        assert!((approval.revalidate)(&approval.process).await.is_err());
    }

    #[tokio::test]
    async fn cancelling_launch_removes_its_unanswered_prompt() {
        let fixture = Fixture::new();
        let consent = ConsentManager::default();
        let authority = local_launch_authority(consent.clone(), |_| async { Ok(()) });
        let task = tokio::spawn((authority)(launch(fixture.0.clone())));
        let request = pending_request(&consent).await;
        task.abort();
        assert!(task.await.err().unwrap().is_cancelled());
        assert_eq!(consent.pending_count(), 0);
        assert!(
            !consent
                .approve(&request.id, Some(DecisionVia::Click), None)
                .unwrap()
        );
    }
}
