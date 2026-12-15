//! Verified local Git worktrees shared by Todo and team thread admission.
use crate::services::repositories::RepositoryRecord;
use std::{path::Path, time::Duration};

async fn git(cwd: &Path, args: &[&str]) -> Option<String> {
    let mut command = tokio::process::Command::new("git");
    command
        .current_dir(cwd)
        .args([
            "-c",
            if cfg!(windows) {
                "core.hooksPath=NUL"
            } else {
                "core.hooksPath=/dev/null"
            },
        ])
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .kill_on_drop(true);
    for key in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_COMMON_DIR",
        "GIT_INDEX_FILE",
    ] {
        command.env_remove(key);
    }
    let output = tokio::time::timeout(Duration::from_secs(30), command.output())
        .await
        .ok()?
        .ok()?;
    output.status.success().then(|| {
        String::from_utf8_lossy(&output.stdout)
            .trim_end_matches(['\n', '\r'])
            .to_owned()
    })
}

pub(super) async fn todo(repo: &RepositoryRecord, attempt: &str) -> Option<(String, String)> {
    let attempt = uuid::Uuid::parse_str(attempt).ok()?;
    worktree(
        Path::new(&repo.local_path),
        Some(&repo.default_branch),
        &format!("todo-{attempt}"),
    )
    .await
    .map(|(path, branch, _)| (path, branch))
}

/// A plain project may run in its approved directory. Never fall back to that
/// directory when a repository or a containing worktree cannot be verified.
pub(super) async fn team(
    path: &str,
    branch: Option<&str>,
    thread: &str,
) -> Option<(String, Option<String>, Option<String>)> {
    let source = Path::new(path);
    if !source.is_absolute()
        || tokio::fs::canonicalize(source).await.ok()? != source
        || !tokio::fs::metadata(source).await.ok()?.is_dir()
    {
        return None;
    }
    let mut repo = branch.is_some();
    for directory in source.ancestors() {
        match tokio::fs::symlink_metadata(directory.join(".git")).await {
            Ok(_) => {
                repo = true;
                break;
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return None,
        }
    }
    if !repo {
        return Some((path.to_owned(), None, None));
    }
    let thread = uuid::Uuid::parse_str(thread).ok()?;
    let (path, branch, base) = worktree(source, branch, &format!("team-{thread}")).await?;
    Some((path, Some(branch), Some(base)))
}

async fn worktree(
    source: &Path,
    default_branch: Option<&str>,
    name: &str,
) -> Option<(String, String, String)> {
    if !source.is_absolute() {
        return None;
    }
    let root = tokio::fs::canonicalize(source).await.ok()?;
    if tokio::fs::canonicalize(git(&root, &["rev-parse", "--show-toplevel"]).await?)
        .await
        .ok()?
        != root
    {
        return None;
    }
    let repo_dir = git(
        &root,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )
    .await?;
    let common = tokio::fs::canonicalize(repo_dir).await.ok()?;
    let default_branch = match default_branch {
        Some(value) => value.to_owned(),
        None => git(&root, &["symbolic-ref", "--short", "HEAD"]).await?,
    };
    git(
        &root,
        &["check-ref-format", &format!("refs/heads/{default_branch}")],
    )
    .await?;
    let branch = format!("jait/{name}");
    let target = root
        .parent()?
        .join(format!("{}-jait-{name}", root.file_name()?.to_str()?));
    let target_str = target.to_str()?;
    if tokio::fs::symlink_metadata(&target)
        .await
        .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
    {
        let base = format!("refs/heads/{default_branch}^{{commit}}");
        let commit = git(&root, &["rev-parse", "--verify", "--end-of-options", &base]).await?;
        let _ = git(
            &root,
            &["worktree", "add", "-b", &branch, target_str, &commit],
        )
        .await;
    }
    if tokio::fs::canonicalize(&target).await.ok()? != target
        || tokio::fs::canonicalize(git(&target, &["rev-parse", "--show-toplevel"]).await?)
            .await
            .ok()?
            != target
        || git(&target, &["symbolic-ref", "HEAD"]).await? != format!("refs/heads/{branch}")
    {
        return None;
    }
    let target_dir = git(
        &target,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )
    .await?;
    if tokio::fs::canonicalize(target_dir).await.ok()? != common {
        return None;
    }
    Some((target_str.to_owned(), branch, default_branch))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::PathBuf};

    struct Fixture(PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    impl Fixture {
        async fn project() -> Self {
            let scratch = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../.jait/artifacts/disposable")
                .join(format!("thread-workspace-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(scratch.join("repo")).unwrap();
            let fixture = Fixture(scratch.canonicalize().unwrap());
            initialize(&fixture.0.join("repo")).await;
            fixture
        }
    }
    async fn initialize(repo: &Path) {
        git(repo, &["init", "-q", "--initial-branch=main"])
            .await
            .unwrap();
        git(
            repo,
            &[
                "-c",
                "user.email=test@example.invalid",
                "-c",
                "user.name=Test",
                "-c",
                "commit.gpgSign=false",
                "commit",
                "--allow-empty",
                "-qm",
                "fixture",
            ],
        )
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn team_worktree_is_reused_only_for_the_same_repository_and_branch() {
        let fixture = Fixture::project().await;
        let repo = fixture.0.join("repo");
        let root = repo.to_str().unwrap();
        let thread = uuid::Uuid::new_v4().to_string();
        let first = team(root, None, &thread).await.unwrap();
        let path = Path::new(&first.0);
        assert_eq!(path.parent(), Some(fixture.0.as_path()));
        assert_eq!(first.1, Some(format!("jait/team-{thread}")));
        assert_eq!(first.2.as_deref(), Some("main"));
        fs::write(path.join("progress"), "preserve").unwrap();
        assert_eq!(team(root, Some("main"), &thread).await.unwrap(), first);
        assert_eq!(
            fs::read_to_string(path.join("progress")).unwrap(),
            "preserve"
        );
        git(path, &["checkout", "-q", "-b", "different"])
            .await
            .unwrap();
        assert!(team(root, None, &thread).await.is_none());
        assert_eq!(
            git(path, &["symbolic-ref", "--short", "HEAD"])
                .await
                .as_deref(),
            Some("different")
        );
        assert!(!repo.join("progress").exists());
    }

    #[tokio::test]
    async fn a_foreign_checkout_or_nested_path_cannot_be_used_as_a_team_worktree() {
        let fixture = Fixture::project().await;
        let repo = fixture.0.join("repo");
        let thread = uuid::Uuid::new_v4().to_string();
        let other = fixture.0.join(format!("repo-jait-team-{thread}"));
        fs::create_dir(&other).unwrap();
        initialize(&other).await;
        git(
            &other,
            &["checkout", "-q", "-b", &format!("jait/team-{thread}")],
        )
        .await
        .unwrap();
        assert!(team(repo.to_str().unwrap(), None, &thread).await.is_none());
        let nested = repo.join("nested");
        fs::create_dir(&nested).unwrap();
        assert!(
            team(nested.to_str().unwrap(), None, &thread)
                .await
                .is_none()
        );
        assert!(
            team(repo.to_str().unwrap(), None, "../invalid")
                .await
                .is_none()
        );
        assert!(
            team(repo.to_str().unwrap(), Some("invalid..branch"), &thread)
                .await
                .is_none()
        );
        #[cfg(unix)]
        {
            let link = fixture.0.join("link");
            std::os::unix::fs::symlink(&repo, &link).unwrap();
            assert!(team(link.to_str().unwrap(), None, &thread).await.is_none());
        }
    }
}
