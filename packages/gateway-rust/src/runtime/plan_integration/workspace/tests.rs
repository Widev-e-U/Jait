//! Integration changes stay in disposable test repositories, including
//! deliberate mismatches between the index and the working tree.
use super::*;

struct Fixture {
    root: PathBuf,
    repo: PathBuf,
    integration: PlanIntegration,
    claims: TaskClaims,
}
impl Fixture {
    fn new() -> Self {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/disposable")
            .join(format!("plan-workspace-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let repo = root.join("checkout");
        let state = root.join("state");
        fs::create_dir(&state).unwrap();
        let git = Repository::init(&repo).unwrap();
        let mut index = git.index().unwrap();
        for path in ["src/file", "src/tests/locked", "notes", "src/remove"] {
            fs::create_dir_all(repo.join(path).parent().unwrap()).unwrap();
            fs::write(repo.join(path), "original").unwrap();
            index.add_path(Path::new(path)).unwrap();
        }
        fs::write(repo.join(".gitignore"), "src/ignored\n").unwrap();
        index.add_path(Path::new(".gitignore")).unwrap();
        index.write().unwrap();
        let tree = git.find_tree(index.write_tree().unwrap()).unwrap();
        let sig = Signature::now("Fixture", "test@localhost").unwrap();
        git.commit(Some("HEAD"), &sig, &sig, "base", &tree, &[])
            .unwrap();
        Self {
            repo,
            integration: PlanIntegration::new(root.clone(), &state),
            root,
            claims: TaskClaims {
                writes: vec!["src".into()],
                protects: vec!["**/tests".into()],
                ..TaskClaims::default()
            },
        }
    }
    async fn workspace(&self, id: &str) -> Workspace {
        self.integration
            .prepare(
                self.repo.clone(),
                "run-a",
                id,
                Some(self.claims.clone()),
                ProcessCancellation::default(),
            )
            .await
            .unwrap()
    }
    async fn finish(&self, task: Workspace, snapshot: Snapshot) -> Result<String> {
        let checked = self
            .integration
            .before_checks(
                task,
                self.claims.clone(),
                vec![],
                ProcessCancellation::default(),
            )
            .await?;
        self.integration
            .integrate(
                checked,
                self.claims.clone(),
                vec![],
                snapshot,
                ProcessCancellation::default(),
            )
            .await
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if self
            .root
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("plan-workspace-")
        {
            let _ = fs::remove_dir_all(&self.root);
        }
    }
}

#[tokio::test]
async fn plan_tools_worktree_integrates_verified_bytes_and_keeps_owner_checkout_untouched() {
    let f = Fixture::new();
    let task = f.workspace("task.id").await;
    assert_ne!(task.path, f.repo);
    assert_eq!(task.path.file_name().unwrap(), slug("task.id").as_str());
    fs::write(task.path.join("src/file"), "verified").unwrap();
    fs::write(task.path.join("src/new"), "new").unwrap();
    fs::remove_file(task.path.join("src/remove")).unwrap();
    let snapshot = task
        .snapshot(f.claims.clone(), vec!["src/new".into()])
        .await
        .unwrap();
    assert_eq!(snapshot.changed, ["src/file", "src/new", "src/remove"]);
    assert_eq!(snapshot.deleted, ["src/remove"]);
    let head = f.finish(task.clone(), snapshot).await.unwrap();
    assert_ne!(head, task.base.to_string());
    let reader = f
        .integration
        .prepare(
            f.repo.clone(),
            "run-a",
            "read",
            None,
            ProcessCancellation::default(),
        )
        .await
        .unwrap();
    assert_eq!(
        fs::read_to_string(reader.path.join("src/file")).unwrap(),
        "verified"
    );
    assert!(!reader.path.join("src/remove").exists());
    assert_eq!(
        fs::read_to_string(f.repo.join("src/file")).unwrap(),
        "original"
    );
    assert!(f.repo.join("src/remove").exists());
    assert!(!f.repo.join("src/new").exists());
    let view = f.integration.review("run-a", &f.repo).await.unwrap();
    assert_eq!(view.view.head.as_deref(), Some(head.as_str()));
    assert_eq!(view.view.worktrees, 2);
    assert!(view.view.exists && !view.view.applied);
}

#[tokio::test]
async fn plan_tools_worktree_refuses_staged_hidden_protected_and_ignored_changes() {
    let f = Fixture::new();
    let t = f.workspace("scope").await;
    fs::write(t.path.join("src/ignored"), "ignore").unwrap();
    assert!(
        t.snapshot(f.claims.clone(), vec!["src/ignored".into()])
            .await
            .is_err()
    );
    fs::write(t.path.join("src/tests/locked"), "protected").unwrap();
    assert!(t.snapshot(f.claims.clone(), vec![]).await.is_err());
    fs::write(t.path.join("src/tests/locked"), "original").unwrap();
    fs::write(t.path.join("notes"), "out of scope").unwrap();
    let repo = t.open().unwrap();
    let mut index = repo.index().unwrap();
    index.add_path(Path::new("notes")).unwrap();
    index.write().unwrap();
    fs::write(t.path.join("notes"), "original").unwrap();
    assert!(t.snapshot(f.claims.clone(), vec![]).await.is_err());
    assert_eq!(
        fs::read_to_string(t.integration.join("notes")).unwrap(),
        "original"
    );
}

#[tokio::test]
async fn plan_tools_worktree_checks_again_after_gates_and_prevents_stale_integration() {
    let f = Fixture::new();
    let first = f.workspace("first").await;
    let second = f.workspace("second").await;
    fs::write(first.path.join("src/file"), "approved").unwrap();
    fs::write(second.path.join("src/new"), "second").unwrap();
    let original = first.snapshot(f.claims.clone(), vec![]).await.unwrap();
    let other = second.snapshot(f.claims.clone(), vec![]).await.unwrap();
    fs::write(first.path.join("src/file"), "after").unwrap();
    assert!(f.finish(first.clone(), original).await.is_err());
    assert_eq!(
        fs::read_to_string(first.integration.join("src/file")).unwrap(),
        "original"
    );
    let approved = first.snapshot(f.claims.clone(), vec![]).await.unwrap();
    f.finish(first.clone(), approved).await.unwrap();
    assert!(f.finish(second.clone(), other).await.is_err());
    assert!(!first.integration.join("src/new").exists());
    assert_eq!(
        fs::read_to_string(second.path.join("src/new")).unwrap(),
        "second"
    );
}

#[tokio::test]
async fn plan_tools_task_directory_is_pinned_and_readers_cannot_export_it() {
    use std::os::unix::fs::MetadataExt;
    let f = Fixture::new();
    let task = f.workspace("bind").await;
    let reader = f
        .integration
        .prepare(
            f.repo.clone(),
            "run-a",
            "reader",
            None,
            ProcessCancellation::default(),
        )
        .await
        .unwrap();
    assert!(reader.task_directory().is_err());
    let bound = task.task_directory().unwrap();
    let moved = task.path.with_file_name("original-task");
    fs::rename(&task.path, &moved).unwrap();
    fs::create_dir(&task.path).unwrap();
    fs::copy(moved.join(".git"), task.path.join(".git")).unwrap();
    assert!(!task.current().await);
    assert!(task.task_directory().is_err());
    assert_eq!(
        bound.metadata().unwrap().ino(),
        fs::metadata(&moved).unwrap().ino()
    );
    assert_ne!(
        bound.metadata().unwrap().ino(),
        fs::metadata(&task.path).unwrap().ino()
    );
}

#[tokio::test]
async fn plan_tools_worktree_combines_disjoint_files_before_gates_and_preserves_task_scope() {
    let f = Fixture::new();
    let first = f.workspace("first").await;
    let second = f.workspace("second").await;
    fs::write(first.path.join("src/file"), "from first").unwrap();
    fs::write(second.path.join("src/new"), "from second").unwrap();
    fs::remove_file(second.path.join("src/remove")).unwrap();
    let snapshot = first.snapshot(f.claims.clone(), vec![]).await.unwrap();
    let head = f.finish(first, snapshot).await.unwrap();
    assert!(second.current().await);
    assert_eq!(
        fs::read_to_string(second.path.join("src/file")).unwrap(),
        "original"
    );
    let claims = TaskClaims {
        writes: vec!["src/new".into(), "src/remove".into()],
        ..TaskClaims::default()
    };
    let checked = f
        .integration
        .before_checks(
            second,
            claims.clone(),
            vec![],
            ProcessCancellation::default(),
        )
        .await
        .unwrap();
    let workspace = &checked.workspace;
    assert_eq!(workspace.base.to_string(), head);
    assert_eq!(
        fs::read_to_string(workspace.path.join("src/file")).unwrap(),
        "from first"
    );
    assert_eq!(
        fs::read_to_string(workspace.path.join("src/new")).unwrap(),
        "from second"
    );
    assert!(!workspace.path.join("src/remove").exists());
    let approved = workspace.snapshot(claims.clone(), vec![]).await.unwrap();
    assert_eq!(approved.changed, ["src/new", "src/remove"]);
    assert_eq!(approved.deleted, ["src/remove"]);
    let review = workspace.integration.clone();
    assert!(!review.join("src/new").exists());
    f.integration
        .integrate(
            checked,
            claims,
            vec![],
            approved,
            ProcessCancellation::default(),
        )
        .await
        .unwrap();
    assert_eq!(
        fs::read_to_string(review.join("src/file")).unwrap(),
        "from first"
    );
    assert_eq!(
        fs::read_to_string(review.join("src/new")).unwrap(),
        "from second"
    );
    assert!(!review.join("src/remove").exists());
    assert_eq!(
        fs::read_to_string(f.repo.join("src/file")).unwrap(),
        "original"
    );
    assert!(f.repo.join("src/remove").exists());
}

#[tokio::test]
async fn plan_tools_worktree_refuses_an_unfinished_merge_without_changing_the_checkout() {
    let f = Fixture::new();
    let task = f.workspace("interrupted").await;
    let repo = task.open().unwrap();
    let merge_head = repo.path().join("MERGE_HEAD");
    let pending = format!("{}\n", task.task_head);
    fs::write(task.path.join("src/file"), "worker edit").unwrap();
    fs::write(&merge_head, &pending).unwrap();
    assert_eq!(repo.state(), RepositoryState::Merge);

    let snapshot = task.snapshot(f.claims.clone(), vec![]).await;
    assert!(matches!(snapshot, Err(CHANGED)));
    assert_eq!(fs::read_to_string(&merge_head).unwrap(), pending);
    assert_eq!(local_branch(&repo, &task.branch).unwrap(), task.task_head);
    assert_eq!(
        fs::read_to_string(task.path.join("src/file")).unwrap(),
        "worker edit"
    );
    assert_eq!(
        fs::read_to_string(f.repo.join("src/file")).unwrap(),
        "original"
    );
}

#[tokio::test]
async fn plan_tools_worktree_conflict_leaves_both_outputs_and_refs_intact() {
    let f = Fixture::new();
    let first = f.workspace("one").await;
    let second = f.workspace("two").await;
    fs::write(first.path.join("src/file"), "reviewed").unwrap();
    fs::write(second.path.join("src/file"), "different").unwrap();
    let snapshot = first.snapshot(f.claims.clone(), vec![]).await.unwrap();
    let head = f.finish(first, snapshot).await.unwrap();
    assert!(
        f.integration
            .before_checks(
                second.clone(),
                f.claims.clone(),
                vec![],
                ProcessCancellation::default()
            )
            .await
            .is_err()
    );
    let repo = second.open().unwrap();
    assert_eq!(
        local_branch(&repo, &second.integration_branch)
            .unwrap()
            .to_string(),
        head
    );
    assert_eq!(
        local_branch(&repo, &second.branch).unwrap(),
        second.task_head
    );
    assert_eq!(
        fs::read_to_string(second.integration.join("src/file")).unwrap(),
        "reviewed"
    );
    assert_eq!(
        fs::read_to_string(second.path.join("src/file")).unwrap(),
        "different"
    );
    assert_eq!(
        fs::read_to_string(f.repo.join("src/file")).unwrap(),
        "original"
    );
}

#[tokio::test]
async fn plan_tools_worktree_cancels_waiting_writers_without_disrupting_active_readers() {
    use std::time::Duration;
    let f = Fixture::new();
    let task = f.workspace("writer").await;
    let reader = f
        .integration
        .prepare(
            f.repo.clone(),
            "run-a",
            "r",
            None,
            ProcessCancellation::default(),
        )
        .await
        .unwrap();
    let cancel = ProcessCancellation::default();
    let pending =
        f.integration
            .before_checks(task.clone(), f.claims.clone(), vec![], cancel.clone());
    tokio::pin!(pending);
    assert!(
        tokio::time::timeout(Duration::from_millis(40), &mut pending)
            .await
            .is_err()
    );
    assert!(reader.current().await);
    cancel.cancel();
    assert!(matches!(
        tokio::time::timeout(Duration::from_secs(2), &mut pending).await,
        Ok(Err(STOPPED))
    ));
    drop(reader);
    let approving = f
        .integration
        .before_checks(
            task,
            f.claims.clone(),
            vec![],
            ProcessCancellation::default(),
        )
        .await
        .unwrap();
    let cancel = ProcessCancellation::default();
    let waiting = f
        .integration
        .prepare(f.repo.clone(), "run-a", "another", None, cancel.clone());
    tokio::pin!(waiting);
    assert!(
        tokio::time::timeout(Duration::from_millis(40), &mut waiting)
            .await
            .is_err()
    );
    cancel.cancel();
    assert!(matches!(
        tokio::time::timeout(Duration::from_secs(2), &mut waiting).await,
        Ok(Err(STOPPED))
    ));
    drop(approving);
}

#[tokio::test]
async fn plan_tools_worktree_refuses_untracked_advances_during_a_turn() {
    let f = Fixture::new();
    let task = f.workspace("private").await;
    let repo = task.open().unwrap();
    let parent = repo.find_commit(task.base).unwrap();
    let sig = Signature::now("Fixture", "test@localhost").unwrap();
    repo.commit(
        Some(&format!("refs/heads/{}", task.integration_branch)),
        &sig,
        &sig,
        "change outside the worker queue",
        &parent.tree().unwrap(),
        &[&parent],
    )
    .unwrap();
    assert!(!task.current().await);
    assert!(
        f.integration
            .before_checks(
                task,
                f.claims.clone(),
                vec![],
                ProcessCancellation::default()
            )
            .await
            .is_err()
    );
}

#[tokio::test]
async fn plan_tools_worktree_rejects_replaced_admin_paths_and_linked_outputs() {
    let f = Fixture::new();
    let task = f.workspace("links").await;
    std::os::unix::fs::symlink(f.repo.join("notes"), task.path.join("src/link")).unwrap();
    assert!(task.snapshot(f.claims.clone(), vec![]).await.is_err());
    fs::remove_file(task.path.join("src/link")).unwrap();
    fs::hard_link(f.repo.join("notes"), task.path.join("src/link")).unwrap();
    assert!(task.snapshot(f.claims.clone(), vec![]).await.is_err());
    fs::rename(task.path.join(".git"), task.path.join("old-git")).unwrap();
    std::os::unix::fs::symlink(task.path.join("old-git"), task.path.join(".git")).unwrap();
    assert!(!task.current().await);
    assert_eq!(
        fs::read_to_string(f.repo.join("notes")).unwrap(),
        "original"
    );
}

#[tokio::test]
async fn checkout_admission_is_held_until_drop_and_released_after_errors() {
    use super::super::{
        CheckoutMode,
        IntegrationError::{Busy, Unavailable},
    };
    let f = Fixture::new();
    let service = &f.integration;
    let slots = service.admissions.available_permits();
    let held = service
        .admissions
        .try_acquire_many((slots - 1) as u32)
        .unwrap();
    let checkout = service
        .checkout("run", &f.repo, CheckoutMode::Inspect)
        .await
        .unwrap();
    assert!(matches!(service.status("run", &f.repo).await, Err(Busy)));
    assert!(matches!(
        service.apply("run", &f.repo, false).await,
        Err(Busy)
    ));
    assert!(matches!(
        service.cleanup("run", &f.repo, false).await,
        Err(Busy)
    ));
    drop(checkout);

    assert!(matches!(
        service.status("../run", &f.repo).await,
        Err(Unavailable)
    ));
    assert!(matches!(
        service.apply("run", Path::new("relative"), false).await,
        Err(Unavailable)
    ));
    let alias = f.root.join("alias");
    std::os::unix::fs::symlink(&f.repo, &alias).unwrap();
    assert!(matches!(
        service.review("run", &alias).await,
        Err(Unavailable)
    ));
    service.review("run", &f.repo).await.unwrap();
    fs::write(f.repo.join(".git/commondir"), "../elsewhere").unwrap();
    assert!(matches!(
        service.cleanup("run", &f.repo, false).await,
        Err(Unavailable)
    ));
    drop(held);
    assert_eq!(service.admissions.available_permits(), slots);
}

#[tokio::test]
async fn cancelled_cleanup_preserves_empty_workflow_directory() {
    let f = Fixture::new();
    let root = f.integration.worktrees.join("run");
    fs::create_dir_all(&root).unwrap();
    let cancel = ProcessCancellation::default();
    cancel.cancel();
    let result = f
        .integration
        .cleanup_bound("run", &f.repo, false, None, &cancel)
        .await;
    assert!(matches!(
        result,
        Err(super::super::IntegrationError::Conflict(_))
    ));
    assert!(root.is_dir());
    f.integration.cleanup("run", &f.repo, false).await.unwrap();
    assert!(!root.exists());
}
