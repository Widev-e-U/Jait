//! Managed Git worktrees. Only the operator's explicit apply action may
//! change the checkout. Task commits advance the private review branch.
mod scope;
mod sync;
pub(super) use sync::Reviews;
#[cfg(all(test, target_os = "linux"))]
mod tests;

use super::PlanIntegration;
#[cfg(target_os = "linux")]
use crate::security::scoped_file::ScopedFileRoot;
use crate::{execution::process_runner::ProcessCancellation, services::plan_runs::TaskClaims};
use git2::{
    ErrorCode, Oid, Repository, RepositoryState, Signature, WorktreeAddOptions,
    build::CheckoutBuilder,
};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
};

type Result<T> = std::result::Result<T, &'static str>;
const UNSAFE: &str =
    "The workflow needs an owned local Git checkout and a private worktree directory.";
const CHANGED: &str =
    "The assigned workflow branch or checkout changed. Inspect the worktree before retrying.";
const DIRTY: &str = "The review worktree has uncommitted changes. Inspect it before retrying.";
const STOPPED: &str = "The workflow attempt has stopped.";
const STALE: &str = "The review branch advanced after verification. Inspect and retry the task.";

#[derive(Clone)]
pub(crate) struct Workspace {
    review: std::sync::Arc<sync::Review>,
    _reader: Option<std::sync::Arc<tokio::sync::OwnedRwLockReadGuard<()>>>,
    #[cfg(target_os = "linux")]
    directory: std::sync::Arc<ScopedFileRoot>,
    pub(crate) path: PathBuf,
    pub(crate) writing: bool,
    checkout: PathBuf,
    integration: PathBuf,
    integration_branch: String,
    branch: String,
    base: Oid,
    task_head: Oid,
}

pub(crate) struct Snapshot {
    tree: Oid,
    pub(crate) changed: Vec<String>,
    pub(crate) deleted: Vec<String>,
}

fn slug(id: &str) -> String {
    let safe = id
        .chars()
        .take(40)
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect::<String>();
    format!(
        "t-{safe}-{}",
        &hex::encode(Sha256::digest(id.as_bytes()))[..8]
    )
}

fn check_stop(cancel: &ProcessCancellation) -> Result<()> {
    if cancel.is_cancelled() {
        return Err(STOPPED);
    }
    Ok(())
}
fn exact_dir(path: &Path) -> bool {
    path.is_absolute()
        && fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
        && fs::canonicalize(path).is_ok_and(|canonical| canonical == path)
}

fn private_dir(path: &Path) -> Result<()> {
    if !path.try_exists().map_err(|_| UNSAFE)? {
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(path).map_err(|_| UNSAFE)?;
    }
    if !exact_dir(path) {
        return Err(UNSAFE);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let meta = fs::metadata(path).map_err(|_| UNSAFE)?;
        // SAFETY: geteuid has no arguments or preconditions.
        if meta.uid() != unsafe { libc::geteuid() } || meta.mode() & 0o022 != 0 {
            return Err(UNSAFE);
        }
    }
    Ok(())
}

fn checkout(path: &Path) -> Result<Repository> {
    let git = path.join(".git");
    if !exact_dir(path) || !exact_dir(&git) || fs::symlink_metadata(git.join("commondir")).is_ok() {
        return Err(UNSAFE);
    }
    for component in [
        "objects",
        "refs",
        "refs/heads",
        "worktrees",
        "refs/heads/jait",
        "refs/heads/jait/wf",
    ] {
        let p = git.join(component);
        if p.try_exists().map_err(|_| UNSAFE)? && !exact_dir(&p) {
            return Err(UNSAFE);
        }
    }
    let repo = Repository::open(path).map_err(|_| UNSAFE)?;
    if repo.is_bare()
        || repo.is_worktree()
        || repo.workdir() != Some(path)
        || repo.path() != git
        || repo.commondir() != git
    {
        return Err(UNSAFE);
    }
    Ok(repo)
}

fn local_branch(repo: &Repository, label: &str) -> Result<Oid> {
    let reference = repo
        .find_reference(&format!("refs/heads/{label}"))
        .map_err(|_| CHANGED)?;
    reference.target().ok_or(CHANGED)
}

fn linked(root: &Path, path: &Path, branch: &str) -> Result<Repository> {
    if !exact_dir(path) || !fs::symlink_metadata(path.join(".git")).is_ok_and(|m| m.is_file()) {
        return Err(CHANGED);
    }
    let repo = Repository::open(path).map_err(|_| CHANGED)?;
    if !repo.is_worktree()
        || repo.is_bare()
        || repo.state() != RepositoryState::Clean
        || repo.workdir() != Some(path)
        || repo.commondir() != root.join(".git")
        || repo.path().parent() != Some(root.join(".git/worktrees").as_path())
        || !exact_dir(repo.path())
        || repo.head().map_err(|_| CHANGED)?.name().ok()
            != Some(format!("refs/heads/{branch}").as_str())
    {
        return Err(CHANGED);
    }
    Ok(repo)
}

fn ensure(repo: &Repository, path: &Path, branch: &str, base: Oid) -> Result<Repository> {
    let root = repo.workdir().ok_or(UNSAFE)?;
    if !path.try_exists().map_err(|_| UNSAFE)? {
        if fs::symlink_metadata(path).is_ok() {
            return Err(UNSAFE);
        }
        let reference = match repo.find_reference(&format!("refs/heads/{branch}")) {
            Ok(branch) if branch.target().is_some() => branch,
            Err(e) if e.code() == ErrorCode::NotFound => {
                let start = repo.find_commit(base).map_err(|_| CHANGED)?;
                repo.branch(branch, &start, false)
                    .map_err(|_| CHANGED)?
                    .into_reference()
            }
            _ => return Err(CHANGED),
        };
        let mut options = WorktreeAddOptions::new();
        options.reference(Some(&reference));
        let name = format!(
            "jait-{}",
            &hex::encode(Sha256::digest(branch.as_bytes()))[..24]
        );
        repo.worktree(&name, path, Some(&options))
            .map_err(|_| CHANGED)?;
    }
    linked(root, path, branch)
}

fn ensure_clean(repo: &Repository) -> Result<()> {
    let mut options = git2::StatusOptions::new();
    options.include_untracked(true).recurse_untracked_dirs(true);
    if repo
        .statuses(Some(&mut options))
        .map_err(|_| DIRTY)?
        .is_empty()
    {
        Ok(())
    } else {
        Err(DIRTY)
    }
}

fn advance(
    repo: &Repository,
    branch: &str,
    before: Oid,
    after: Oid,
    cancel: &ProcessCancellation,
) -> Result<()> {
    if before == after {
        return Ok(());
    }
    if !repo.graph_descendant_of(after, before).map_err(|_| STALE)? {
        return Err(STALE);
    }
    let name = format!("refs/heads/{branch}");
    let mut tx = repo.transaction().map_err(|_| CHANGED)?;
    tx.lock_ref(&name).map_err(|_| CHANGED)?;
    if local_branch(repo, branch)? != before
        || repo.head().map_err(|_| CHANGED)?.name().ok() != Some(name.as_str())
    {
        return Err(CHANGED);
    }
    ensure_clean(repo)?;
    check_stop(cancel)?;
    let commit = repo.find_commit(after).map_err(|_| CHANGED)?;
    repo.checkout_tree(commit.as_object(), Some(CheckoutBuilder::new().safe()))
        .map_err(|_| CHANGED)?;
    let sig = Signature::now("Jait workflow", "workflow@localhost").map_err(|_| CHANGED)?;
    tx.set_target(&name, after, Some(&sig), "advance verified workflow")
        .map_err(|_| CHANGED)?;
    tx.commit().map_err(|_| CHANGED)
}

impl PlanIntegration {
    pub(crate) async fn prepare(
        &self,
        checkout_path: PathBuf,
        run: &str,
        task: &str,
        writer: Option<TaskClaims>,
        cancel: ProcessCancellation,
    ) -> Result<Workspace> {
        if run.is_empty()
            || run.len() > 200
            || !run
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        {
            return Err(UNSAFE);
        }
        let run = run.to_owned();
        let task = slug(task);
        let writing = writer.is_some();
        let lease = self.reviews.acquire(&run)?;
        let reader = if writing {
            None
        } else {
            Some(std::sync::Arc::new(tokio::select! {
                biased;
                _=cancel.wait_cancelled()=>return Err(STOPPED),
                guard=lease.access.clone().read_owned()=>guard,
            }))
        };
        let project = self.project.clone();
        let parent = self.worktrees.clone();
        let guard = self.mutations.clone().lock_owned().await;
        tokio::task::spawn_blocking(move || {
            let _guard = guard;
            check_stop(&cancel)?;
            if !checkout_path.starts_with(fs::canonicalize(project).map_err(|_| UNSAFE)?) {
                return Err(UNSAFE);
            }
            let repo = checkout(&checkout_path)?;
            let root = parent.join(&run);
            if root.starts_with(&checkout_path)
                && !repo
                    .status_should_ignore(root.strip_prefix(&checkout_path).map_err(|_| UNSAFE)?)
                    .map_err(|_| UNSAFE)?
            {
                return Err(UNSAFE);
            }
            for dir in [parent.parent().ok_or(UNSAFE)?, &parent, &root] {
                private_dir(dir)?;
            }
            let dir = checkout_path.join(".git/refs/heads/jait/wf").join(&run);
            if dir.try_exists().map_err(|_| UNSAFE)? && !exact_dir(&dir) {
                return Err(UNSAFE);
            }
            let tip = repo
                .head()
                .and_then(|head| head.peel_to_commit())
                .map_err(|_| UNSAFE)?
                .id();
            let integration = root.join("integration");
            let integration_branch = format!("jait/wf/{run}/integration");
            check_stop(&cancel)?;
            let review = ensure(&repo, &integration, &integration_branch, tip)?;
            ensure_clean(&review)?;
            let base = local_branch(&review, &integration_branch)?;
            {
                let mut head = lease.head.lock().map_err(|_| CHANGED)?;
                if *head.get_or_insert(base) != base {
                    return Err(STALE);
                }
            }
            let (path, branch, task_head, common) = if writing {
                check_stop(&cancel)?;
                let path = root.join(&task);
                let branch = format!("jait/wf/{run}/{task}");
                let assigned = ensure(&repo, &path, &branch, base)?;
                let head = local_branch(&assigned, &branch)?;
                let common = if head == base {
                    base
                } else {
                    assigned.merge_base(head, base).map_err(|_| STALE)?
                };
                (path, branch, head, common)
            } else {
                (integration.clone(), integration_branch.clone(), base, base)
            };
            check_stop(&cancel)?;
            #[cfg(target_os = "linux")]
            let directory =
                std::sync::Arc::new(ScopedFileRoot::open_canonical(&path).map_err(|_| UNSAFE)?);
            let mut workspace = Workspace {
                review: lease,
                _reader: reader,
                #[cfg(target_os = "linux")]
                directory,
                checkout: checkout_path,
                path,
                writing,
                integration,
                integration_branch,
                branch,
                base: common,
                task_head,
            };
            workspace.open()?;
            if let Some(claims) = writer {
                // Check leftovers before dispatching a fresh worker on retry.
                workspace.synchronize(&claims, &[], &cancel)?;
                workspace.inspect(&claims, &[])?;
            }
            Ok(workspace)
        })
        .await
        .map_err(|_| CHANGED)?
    }

    pub(crate) async fn integrate(
        &self,
        verification: sync::Verification,
        claims: TaskClaims,
        reported: Vec<String>,
        expected: Snapshot,
        cancel: ProcessCancellation,
    ) -> Result<String> {
        let guard = self.mutations.clone().lock_owned().await;
        tokio::task::spawn_blocking(move || {
            let _guard = guard;
            check_stop(&cancel)?;
            let held = verification;
            let workspace = &held.workspace;
            if !workspace.writing {
                return Err(CHANGED);
            }
            let current = workspace.inspect(&claims, &reported)?;
            if current.tree != expected.tree
                || current.changed != expected.changed
                || current.deleted != expected.deleted
            {
                return Err(CHANGED);
            }
            let review = linked(
                &workspace.checkout,
                &workspace.integration,
                &workspace.integration_branch,
            )?;
            ensure_clean(&review)?;
            if local_branch(&review, &workspace.integration_branch)? != workspace.base {
                return Err(STALE);
            }
            let task = workspace.open()?;
            let next = workspace.checkpoint(
                &task,
                current.tree,
                "Record verified task changes",
                &cancel,
            )?;
            // Only fast-forward a verified tree. A stale base is held for inspection.
            ensure_clean(&task)?;
            let mut head = workspace.review.head.lock().map_err(|_| CHANGED)?;
            if *head != Some(workspace.base) {
                return Err(STALE);
            }
            advance(
                &review,
                &workspace.integration_branch,
                workspace.base,
                next,
                &cancel,
            )?;
            *head = Some(next);
            Ok(next.to_string())
        })
        .await
        .map_err(|_| CHANGED)?
    }
}

impl Workspace {
    #[cfg(target_os = "linux")]
    fn verify_identity(&self) -> Result<()> {
        let now = ScopedFileRoot::open_canonical(&self.path).map_err(|_| CHANGED)?;
        if !self.directory.same_directory(&now).map_err(|_| CHANGED)? {
            return Err(CHANGED);
        }
        Ok(())
    }

    /// Never re-open a path supplied by a provider or a model for a bind.
    /// The original directory is retained for the whole attempt, even if
    /// another process moves or substitutes a checkout after admission.
    #[cfg(target_os = "linux")]
    pub(crate) fn task_directory(&self) -> Result<fs::File> {
        if !self.writing {
            return Err(UNSAFE);
        }
        self.verify_identity()?;
        self.directory.try_clone_directory().map_err(|_| CHANGED)
    }

    fn open(&self) -> Result<Repository> {
        #[cfg(target_os = "linux")]
        self.verify_identity()?;
        checkout(&self.checkout)?;
        let repo = linked(&self.checkout, &self.path, &self.branch)?;
        let expected = self.review.head.lock().map_err(|_| CHANGED)?;
        if local_branch(&repo, &self.branch)? != self.task_head
            || Some(local_branch(&repo, &self.integration_branch)?) != *expected
            || !self.writing && *expected != Some(self.base)
        {
            return Err(STALE);
        }
        Ok(repo)
    }
    pub(crate) async fn current(&self) -> bool {
        let this = self.clone();
        tokio::task::spawn_blocking(move || this.open().is_ok())
            .await
            .unwrap_or(false)
    }
    pub(crate) async fn snapshot(
        &self,
        claims: TaskClaims,
        reported: Vec<String>,
    ) -> Result<Snapshot> {
        let this = self.clone();
        tokio::task::spawn_blocking(move || this.inspect(&claims, &reported))
            .await
            .map_err(|_| CHANGED)?
    }
}
