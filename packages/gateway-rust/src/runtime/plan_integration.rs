//! Review branch inspection and approved changes in an owned project checkout.
mod review;
pub(crate) mod workspace;
use super::git_mount::{find_git, git_environment};
use crate::execution::process_runner::{ProcessCancellation, ProcessPool, ProcessRequest};
pub(crate) use review::IntegrationReview;
use serde::Serialize;
use std::{
    num::NonZeroU16,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::{fs, sync::Semaphore};

const MAX_LISTED_FILES: usize = 200;

#[derive(Clone)]
pub(crate) struct PlanIntegration {
    project: PathBuf,
    worktrees: PathBuf,
    admissions: Arc<Semaphore>,
    mutations: Arc<tokio::sync::Mutex<()>>,
    reviews: Arc<workspace::Reviews>,
}

#[derive(Debug)]
pub(crate) enum IntegrationError {
    Unavailable,
    Busy,
    Git,
    Conflict(String),
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ApplyView {
    run_id: String,
    branch: String,
    target_branch: Option<String>,
    already_applied: bool,
    merged: bool,
    commit: Option<String>,
    cleaned_worktrees: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CleanupView {
    run_id: String,
    removed_worktrees: usize,
    skipped_worktrees: usize,
    deleted_branches: Vec<String>,
}

#[derive(Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct IntegrationView {
    run_id: String,
    pub(crate) exists: bool,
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
            mutations: Arc::default(),
            reviews: Arc::default(),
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

    pub(crate) fn mutation(&self) -> Result<tokio::sync::MutexGuard<'_, ()>, IntegrationError> {
        self.mutations
            .try_lock()
            .map_err(|_| IntegrationError::Busy)
    }

    pub(crate) async fn apply(
        &self,
        run: &str,
        path: &Path,
        cleanup: bool,
    ) -> Result<ApplyView, IntegrationError> {
        let _guard = self.mutation()?;
        self.apply_bound(run, path, cleanup, None, &ProcessCancellation::default())
            .await
    }

    pub(crate) async fn apply_bound(
        &self,
        run: &str,
        path: &Path,
        cleanup: bool,
        review: Option<&IntegrationReview>,
        cancel: &ProcessCancellation,
    ) -> Result<ApplyView, IntegrationError> {
        use IntegrationError::{Busy, Conflict, Git, Unavailable};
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
        let pool = ProcessPool::new(NonZeroU16::MIN);
        let run_git = |args: Vec<String>| {
            let request = ProcessRequest {
                argv: [vec![program.clone()], args].concat(),
                cwd: checkout.clone(),
                environment: environment.clone(),
                input: None,
                timeout: Duration::from_secs(15),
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
                Ok((
                    result.exit_code,
                    String::from_utf8_lossy(&result.stdout).into_owned(),
                ))
            }
        };
        let text = |args: &[&str]| args.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>();
        let branch = format!("jait/wf/{run}/integration");
        let reference = format!("refs/heads/{branch}^{{commit}}");
        let (code, head_out) =
            run_git(text(&["rev-parse", "--verify", "--quiet", &reference])).await?;
        if code != Some(0) {
            return Err(Conflict("Review branch does not exist".into()));
        }
        let head = head_out.trim().to_owned();
        let (_, tb_out) = run_git(text(&["symbolic-ref", "--quiet", "--short", "HEAD"])).await?;
        let target_branch = {
            let trimmed = tb_out.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_owned())
            }
        };
        let (_, target_head_out) =
            run_git(text(&["rev-parse", "--verify", "--quiet", "HEAD^{commit}"])).await?;
        let target_head = target_head_out.trim().to_owned();
        if review
            .is_some_and(|r| !r.matches(&checkout, &head, target_branch.as_deref(), &target_head))
            || cancel.is_cancelled()
        {
            return Err(Conflict(
                "Review branch or checkout changed before applying.".into(),
            ));
        }
        if !matches!(head.len(), 40 | 64) || !head.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(Git);
        }
        if !target_head.is_empty() {
            let (anc_code, _) =
                run_git(text(&["merge-base", "--is-ancestor", &head, &target_head])).await?;
            if anc_code == Some(0) {
                drop(_permit);
                let cleaned = if cleanup {
                    self.cleanup_bound(run, path, false, review, cancel)
                        .await
                        .map_or(0, |c| c.removed_worktrees)
                } else {
                    0
                };
                return Ok(ApplyView {
                    run_id: run.into(),
                    branch,
                    target_branch,
                    already_applied: true,
                    merged: false,
                    commit: Some(target_head),
                    cleaned_worktrees: cleaned,
                });
            }
        }
        // Reject uncommitted changes to tracked files before merging.
        let (dirty_code, dirty_out) =
            run_git(text(&["status", "--porcelain", "--untracked-files=no"])).await?;
        if dirty_code != Some(0) || !dirty_out.trim().is_empty() {
            return Err(Conflict(
                "Repository has uncommitted changes to tracked files".into(),
            ));
        }
        // Merge only the inspected commit. Never resolve a mutable branch name
        // a second time as the content to apply.
        let (current_code, current) =
            run_git(text(&["rev-parse", "--verify", "--quiet", "HEAD^{commit}"])).await?;
        let (source_code, source) =
            run_git(text(&["rev-parse", "--verify", "--quiet", &reference])).await?;
        let (branch_code, current_branch) =
            run_git(text(&["symbolic-ref", "--quiet", "--short", "HEAD"])).await?;
        if current_code != Some(0)
            || current.trim() != target_head
            || source_code != Some(0)
            || source.trim() != head
            || !matches!(branch_code, Some(0 | 1))
            || current_branch.trim() != target_branch.as_deref().unwrap_or_default()
            || cancel.is_cancelled()
        {
            return Err(Conflict(
                "Review branch or checkout changed before applying.".into(),
            ));
        }
        if fs::symlink_metadata(git_dir.join("MERGE_HEAD"))
            .await
            .is_ok()
        {
            return Err(Conflict("Another merge is already in progress.".into()));
        }
        // A merge commit needs an identity even when neither repo nor
        // global config provides one (TS `gitWithIdentity` fallback).
        let (identity_code, identity_out) =
            run_git(text(&["config", "--get", "user.email"])).await?;
        let mut merge_args: Vec<String> = Vec::new();
        if identity_code != Some(0) || identity_out.trim().is_empty() {
            merge_args.extend(text(&[
                "-c",
                "user.name=Jait Workflow",
                "-c",
                "user.email=workflow@jait.invalid",
            ]));
        }
        merge_args.extend(text(&[
            "merge",
            "--no-edit",
            "-m",
            &format!("Merge plan run {run}"),
            &head,
        ]));
        let (merge_code, _) = run_git(merge_args).await?;
        if merge_code != Some(0) {
            if fs::read_to_string(git_dir.join("MERGE_HEAD"))
                .await
                .is_ok_and(|value| value.trim() == head)
            {
                let (aborted, _) = run_git(text(&["merge", "--abort"])).await?;
                if aborted != Some(0) {
                    return Err(Conflict(
                        "Merge failed. Inspect the checkout before retrying.".into(),
                    ));
                }
            }
            return Err(Conflict("Git could not merge the reviewed commit.".into()));
        }
        let (_, new_head) = run_git(text(&["rev-parse", "HEAD"])).await?;
        drop(_permit);
        let cleaned = if cleanup {
            self.cleanup_bound(run, path, false, review, cancel)
                .await
                .map_or(0, |c| c.removed_worktrees)
        } else {
            0
        };
        Ok(ApplyView {
            run_id: run.into(),
            branch,
            target_branch,
            already_applied: false,
            merged: true,
            commit: Some(new_head.trim().to_owned()),
            cleaned_worktrees: cleaned,
        })
    }

    pub(crate) async fn cleanup(
        &self,
        run: &str,
        path: &Path,
        delete_merged_branches: bool,
    ) -> Result<CleanupView, IntegrationError> {
        let _guard = self.mutation()?;
        self.cleanup_bound(
            run,
            path,
            delete_merged_branches,
            None,
            &ProcessCancellation::default(),
        )
        .await
    }

    pub(crate) async fn cleanup_bound(
        &self,
        run: &str,
        path: &Path,
        delete_merged_branches: bool,
        review: Option<&IntegrationReview>,
        cancel: &ProcessCancellation,
    ) -> Result<CleanupView, IntegrationError> {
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
        let pool = ProcessPool::new(NonZeroU16::MIN);
        let run_git_in = |dir: PathBuf, args: Vec<String>| {
            let request = ProcessRequest {
                argv: [vec![program.clone()], args].concat(),
                cwd: dir,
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
                Ok((
                    result.exit_code,
                    String::from_utf8_lossy(&result.stdout).into_owned(),
                ))
            }
        };
        let text = |args: &[&str]| args.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>();
        let mut removed_worktrees = 0usize;
        let mut skipped_worktrees = 0usize;
        let root = self.worktrees.join(run);
        if fs::symlink_metadata(&root).await.is_ok_and(|m| m.is_dir())
            && fs::canonicalize(&root)
                .await
                .is_ok_and(|actual| actual == root)
            && let Ok(mut entries) = fs::read_dir(&root).await
        {
            while let Ok(Some(entry)) = entries.next_entry().await {
                let wt = entry.path();
                if !entry.file_type().await.is_ok_and(|k| k.is_dir()) {
                    continue;
                }
                if cancel.is_cancelled() {
                    return Err(IntegrationError::Conflict("Cleanup cancelled.".into()));
                }
                if !fs::symlink_metadata(wt.join(".git"))
                    .await
                    .is_ok_and(|m| m.is_file())
                    || !fs::canonicalize(&wt).await.is_ok_and(|actual| actual == wt)
                {
                    skipped_worktrees += 1;
                    continue;
                }
                let (common_code, common) = run_git_in(
                    wt.clone(),
                    text(&["rev-parse", "--path-format=absolute", "--git-common-dir"]),
                )
                .await?;
                if common_code != Some(0) || Path::new(common.trim_end()) != git_dir {
                    skipped_worktrees += 1;
                    continue;
                }
                let (st_code, st_out) = run_git_in(
                    wt.clone(),
                    text(&[
                        "status",
                        "--porcelain",
                        "--untracked-files=all",
                        "--ignored=matching",
                    ]),
                )
                .await?;
                if st_code != Some(0) || !st_out.trim().is_empty() {
                    skipped_worktrees += 1;
                    continue;
                }
                let Some(wt_str) = wt.to_str() else {
                    skipped_worktrees += 1;
                    continue;
                };
                if let Some(review) = review {
                    let (name_code, name) =
                        run_git_in(wt.clone(), text(&["symbolic-ref", "--quiet", "HEAD"])).await?;
                    let (head_code, head) = run_git_in(
                        wt.clone(),
                        text(&["rev-parse", "--verify", "HEAD^{commit}"]),
                    )
                    .await?;
                    if name_code != Some(0)
                        || head_code != Some(0)
                        || !review.includes_worktree(wt_str, name.trim(), head.trim())
                    {
                        skipped_worktrees += 1;
                        continue;
                    }
                }
                if cancel.is_cancelled() {
                    return Err(IntegrationError::Conflict("Cleanup cancelled.".into()));
                }
                let wt_str = wt_str.to_owned();
                let (rm_code, _) = run_git_in(
                    checkout.clone(),
                    vec!["worktree".into(), "remove".into(), wt_str],
                )
                .await?;
                if rm_code == Some(0) {
                    removed_worktrees += 1;
                } else {
                    skipped_worktrees += 1;
                }
            }
            if skipped_worktrees == 0 {
                let _ = fs::remove_dir(&root).await;
            }
        }
        let mut deleted_branches = Vec::new();
        if delete_merged_branches {
            let prefix = format!("jait/wf/{run}/");
            let (br_code, br_out) = run_git_in(
                checkout.clone(),
                text(&[
                    "branch",
                    "--merged",
                    "HEAD",
                    "--format=%(refname)%00%(objectname)",
                ]),
            )
            .await?;
            if br_code == Some(0) {
                for record in br_out.lines() {
                    let Some((line, oid)) = record
                        .strip_prefix("refs/heads/")
                        .and_then(|b| b.split_once('\0'))
                    else {
                        continue;
                    };
                    if cancel.is_cancelled() {
                        return Err(IntegrationError::Conflict("Cleanup cancelled.".into()));
                    }
                    if line.starts_with(&prefix)
                        && review.is_none_or(|r| r.includes_branch(line, oid))
                    {
                        let (del_code, _) = run_git_in(
                            checkout.clone(),
                            vec!["branch".into(), "-d".into(), line.to_owned()],
                        )
                        .await?;
                        if del_code == Some(0) {
                            deleted_branches.push(line.to_owned());
                        }
                    }
                }
            }
        }
        Ok(CleanupView {
            run_id: run.into(),
            removed_worktrees,
            skipped_worktrees,
            deleted_branches,
        })
    }
}
