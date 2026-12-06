//! Read-only review branch inspection scoped to an owned project checkout.
use super::git_mount::{find_git, git_environment};
use crate::execution::process_runner::{ProcessCancellation, ProcessPool, ProcessRequest};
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
}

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

    pub(crate) async fn apply(
        &self,
        run: &str,
        path: &Path,
        cleanup: bool,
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
        if !target_head.is_empty() {
            let (anc_code, _) =
                run_git(text(&["merge-base", "--is-ancestor", &head, &target_head])).await?;
            if anc_code == Some(0) {
                drop(_permit);
                let cleaned = if cleanup {
                    self.cleanup(run, path, false)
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
        let (merge_code, _) = run_git(text(&[
            "merge",
            "--no-edit",
            "-m",
            &format!("Merge plan run {run}"),
            &branch,
        ]))
        .await?;
        if merge_code != Some(0) {
            let _ = run_git(text(&["merge", "--abort"])).await;
            return Err(Conflict(
                "Merge conflict; merge was aborted without changes".into(),
            ));
        }
        let (_, new_head) = run_git(text(&["rev-parse", "HEAD"])).await?;
        drop(_permit);
        let cleaned = if cleanup {
            self.cleanup(run, path, false)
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
            && let Ok(mut entries) = fs::read_dir(&root).await
        {
            while let Ok(Some(entry)) = entries.next_entry().await {
                let wt = entry.path();
                if !entry.file_type().await.is_ok_and(|k| k.is_dir()) {
                    continue;
                }
                let (st_code, st_out) =
                    run_git_in(wt.clone(), text(&["status", "--porcelain"])).await?;
                if st_code != Some(0) || !st_out.trim().is_empty() {
                    skipped_worktrees += 1;
                    continue;
                }
                let wt_str = wt.to_string_lossy().into_owned();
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
                text(&["branch", "--merged", "HEAD", "--format=%(refname:short)"]),
            )
            .await?;
            if br_code == Some(0) {
                for line in br_out.lines().map(str::trim) {
                    if line.starts_with(&prefix) {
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
