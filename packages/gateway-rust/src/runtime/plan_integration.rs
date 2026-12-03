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
}
