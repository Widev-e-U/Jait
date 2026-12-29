//! Capture the files that already existed when a chat's checks were configured.
//! The caller must authorize the local workspace before capture and compare-and-set
//! the session metadata before publishing the guard summary.

use super::{
    blocking::BlockingLane,
    git_mount::{find_git, git_environment},
};
use crate::{
    execution::process_runner::{ProcessCancellation, ProcessPool, ProcessRequest},
    integrations::skills::filesystem::Directory,
    security::{path_guard::PathGuard, scoped_file::ScopedFileRoot},
};
use regex::RegexSet;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    io::{self, Read},
    num::NonZeroU16,
    path::{Path, PathBuf},
    sync::LazyLock,
    time::{Duration, Instant},
};

mod source;

const MAX_FILES: usize = 5_000;
const MAX_WALK_ENTRIES: usize = 50_000;
const MAX_GIT_OUTPUT: usize = 16 * 1024 * 1024;
const MAX_SNAPSHOT_BYTES: usize = 32 * 1024 * 1024;
const MAX_HASH_TIME: Duration = Duration::from_secs(15);
const SKIPPED: &[&str] = &[
    "node_modules",
    ".git",
    ".jait",
    "dist",
    "build",
    "target",
    ".venv",
    "venv",
    "__pycache__",
    "coverage",
];
static PROTECTED: LazyLock<RegexSet> = LazyLock::new(|| {
    RegexSet::new([
        r"(^|/)(tests?|__tests__|specs?)/",
        r"\.(test|spec)\.[cm]?[jt]sx?$",
        r"(^|/)test_[^/]+\.py$",
        r"_test\.(py|go|rs)$",
        r"(^|/)conftest\.py$",
        r"(^|/)(vitest|jest|playwright|karma|mocha)\.config\.[^/]+$",
        r"(^|/)(pytest\.ini|tox\.ini|\.mocharc[^/]*)$",
    ])
    .expect("fixed protected file patterns")
});

#[derive(Clone)]
pub(crate) struct LoopGuardStore {
    state_dir: PathBuf,
    filesystem: BlockingLane,
    processes: ProcessPool,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LoopGuard {
    digest: String,
    count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    base_commit: Option<String>,
    taken_at: String,
}

#[derive(Serialize)]
pub(crate) struct LoopGuardVerification {
    pub(crate) passed: bool,
    pub(crate) changed: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) reason: Option<String>,
}

impl LoopGuardVerification {
    fn failed(reason: &str) -> Self {
        Self {
            passed: false,
            changed: vec![],
            reason: Some(reason.into()),
        }
    }
}

impl LoopGuardStore {
    pub(crate) fn new(state_dir: PathBuf) -> Self {
        let concurrency = NonZeroU16::new(2).unwrap();
        Self {
            state_dir,
            filesystem: BlockingLane::new(concurrency),
            processes: ProcessPool::new(concurrency),
        }
    }

    pub(crate) fn filesystem(&self) -> BlockingLane {
        self.filesystem.clone()
    }

    pub(crate) async fn capture(
        &self,
        root: PathBuf,
        scope: std::sync::Arc<ScopedFileRoot>,
        session: String,
    ) -> io::Result<LoopGuard> {
        let policy = self
            .filesystem
            .run({
                let root = root.clone();
                move || -> io::Result<_> {
                    let policy = PathGuard::new(&root, &[], false)?;
                    policy.validate(".").map_err(|_| {
                        io::Error::new(
                            io::ErrorKind::PermissionDenied,
                            "Checks need a gateway-local project directory",
                        )
                    })?;
                    Ok(policy)
                }
            })
            .await??;
        let (paths, head) = self.git_snapshot_inputs(&root, &scope).await?;
        let state_dir = self.state_dir.clone();
        self.filesystem
            .run(move || {
                let mut paths = match paths {
                    Some(output) => output
                        .split(|&byte| byte == 0)
                        .filter_map(|path| std::str::from_utf8(path).ok())
                        .filter(|path| is_protected(path) && policy.is_allowed(path))
                        .map(str::to_owned)
                        .collect(),
                    None => protected_files(&scope, &policy)?,
                };
                paths.sort_unstable();
                paths.dedup();
                if paths.len() > MAX_FILES {
                    return Err(io::Error::other(format!(
                        "Too many test files to protect ({} > {MAX_FILES})",
                        paths.len(),
                    )));
                }
                let deadline = Instant::now() + MAX_HASH_TIME;
                let mut entries = BTreeMap::new();
                for path in paths {
                    match hash_file(&scope, Path::new(&path), deadline) {
                        Ok(hash) => {
                            entries.insert(path, hash);
                        }
                        Err(error)
                            if matches!(
                                error.kind(),
                                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                            ) || error.raw_os_error() == Some(libc::ELOOP) => {}
                        Err(error) => return Err(error),
                    }
                }
                let digest = digest_of(&entries);
                save_entries(&state_dir, &session, &digest, &entries)?;
                let base_commit = head.and_then(|bytes| {
                    let value = std::str::from_utf8(&bytes).ok()?.trim();
                    ((7..=64).contains(&value.len())
                        && value
                            .bytes()
                            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')))
                    .then(|| value.to_owned())
                });
                Ok(LoopGuard {
                    digest,
                    count: entries.len(),
                    base_commit,
                    taken_at: chrono::Utc::now()
                        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
                })
            })
            .await?
    }

    /// Compare a persisted snapshot after the caller has authorized the workspace.
    pub(crate) async fn verify(
        &self,
        root: PathBuf,
        scope: std::sync::Arc<ScopedFileRoot>,
        session: String,
        loop_id: String,
        guard: Option<LoopGuard>,
    ) -> io::Result<LoopGuardVerification> {
        let Some(guard) = guard else {
            return Ok(LoopGuardVerification::failed(
                "Existing test files were not snapshotted when the goal started. Ask the user to reset the goal checks.",
            ));
        };
        let state_dir = self.state_dir.clone();
        self.filesystem
            .run(move || {
                let Ok(entries) = load_entries(&state_dir, &session, &loop_id, &guard) else {
                    return Ok(LoopGuardVerification::failed(
                        "The protected-file snapshot is missing or altered. Ask the user to reset the goal checks.",
                    ));
                };
                let policy = PathGuard::new(&root, &[], false)?;
                let deadline = Instant::now() + MAX_HASH_TIME;
                let mut count = 0;
                let mut changed = Vec::new();
                for name in sorted_paths(&entries) {
                    if !is_protected(name) || !policy.is_allowed(name) {
                        return Ok(LoopGuardVerification::failed(
                            "The protected-file snapshot contains a path outside the allowed test scope. Ask the user to reset the goal checks.",
                        ));
                    }
                    if Instant::now() >= deadline {
                        return Ok(LoopGuardVerification::failed(
                            "Verifying protected test files timed out.",
                        ));
                    }
                    match hash_file(&scope, Path::new(name), deadline) {
                        Ok(current) if current == entries[name] => continue,
                        Err(error) if error.kind() == io::ErrorKind::TimedOut => {
                            return Ok(LoopGuardVerification::failed(
                                "Verifying protected test files timed out.",
                            ));
                        }
                        _ => {}
                    }
                    count += 1;
                    if changed.len() < 20 {
                        changed.push(name.clone());
                    }
                }
                Ok(LoopGuardVerification {
                    passed: count == 0,
                    changed,
                    reason: (count > 0).then(|| {
                        format!("{count} existing test or test-config file(s) were modified or deleted")
                    }),
                })
            })
            .await?
    }

    async fn git_snapshot_inputs(
        &self,
        root: &Path,
        scope: &ScopedFileRoot,
    ) -> io::Result<(Option<Vec<u8>>, Option<Vec<u8>>)> {
        let Some(git) = find_git() else {
            return Ok((None, None));
        };
        let git_dir = match scope.open_directory(Path::new(".git")) {
            Ok(directory) => directory,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                ) || error.raw_os_error() == Some(libc::ELOOP) =>
            {
                return Ok((None, None));
            }
            Err(error) => return Err(error),
        };
        let cwd = scope.child_working_directory();
        let repository = git_dir.child_working_directory();
        let (paths, head) = tokio::join!(
            self.git(
                &git,
                root,
                &cwd,
                &repository,
                &[
                    "ls-files",
                    "-z",
                    "--cached",
                    "--others",
                    "--exclude-standard"
                ]
            ),
            self.git(
                &git,
                root,
                &cwd,
                &repository,
                &["rev-parse", "--verify", "HEAD"]
            ),
        );
        Ok((paths?, head.unwrap_or_default()))
    }

    async fn git(
        &self,
        git: &Path,
        root: &Path,
        cwd: &Path,
        repository: &Path,
        args: &[&str],
    ) -> io::Result<Option<Vec<u8>>> {
        let mut environment =
            git_environment(root, Default::default(), &[("submodule.recurse", "false")]);
        environment.insert("GIT_ALLOW_PROTOCOL".into(), String::new());
        environment.insert("GIT_NO_LAZY_FETCH".into(), "1".into());
        environment.insert("GIT_OPTIONAL_LOCKS".into(), "0".into());
        let result = self
            .processes
            .run_captured(
                ProcessRequest {
                    argv: [
                        git.to_string_lossy().into_owned(),
                        format!("--git-dir={}", repository.display()),
                        format!("--work-tree={}", cwd.display()),
                    ]
                    .into_iter()
                    .chain(args.iter().map(|arg| (*arg).to_owned()))
                    .collect(),
                    cwd: cwd.to_owned(),
                    environment,
                    input: None,
                    timeout: Duration::from_secs(15),
                    output_limit: MAX_GIT_OUTPUT,
                },
                ProcessCancellation::default(),
            )
            .await?;
        if result.truncated || result.timed_out || result.cancelled {
            return Err(io::Error::other(
                "Could not finish listing protected project files",
            ));
        }
        Ok((result.exit_code == Some(0)).then_some(result.stdout))
    }
}

fn is_protected(path: &str) -> bool {
    !path.split('/').any(|part| SKIPPED.contains(&part))
        && PROTECTED.is_match(&path.to_ascii_lowercase())
}

fn protected_files(scope: &ScopedFileRoot, policy: &PathGuard) -> io::Result<Vec<String>> {
    let mut pending = vec![PathBuf::new()];
    let mut paths = Vec::new();
    let mut remaining = MAX_WALK_ENTRIES;
    while let Some(directory) = pending.pop() {
        scope.visit_dir(&directory, |entry| {
            remaining = remaining.checked_sub(1).ok_or_else(|| {
                io::Error::other("Too many project entries to protect test files")
            })?;
            let name = entry.file_name();
            let path = directory.join(&name);
            let Some(relative) = path.to_str().filter(|path| policy.is_allowed(path)) else {
                return Ok(());
            };
            let kind = entry.file_type()?;
            if kind.is_dir() && !name.to_str().is_some_and(|name| SKIPPED.contains(&name)) {
                pending.push(path);
            } else if kind.is_file() && is_protected(relative) {
                paths.push(relative.to_owned());
            }
            Ok(())
        })?;
    }
    Ok(paths)
}

fn hash_file(scope: &ScopedFileRoot, path: &Path, deadline: Instant) -> io::Result<String> {
    let mut file = scope.open_regular(path)?;
    let mut hash = Sha256::new();
    let mut buffer = [0; 64 * 1024];
    loop {
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "Protecting test files timed out",
            ));
        }
        let read = file.read(&mut buffer)?;
        if read == 0 {
            return Ok(format!("{:x}", hash.finalize()));
        }
        hash.update(&buffer[..read]);
    }
}

fn sorted_paths(entries: &BTreeMap<String, String>) -> Vec<&String> {
    let mut paths: Vec<_> = entries.keys().collect();
    paths.sort_unstable_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    paths
}

fn digest_of(entries: &BTreeMap<String, String>) -> String {
    let mut hash = Sha256::new();
    for path in sorted_paths(entries) {
        hash.update(path.as_bytes());
        hash.update(b"\0");
        hash.update(entries[path].as_bytes());
        hash.update(b"\n");
    }
    format!("{:x}", hash.finalize())
}

fn snapshot_name(session: &str, digest: &str) -> String {
    let session_key = format!("{:x}", Sha256::digest(session.as_bytes()));
    format!("{session_key}-{digest}.json")
}

fn is_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn load_entries(
    state_dir: &Path,
    session: &str,
    loop_id: &str,
    guard: &LoopGuard,
) -> io::Result<BTreeMap<String, String>> {
    let invalid = || io::Error::other("Invalid protected-file snapshot");
    if !is_digest(&guard.digest) || guard.count > MAX_FILES {
        return Err(invalid());
    }
    let store = Directory::open(state_dir)?.child("loop-guards", false)?;
    store.ensure_owned()?;
    let data =
        match store.read_single_link(&snapshot_name(session, &guard.digest), MAX_SNAPSHOT_BYTES) {
            Ok(data) => data,
            Err(error)
                if error.kind() == io::ErrorKind::NotFound
                    && (1..=200).contains(&loop_id.len())
                    && loop_id.bytes().all(|byte| {
                        byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')
                    }) =>
            {
                // TypeScript used the loop UUID by itself. Accept a pre-existing
                // snapshot only when its digest also matches the saved summary.
                store.read_single_link(&format!("{loop_id}.json"), MAX_SNAPSHOT_BYTES)?
            }
            Err(error) => return Err(error),
        };
    let entries: BTreeMap<String, String> = serde_json::from_slice(&data)?;
    if entries.len() != guard.count
        || !entries.values().all(|hash| is_digest(hash))
        || digest_of(&entries) != guard.digest
    {
        return Err(invalid());
    }
    Ok(entries)
}

fn save_entries(
    state_dir: &Path,
    session: &str,
    digest: &str,
    entries: &BTreeMap<String, String>,
) -> io::Result<()> {
    let state = Directory::open(state_dir)?;
    let store = state.child("loop-guards", true)?;
    store.ensure_owned()?;
    let target = snapshot_name(session, digest);
    let data = serde_json::to_vec(entries)?;
    if data.len() > MAX_SNAPSHOT_BYTES {
        return Err(io::Error::other("Protected-file snapshot is too large"));
    }
    let temporary = format!("snapshot-{}.tmp", uuid::Uuid::new_v4());
    let result = store
        .write_new(&temporary, &data)
        .and_then(|()| store.rename(&temporary, &store, &target, true))
        .and_then(|()| store.sync());
    if result.is_err() {
        let _ = store.remove_file(&temporary);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protected_paths_match_loop_check_rules() {
        assert_eq!(MAX_FILES, 5_000);
        assert_eq!(MAX_WALK_ENTRIES, 50_000);
        for path in [
            "test/data",
            "app/__tests__/input",
            "Specs/sample",
            "src/view.SPEC.mtsx",
            "test_login.py",
            "a/b_test.rs",
            "a/x_test.go",
            "conftest.py",
            "playwright.config.ts",
            "pkg/pytest.ini",
            "tox.ini",
            "x/.mocharc.json",
        ] {
            assert!(is_protected(path), "{path}");
        }
        for path in [
            "contest/data",
            "src/test.ts",
            "src/a.test.js.bak",
            "foo_test.pyc",
        ] {
            assert!(!is_protected(path), "{path}");
        }
        for dir in SKIPPED {
            assert!(!is_protected(&format!("project/{dir}/tests/action.rs")));
        }
    }

    #[tokio::test]
    async fn stored_guard_accepts_only_the_saved_baseline() {
        let parent = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/gateway-rust/loop-guard-fixtures")
            .join(uuid::Uuid::new_v4().to_string());
        let state = parent.join("state");
        let workspace = parent.join("workspace");
        std::fs::create_dir_all(&state).unwrap();
        std::fs::create_dir_all(workspace.join("tests")).unwrap();
        let state = state.canonicalize().unwrap();
        let workspace = workspace.canonicalize().unwrap();
        let existing = workspace.join("tests/original.txt");
        std::fs::write(&existing, b"protected baseline\n").unwrap();
        let session = "fixture-session";
        let loop_id = "fixture-loop";
        let store = LoopGuardStore::new(state.clone());
        let directory = std::sync::Arc::new(ScopedFileRoot::open_canonical(&workspace).unwrap());
        let guard = store
            .capture(workspace.clone(), directory.clone(), session.into())
            .await
            .unwrap();
        let baseline = serde_json::to_value(&guard).unwrap();
        let snapshot = state
            .join("loop-guards")
            .join(snapshot_name(session, &guard.digest));
        let legacy = state.join("loop-guards").join(format!("{loop_id}.json"));
        let verify = || {
            store.verify(
                workspace.clone(),
                directory.clone(),
                session.into(),
                loop_id.into(),
                Some(serde_json::from_value(baseline.clone()).unwrap()),
            )
        };

        std::fs::write(workspace.join("tests/new.txt"), b"new test\n").unwrap();
        assert!(verify().await.unwrap().passed);
        std::fs::write(&existing, b"changed\n").unwrap();
        let changed = verify().await.unwrap();
        assert!(!changed.passed);
        assert_eq!(changed.changed, ["tests/original.txt"]);
        std::fs::remove_file(&existing).unwrap();
        assert_eq!(verify().await.unwrap().changed, ["tests/original.txt"]);

        let outside = parent.join("outside.txt");
        std::fs::write(&outside, b"protected baseline\n").unwrap();
        std::os::unix::fs::symlink(&outside, &existing).unwrap();
        let symlinked = verify().await.unwrap();
        assert!(!symlinked.passed);
        assert_eq!(symlinked.changed, ["tests/original.txt"]);
        std::fs::remove_file(&existing).unwrap();
        std::fs::write(&existing, b"protected baseline\n").unwrap();

        std::fs::rename(&snapshot, &legacy).unwrap();
        assert!(verify().await.unwrap().passed);
        std::os::unix::fs::symlink(&legacy, &snapshot).unwrap();
        assert!(!verify().await.unwrap().passed);
        std::fs::remove_file(&snapshot).unwrap();
        std::fs::write(&snapshot, b"{}").unwrap();
        assert!(!verify().await.unwrap().passed);
        std::fs::remove_file(&snapshot).unwrap();
        std::fs::remove_file(&legacy).unwrap();
        let missing = verify().await.unwrap();
        assert!(!missing.passed);
        assert!(missing.changed.is_empty());
        assert!(
            missing
                .reason
                .as_deref()
                .unwrap()
                .contains("missing or altered")
        );
        std::fs::remove_dir_all(parent).unwrap();
    }
}
