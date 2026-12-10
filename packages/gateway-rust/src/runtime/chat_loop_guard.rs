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
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    io::{self, Read},
    num::NonZeroU16,
    path::{Path, PathBuf},
    sync::LazyLock,
    time::{Duration, Instant},
};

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

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LoopGuard {
    digest: String,
    count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    base_commit: Option<String>,
    taken_at: String,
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

fn digest_of(entries: &BTreeMap<String, String>) -> String {
    let mut paths: Vec<_> = entries.keys().collect();
    paths.sort_unstable_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    let mut hash = Sha256::new();
    for path in paths {
        hash.update(path.as_bytes());
        hash.update(b"\0");
        hash.update(entries[path].as_bytes());
        hash.update(b"\n");
    }
    format!("{:x}", hash.finalize())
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
    let session_key = format!("{:x}", Sha256::digest(session.as_bytes()));
    let target = format!("{session_key}-{digest}.json");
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
