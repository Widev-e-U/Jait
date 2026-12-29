//! A bounded comparison of the source available to an authorized goal review.

use super::{LoopGuardStore, MAX_FILES, MAX_HASH_TIME, find_git};
use crate::security::{path_guard::PathGuard, scoped_file::ScopedFileRoot};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet, io, os::unix::fs::MetadataExt, path::Path, sync::Arc, time::Instant,
};

const MAX_TRACKED_ENTRIES: usize = 50_000;

impl LoopGuardStore {
    pub(crate) async fn completion_source(
        &self,
        root: &Path,
        scope: Arc<ScopedFileRoot>,
    ) -> Option<[u8; 32]> {
        let git = find_git()?;
        let (git_dir, policy) = self
            .filesystem
            .run({
                let scope = scope.clone();
                let root = root.to_owned();
                move || {
                    let policy = PathGuard::new(&root, &[], false).ok()?;
                    policy.validate(".").ok()?;
                    // An external Git directory would extend the scope of this read.
                    let git_dir = scope.open_directory(Path::new(".git")).ok()?;
                    Some((git_dir, policy))
                }
            })
            .await
            .ok()??;
        let cwd = scope.child_working_directory();
        let repository = git_dir.child_working_directory();
        // These commands only enumerate Git state. Git diff can apply a configured
        // clean filter even when external diff and text conversion are disabled.
        let (head, index, untracked) = tokio::join!(
            self.git(
                &git,
                root,
                &cwd,
                &repository,
                &["rev-parse", "--verify", "HEAD"]
            ),
            self.git(
                &git,
                root,
                &cwd,
                &repository,
                &["ls-files", "-z", "--stage", "--cached"]
            ),
            self.git(
                &git,
                root,
                &cwd,
                &repository,
                &["ls-files", "-z", "--others", "--exclude-standard"]
            ),
        );
        let head = head.ok()??;
        let index = index.ok()??;
        let untracked = untracked.ok()??;
        self.filesystem
            .run(move || source_fingerprint(&scope, &policy, &head, &index, &untracked))
            .await
            .ok()?
    }
}

fn source_fingerprint(
    scope: &ScopedFileRoot,
    policy: &PathGuard,
    head: &[u8],
    index: &[u8],
    untracked: &[u8],
) -> Option<[u8; 32]> {
    let revision = std::str::from_utf8(head).ok()?.trim();
    if !matches!(revision.len(), 40 | 64) || !revision.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return None;
    }
    let mut paths = BTreeSet::new();
    for (number, entry) in git_entries(index)?.enumerate() {
        let (stage, path) = entry.split_once('\t')?;
        // Gitlinks have their own repository and worktree state.
        if number >= MAX_TRACKED_ENTRIES || stage.starts_with("160000 ") {
            return None;
        }
        paths.insert(path);
    }
    for (number, path) in git_entries(untracked)?.enumerate() {
        if number >= MAX_FILES {
            return None;
        }
        paths.insert(path);
    }
    let root = scope.metadata(Path::new(".")).ok()?;
    let mut hash = Sha256::new();
    hash_entry(
        &mut hash,
        policy.project_root().as_os_str().as_encoded_bytes(),
    );
    hash.update(root.dev().to_le_bytes());
    hash.update(root.ino().to_le_bytes());
    hash_entry(&mut hash, revision.as_bytes());
    hash_entry(&mut hash, index);
    let deadline = Instant::now() + MAX_HASH_TIME;
    for path in paths {
        if Instant::now() >= deadline || path.is_empty() || !policy.is_allowed(path) {
            return None;
        }
        hash_entry(&mut hash, path.as_bytes());
        match scope.entry_metadata(Path::new(path)) {
            Ok(info) if info.is_file() || info.is_symlink() => {
                hash.update([1]);
                hash.update(info.dev().to_le_bytes());
                hash.update(info.ino().to_le_bytes());
                hash.update(info.mode().to_le_bytes());
                hash.update(info.size().to_le_bytes());
                hash.update(info.mtime().to_le_bytes());
                hash.update(info.mtime_nsec().to_le_bytes());
                hash.update(info.ctime().to_le_bytes());
                hash.update(info.ctime_nsec().to_le_bytes());
            }
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                ) =>
            {
                hash.update([0]);
            }
            _ => return None,
        }
    }
    Some(hash.finalize().into())
}

fn git_entries(bytes: &[u8]) -> Option<impl Iterator<Item = &str>> {
    if !bytes.is_empty() && bytes.last() != Some(&0) {
        return None;
    }
    Some(std::str::from_utf8(bytes).ok()?.split_terminator('\0'))
}

fn hash_entry(hash: &mut Sha256, value: &[u8]) {
    hash.update((value.len() as u64).to_le_bytes());
    hash.update(value);
}
