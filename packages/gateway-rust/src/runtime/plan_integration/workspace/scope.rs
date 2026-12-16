//! Include committed changes, the index and the live task directory in
//! scope checks. Assemble a tree from pinned files without staging anything.
use super::{CHANGED, Result, Snapshot, TaskClaims, Workspace};
use git2::{Diff, DiffOptions, Index, IndexEntry, IndexTime};
use std::{collections::BTreeSet, path::Path};

const SCOPE: &str = "A changed file is outside the task's writes or is protected.";
const IGNORED: &str = "A declared output is ignored by Git and cannot be integrated.";
const BOUNDS: &str = "Too many files or too much data to verify safely.";
const INVALID: &str = "An output is not an ordinary, singly linked file in this task's workspace.";

fn collect(diff: Diff<'_>, paths: &mut BTreeSet<String>, claims: &TaskClaims) -> Result<()> {
    for delta in diff.deltas() {
        for file in [delta.old_file(), delta.new_file()] {
            let path = file.path().and_then(Path::to_str).ok_or(SCOPE)?;
            if !claims.permits_write(path) {
                return Err(SCOPE);
            }
            paths.insert(path.to_owned());
            if paths.len() > 5000 {
                return Err(BOUNDS);
            }
        }
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn contents(workspace: &Workspace, path: &Path) -> Result<Option<(Vec<u8>, u32)>> {
    use std::{io::Read, os::unix::fs::MetadataExt};
    let root = &workspace.directory;
    let file = match root.open_regular(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(INVALID),
    };
    let before = file.metadata().map_err(|_| INVALID)?;
    let limit = 16 * 1024 * 1024;
    if before.len() > limit {
        return Err(BOUNDS);
    }
    let mut bytes = Vec::new();
    (&file)
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| INVALID)?;
    let after = file.metadata().map_err(|_| INVALID)?;
    if bytes.len() as u64 != before.len()
        || after.len() != before.len()
        || after.nlink() != 1
        || before.ctime() != after.ctime()
        || before.ctime_nsec() != after.ctime_nsec()
    {
        return Err(CHANGED);
    }
    Ok(Some((
        bytes,
        if before.mode() & 0o100 == 0 {
            0o100644
        } else {
            0o100755
        },
    )))
}

#[cfg(not(target_os = "linux"))]
fn contents(_workspace: &Workspace, _path: &Path) -> Result<Option<(Vec<u8>, u32)>> {
    Err(INVALID)
}

impl Workspace {
    pub(super) fn inspect(&self, claims: &TaskClaims, reported: &[String]) -> Result<Snapshot> {
        if !self.writing {
            return Err(CHANGED);
        }
        let repo = self.open()?;
        let base = repo
            .find_commit(self.base)
            .and_then(|c| c.tree())
            .map_err(|_| CHANGED)?;
        let head = repo
            .find_commit(self.task_head)
            .and_then(|c| c.tree())
            .map_err(|_| CHANGED)?;
        let index = repo.index().map_err(|_| CHANGED)?;
        if index.has_conflicts() {
            return Err(CHANGED);
        }
        let mut paths = BTreeSet::new();
        let mut options = DiffOptions::new();
        options
            .include_untracked(true)
            .recurse_untracked_dirs(true)
            .include_typechange(true);
        collect(
            repo.diff_tree_to_tree(Some(&base), Some(&head), None)
                .map_err(|_| CHANGED)?,
            &mut paths,
            claims,
        )?;
        collect(
            repo.diff_tree_to_index(Some(&head), Some(&index), None)
                .map_err(|_| CHANGED)?,
            &mut paths,
            claims,
        )?;
        collect(
            repo.diff_index_to_workdir(Some(&index), Some(&mut options))
                .map_err(|_| CHANGED)?,
            &mut paths,
            claims,
        )?;
        for name in claims.writes.iter().chain(reported) {
            if name == "." || name.starts_with("name:") {
                continue;
            }
            if !claims.permits_write(name) {
                return Err(SCOPE);
            }
            let path = Path::new(name);
            if index.get_path(path, 0).is_none()
                && self.path.join(path).is_file()
                && repo.status_should_ignore(path).map_err(|_| CHANGED)?
            {
                return Err(IGNORED);
            }
        }
        let mut next = Index::new().map_err(|_| CHANGED)?;
        next.read_tree(&head).map_err(|_| CHANGED)?;
        let mut deleted = Vec::new();
        let mut total = 0usize;
        for name in &paths {
            let path = Path::new(name);
            let Some((bytes, mode)) = contents(self, path)? else {
                if next.get_path(path, 0).is_some() {
                    next.remove_path(path).map_err(|_| CHANGED)?;
                }
                deleted.push(name.clone());
                continue;
            };
            total = total.saturating_add(bytes.len());
            if total > 128 * 1024 * 1024 {
                return Err(BOUNDS);
            }
            let oid = repo.blob(&bytes).map_err(|_| CHANGED)?;
            let stamp = IndexTime::new(0, 0);
            let entry = IndexEntry {
                ctime: stamp,
                mtime: stamp,
                dev: 0,
                ino: 0,
                mode,
                uid: 0,
                gid: 0,
                file_size: bytes.len() as u32,
                id: oid,
                flags: 0,
                flags_extended: 0,
                path: name.as_bytes().to_vec(),
            };
            next.add(&entry).map_err(|_| CHANGED)?;
        }
        let tree = next.write_tree_to(&repo).map_err(|_| CHANGED)?;
        // Empty/hidden index changes cannot introduce an uninspected path.
        let candidate = repo.find_tree(tree).map_err(|_| CHANGED)?;
        let mut final_paths = BTreeSet::new();
        collect(
            repo.diff_tree_to_tree(Some(&base), Some(&candidate), None)
                .map_err(|_| CHANGED)?,
            &mut final_paths,
            claims,
        )?;
        if !final_paths.is_subset(&paths) {
            return Err(CHANGED);
        }
        #[cfg(target_os = "linux")]
        self.verify_identity()?;
        Ok(Snapshot {
            tree,
            changed: paths.into_iter().collect(),
            deleted,
        })
    }
}
