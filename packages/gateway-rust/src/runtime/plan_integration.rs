//! Review branch inspection and integration scoped to an owned project checkout.
use super::git_mount::{find_git, git_environment};
use crate::execution::process_runner::{ProcessCancellation, ProcessPool, ProcessRequest};
use serde::Serialize;
use std::{
    collections::HashSet,
    num::NonZeroU16,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{fs, sync::Semaphore};

const MAX_LISTED_FILES: usize = 200;

#[derive(Clone)]
pub(crate) struct PlanIntegration {
    project: PathBuf,
    worktrees: PathBuf,
    admissions: Arc<Semaphore>,
    mutations: Arc<Mutex<HashSet<PathBuf>>>,
}

struct CheckoutMutation {
    checkout: PathBuf,
    active: Arc<Mutex<HashSet<PathBuf>>>,
}

impl Drop for CheckoutMutation {
    fn drop(&mut self) {
        if let Ok(mut active) = self.active.lock() {
            active.remove(&self.checkout);
        }
    }
}

pub(crate) enum IntegrationError {
    Unavailable,
    Busy,
    Cancelled,
    Git,
    Conflict(String),
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ApplyView {
    run_id: String,
    branch: String,
    target_branch: String,
    merged: bool,
    head: String,
    cleanup: Option<CleanupView>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CleanupView {
    removed: Vec<String>,
    kept: Vec<String>,
    deleted_branches: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct IntegrationView {
    run_id: String,
    exists: bool,
    branch: String,
    head: Option<String>,
    target_branch: Option<String>,
    target_head: Option<String>,
    applied: bool,
    commits_ahead: usize,
    changed_files: Vec<String>,
    changed_files_omitted: usize,
    worktrees: usize,
}

impl PlanIntegration {
    pub(crate) fn new(project: PathBuf, state: &Path) -> Self {
        Self {
            project,
            worktrees: state.join("worktrees/workflows"),
            admissions: Arc::new(Semaphore::new(4)),
            mutations: Arc::new(Mutex::new(HashSet::new())),
        }
    }

    pub(crate) async fn status(
        &self,
        run: &str,
        path: &Path,
    ) -> Result<IntegrationView, IntegrationError> {
        use IntegrationError::{Busy, Git, Unavailable};
        if !path.is_absolute()
            || run.is_empty()
            || !run
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return Err(Unavailable);
        }
        let _permit = self.admissions.try_acquire().map_err(|_| Busy)?;
        let project = fs::canonicalize(&self.project)
            .await
            .map_err(|_| Unavailable)?;
        let checkout = fs::canonicalize(path).await.map_err(|_| Unavailable)?;
        let git_dir = checkout.join(".git");
        if !checkout.starts_with(&project)
            || !fs::symlink_metadata(&git_dir)
                .await
                .is_ok_and(|metadata| metadata.is_dir())
            || !matches!(fs::symlink_metadata(git_dir.join("commondir")).await,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound)
        {
            return Err(Unavailable);
        }
        let program = find_git().ok_or(Git)?.to_string_lossy().into_owned();
        let mut environment = git_environment(&checkout, Default::default(), &[]);
        environment.insert("GIT_ALLOW_PROTOCOL".into(), String::new());
        environment.insert("GIT_NO_LAZY_FETCH".into(), "1".into());
        environment.insert("GIT_OPTIONAL_LOCKS".into(), "0".into());
        // A dropped request may close a process pool while terminating its child.
        let pool = ProcessPool::new(NonZeroU16::MIN);
        let git = |args: Vec<String>, absent: Option<i32>| {
            let request = ProcessRequest {
                argv: [vec![program.clone(), "--git-dir=.git".into()], args].concat(),
                cwd: checkout.clone(),
                environment: environment.clone(),
                input: None,
                timeout: Duration::from_secs(10),
                output_limit: 2 * 1024 * 1024,
            };
            let pool = &pool;
            async move {
                let result = pool
                    .run_captured(request, ProcessCancellation::default())
                    .await
                    .map_err(|_| Git)?;
                if result.timed_out || result.truncated || result.cancelled {
                    return Err(Git);
                }
                match result.exit_code {
                    Some(0) => Ok(Some(String::from_utf8_lossy(&result.stdout).into_owned())),
                    Some(code) if Some(code) == absent => Ok(None),
                    _ => Err(Git),
                }
            }
        };
        let text = |args: &[&str]| args.iter().map(|arg| (*arg).to_owned()).collect();
        let branch = format!("jait/wf/{run}/integration");
        let reference = format!("refs/heads/{branch}^{{commit}}");
        let target_branch = git(
            text(&["symbolic-ref", "--quiet", "--short", "HEAD"]),
            Some(1),
        )
        .await?
        .map(|name| name.trim().into());
        let target_head = git(
            text(&["rev-parse", "--verify", "--quiet", "HEAD^{commit}"]),
            Some(1),
        )
        .await?
        .map(|sha| sha.trim().to_owned());
        let head = git(
            text(&["rev-parse", "--verify", "--quiet", &reference]),
            Some(1),
        )
        .await?
        .map(|sha| sha.trim().to_owned());
        let mut view = IntegrationView {
            run_id: run.into(),
            exists: head.is_some(),
            branch,
            head,
            target_branch,
            target_head,
            applied: false,
            commits_ahead: 0,
            changed_files: Vec::new(),
            changed_files_omitted: 0,
            worktrees: self.worktree_count(run).await,
        };
        if let (Some(target), Some(head)) = (&view.target_head, &view.head) {
            view.applied = git(
                text(&["merge-base", "--is-ancestor", head, target]),
                Some(1),
            )
            .await?
            .is_some();
            let range = format!("{target}..{head}");
            view.commits_ahead = git(text(&["rev-list", "--count", &range]), None)
                .await?
                .and_then(|count| count.trim().parse().ok())
                .ok_or(Git)?;
            if let Some(base) = git(text(&["merge-base", target, head]), Some(1)).await? {
                let files = git(
                    text(&[
                        "diff",
                        "--no-ext-diff",
                        "--no-textconv",
                        "--name-only",
                        "-z",
                        base.trim(),
                        head,
                        "--",
                    ]),
                    None,
                )
                .await?
                .ok_or(Git)?;
                for file in files.split_terminator('\0') {
                    if view.changed_files.len() < MAX_LISTED_FILES {
                        view.changed_files.push(file.to_owned());
                    } else {
                        view.changed_files_omitted += 1;
                    }
                }
            }
        }
        Ok(view)
    }

    async fn worktree_count(&self, run: &str) -> usize {
        let root = self.worktrees.join(run);
        for path in [
            self.worktrees.parent().expect("managed worktree parent"),
            &self.worktrees,
            &root,
        ] {
            if !fs::symlink_metadata(path)
                .await
                .is_ok_and(|metadata| metadata.is_dir())
            {
                return 0;
            }
        }
        let Ok(mut entries) = fs::read_dir(root).await else {
            return 0;
        };
        let mut count = 0;
        while let Ok(Some(entry)) = entries.next_entry().await {
            if entry.file_type().await.is_ok_and(|kind| kind.is_dir())
                && fs::symlink_metadata(entry.path().join(".git"))
                    .await
                    .is_ok_and(|metadata| metadata.is_dir() || metadata.is_file())
            {
                count += 1;
            }
        }
        count
    }

    async fn reserve_checkout(
        &self,
        run: &str,
        path: &Path,
        cancellation: &ProcessCancellation,
    ) -> Result<CheckoutMutation, IntegrationError> {
        use IntegrationError::{Busy, Git, Unavailable};
        check_cancellation(cancellation)?;
        if !path.is_absolute()
            || run.is_empty()
            || !run
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return Err(Unavailable);
        }
        let project = fs::canonicalize(&self.project)
            .await
            .map_err(|_| Unavailable)?;
        let checkout = fs::canonicalize(path).await.map_err(|_| Unavailable)?;
        let git_dir = checkout.join(".git");
        if !checkout.starts_with(&project)
            || !fs::symlink_metadata(&git_dir)
                .await
                .is_ok_and(|metadata| metadata.is_dir())
            || !matches!(fs::symlink_metadata(git_dir.join("commondir")).await,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound)
        {
            return Err(Unavailable);
        }
        let mut active = self.mutations.lock().map_err(|_| Git)?;
        if !active.insert(checkout.clone()) {
            return Err(Busy);
        }
        Ok(CheckoutMutation {
            checkout,
            active: self.mutations.clone(),
        })
    }

    pub(crate) async fn apply(
        &self,
        run: &str,
        path: &Path,
        cleanup: bool,
        cancellation: &ProcessCancellation,
    ) -> Result<ApplyView, IntegrationError> {
        use IntegrationError::{Busy, Conflict, Git};
        let _permit = self.admissions.try_acquire().map_err(|_| Busy)?;
        let reservation = self.reserve_checkout(run, path, cancellation).await?;
        let checkout = &reservation.checkout;
        let git = LocalGit::new(checkout, Duration::from_secs(15))?;
        let branch = format!("jait/wf/{run}/integration");
        let reference = format!("refs/heads/{branch}^{{commit}}");
        let (code, review_head) = git
            .run(checkout, &["rev-parse", "--verify", "--quiet", &reference])
            .await?;
        if code != Some(0) {
            return Err(Conflict("this run has no review branch to apply".into()));
        }
        let (code, target) = git
            .run(checkout, &["symbolic-ref", "--quiet", "--short", "HEAD"])
            .await?;
        let target = target.trim();
        if code != Some(0) || target.is_empty() {
            return Err(Conflict(
                "the repository checkout is not on a branch; check out the branch to apply into"
                    .into(),
            ));
        }
        if target.starts_with("jait/wf/") {
            return Err(Conflict(
                "the checkout is on a workflow branch; check out your own branch first".into(),
            ));
        }
        let merge_head = checkout.join(".git/MERGE_HEAD");
        if fs::try_exists(&merge_head).await.map_err(|_| Git)? {
            return Err(Conflict(
                "the repository checkout has a merge in progress; finish or abort it first".into(),
            ));
        }
        let (code, dirty) = git
            .run(checkout, &["status", "--porcelain", "--untracked-files=no"])
            .await?;
        if code != Some(0) {
            return Err(Git);
        }
        if !dirty.trim().is_empty() {
            return Err(Conflict("the repository checkout has uncommitted changes to tracked files; commit or stash them first".into()));
        }
        let before = git.head(checkout).await?;
        let (code, _) = git
            .run(
                checkout,
                &["merge-base", "--is-ancestor", review_head.trim(), &before],
            )
            .await?;
        let head = match code {
            Some(0) => before.clone(),
            Some(1) => {
                let mut merge = Vec::new();
                let identity = git
                    .run(checkout, &["config", "--get", "user.email"])
                    .await?;
                if !matches!(identity, (Some(0), email) if !email.trim().is_empty()) {
                    merge.extend([
                        "-c",
                        "user.name=Jait Workflow",
                        "-c",
                        "user.email=workflow@jait.invalid",
                    ]);
                }
                let message = format!("Apply workflow run {run}");
                merge.extend(["merge", "--no-ff", "--no-edit", "-m", &message, &branch]);
                check_cancellation(cancellation)?;
                // Finish any merge or conflict rollback once Git has started writing.
                let result = git.run(checkout, &merge).await;
                if !matches!(&result, Ok((Some(0), _))) {
                    if fs::try_exists(&merge_head).await.map_err(|_| Git)? {
                        let conflicts = git
                            .run(checkout, &["diff", "--name-only", "--diff-filter=U", "-z"])
                            .await;
                        let (code, _) = git.run(checkout, &["merge", "--abort"]).await?;
                        if code != Some(0) {
                            return Err(Git);
                        }
                        if let Ok((Some(0), paths)) = conflicts {
                            let paths = paths.split_terminator('\0').collect::<Vec<_>>();
                            return Err(Conflict(format!(
                                "applying the review branch conflicts in {} file(s): {}; the checkout is unchanged",
                                paths.len(),
                                paths
                                    .iter()
                                    .take(20)
                                    .copied()
                                    .collect::<Vec<_>>()
                                    .join(", "),
                            )));
                        }
                    }
                    result?;
                    return Err(Conflict("Could not merge the review branch".into()));
                }
                git.head(checkout).await?
            }
            _ => return Err(Git),
        };
        let cleanup = if cleanup && !cancellation.is_cancelled() {
            match self
                .cleanup_checkout(run, checkout, false, cancellation)
                .await
            {
                Ok(cleanup) => Some(cleanup),
                Err(IntegrationError::Cancelled) => None,
                Err(error) => return Err(error),
            }
        } else {
            None
        };
        Ok(ApplyView {
            run_id: run.into(),
            branch,
            target_branch: target.to_owned(),
            merged: head != before,
            head,
            cleanup,
        })
    }

    pub(crate) async fn cleanup(
        &self,
        run: &str,
        path: &Path,
        delete_merged_branches: bool,
        cancellation: &ProcessCancellation,
    ) -> Result<CleanupView, IntegrationError> {
        let _permit = self
            .admissions
            .try_acquire()
            .map_err(|_| IntegrationError::Busy)?;
        let reservation = self.reserve_checkout(run, path, cancellation).await?;
        self.cleanup_checkout(
            run,
            &reservation.checkout,
            delete_merged_branches,
            cancellation,
        )
        .await
    }

    async fn cleanup_checkout(
        &self,
        run: &str,
        checkout: &Path,
        delete_merged_branches: bool,
        cancellation: &ProcessCancellation,
    ) -> Result<CleanupView, IntegrationError> {
        let git = LocalGit::new(checkout, Duration::from_secs(10))?;
        let mut removed = Vec::new();
        let mut kept = Vec::new();
        let root = self.worktrees.join(run);
        if fs::symlink_metadata(&root).await.is_ok_and(|m| m.is_dir())
            && let Ok(mut entries) = fs::read_dir(&root).await
        {
            let mut worktrees = Vec::new();
            while let Ok(Some(entry)) = entries.next_entry().await {
                if entry.file_type().await.is_ok_and(|kind| kind.is_dir()) {
                    worktrees.push(entry.path());
                }
            }
            // Remove task worktrees before removing the review worktree.
            worktrees.sort_by(|left, right| {
                let review =
                    |path: &Path| path.file_name().is_some_and(|name| name == "integration");
                review(left)
                    .cmp(&review(right))
                    .then_with(|| left.cmp(right))
            });
            for worktree in worktrees {
                check_cancellation(cancellation)?;
                let report_path = worktree.to_string_lossy().into_owned();
                let Some(path) = worktree.to_str() else {
                    kept.push(report_path);
                    continue;
                };
                let status = git.run(&worktree, &["status", "--porcelain", "-z"]).await;
                let merging = git
                    .run(
                        &worktree,
                        &["rev-parse", "--verify", "--quiet", "MERGE_HEAD"],
                    )
                    .await;
                if !matches!(status, Ok((Some(0), output)) if output.is_empty())
                    || !matches!(merging, Ok((Some(1), _)))
                {
                    kept.push(report_path);
                    continue;
                }
                check_cancellation(cancellation)?;
                if matches!(
                    git.run(checkout, &["worktree", "remove", path]).await,
                    Ok((Some(0), _))
                ) {
                    removed.push(report_path);
                } else {
                    kept.push(report_path);
                }
            }
            if kept.is_empty() {
                check_cancellation(cancellation)?;
                let _ = fs::remove_dir(&root).await;
            }
        }
        let deleted_branches = if delete_merged_branches {
            delete_merged_workflow_branches(&git, checkout, run, cancellation).await?
        } else {
            Vec::new()
        };
        Ok(CleanupView {
            removed,
            kept,
            deleted_branches,
        })
    }
}

async fn delete_merged_workflow_branches(
    git: &LocalGit,
    checkout: &Path,
    run: &str,
    cancellation: &ProcessCancellation,
) -> Result<Vec<String>, IntegrationError> {
    let prefix = format!("refs/heads/jait/wf/{run}/");
    let integration = format!("{prefix}integration");
    let (code, output) = git
        .run(checkout, &["for-each-ref", "--format=%(refname)", &prefix])
        .await?;
    if code != Some(0) {
        return Err(IntegrationError::Git);
    }
    let mut references = output
        .lines()
        .filter(|reference| reference.starts_with(&prefix))
        .collect::<Vec<_>>();
    if !references.contains(&integration.as_str()) {
        return Ok(Vec::new());
    }
    // Task branches must already be in the review branch. The review branch can
    // be deleted after the checkout contains it and all task checks are done.
    references.sort_by_key(|reference| *reference == integration.as_str());
    let mut deleted = Vec::new();
    for reference in references {
        let branch = reference
            .strip_prefix("refs/heads/")
            .expect("workflow branch reference");
        let review = reference == integration;
        let parent = if review { "HEAD" } else { integration.as_str() };
        let (code, _) = git
            .run(
                checkout,
                &["merge-base", "--is-ancestor", reference, parent],
            )
            .await?;
        if code != Some(0) {
            continue;
        }
        let remote = format!("branch.{branch}.remote=.");
        let merge_key = format!("branch.{branch}.merge");
        let merge = format!("{merge_key}={integration}");
        let mut args = Vec::new();
        if !review
            && matches!(
                git.run(checkout, &["config", "--get-all", &merge_key])
                    .await?,
                (Some(1), _)
            )
        {
            // Supply the review branch as the upstream for this command only.
            // Non-forced deletion still protects branches checked out elsewhere.
            args.extend(["-c", remote.as_str(), "-c", merge.as_str()]);
        }
        args.extend(["branch", "-d", branch]);
        check_cancellation(cancellation)?;
        if matches!(git.run(checkout, &args).await?, (Some(0), _)) {
            deleted.push(branch.to_owned());
        }
    }
    Ok(deleted)
}

fn check_cancellation(cancellation: &ProcessCancellation) -> Result<(), IntegrationError> {
    if cancellation.is_cancelled() {
        Err(IntegrationError::Cancelled)
    } else {
        Ok(())
    }
}

struct LocalGit {
    program: String,
    environment: std::collections::HashMap<String, String>,
    pool: ProcessPool,
    timeout: Duration,
}

impl LocalGit {
    fn new(checkout: &Path, timeout: Duration) -> Result<Self, IntegrationError> {
        let program = find_git()
            .ok_or(IntegrationError::Git)?
            .to_string_lossy()
            .into_owned();
        let mut environment = git_environment(checkout, Default::default(), &[]);
        environment.insert("GIT_ALLOW_PROTOCOL".into(), String::new());
        environment.insert("GIT_NO_LAZY_FETCH".into(), "1".into());
        Ok(Self {
            program,
            environment,
            pool: ProcessPool::new(NonZeroU16::MIN),
            timeout,
        })
    }

    async fn run(
        &self,
        cwd: &Path,
        args: &[&str],
    ) -> Result<(Option<i32>, String), IntegrationError> {
        let result = self
            .pool
            .run_captured(
                ProcessRequest {
                    argv: std::iter::once(self.program.clone())
                        .chain(args.iter().map(|arg| (*arg).to_owned()))
                        .collect(),
                    cwd: cwd.to_owned(),
                    environment: self.environment.clone(),
                    input: None,
                    timeout: self.timeout,
                    output_limit: 2 * 1024 * 1024,
                },
                ProcessCancellation::default(),
            )
            .await
            .map_err(|_| IntegrationError::Git)?;
        if result.timed_out || result.truncated || result.cancelled {
            return Err(IntegrationError::Git);
        }
        Ok((
            result.exit_code,
            String::from_utf8_lossy(&result.stdout).into_owned(),
        ))
    }

    async fn head(&self, cwd: &Path) -> Result<String, IntegrationError> {
        let (code, head) = self
            .run(cwd, &["rev-parse", "--verify", "HEAD^{commit}"])
            .await?;
        if code != Some(0) {
            return Err(IntegrationError::Git);
        }
        Ok(head.trim().to_owned())
    }
}
