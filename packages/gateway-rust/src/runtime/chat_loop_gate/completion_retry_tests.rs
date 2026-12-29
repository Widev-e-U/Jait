use super::*;
use crate::{
    db::migrate_database,
    services::{
        background_command_monitor::BackgroundCommandMonitor,
        chat_loops::{ChatLoop, attach_guard, configure_user_checks},
        projects::{CreateProject, ProjectService},
        sessions::{CreateSession, SessionService},
        system_one::{DecisionHttpResponse, DecisionRequest, DecisionTransport, SystemOne},
    },
    tools::loop_tools::{LoopContext, LoopToolResult, MonitoredLoopTools},
};
use serde_json::Value;
use std::{
    fs,
    future::Future,
    path::Path,
    pin::Pin,
    process::Command,
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};
use tokio::sync::oneshot;

#[derive(Default)]
struct Reviewer {
    choice: Mutex<Option<&'static str>>,
    requests: Mutex<Vec<String>>,
    /// Pause a single review after the gateway has captured its initial source.
    rendezvous: Mutex<Option<(oneshot::Sender<()>, oneshot::Receiver<()>)>>,
}

impl Reviewer {
    fn hold_next(&self) -> (oneshot::Receiver<()>, oneshot::Sender<()>) {
        let (entered, entered_rx) = oneshot::channel();
        let (release, release_rx) = oneshot::channel();
        *self.rendezvous.lock().unwrap() = Some((entered, release_rx));
        (entered_rx, release)
    }
}

impl DecisionTransport for Reviewer {
    fn send<'a>(
        &'a self,
        request: DecisionRequest,
    ) -> Pin<Box<dyn Future<Output = Result<DecisionHttpResponse, String>> + Send + 'a>> {
        let request_body: Value = serde_json::from_str(&request.body).unwrap();
        self.requests.lock().unwrap().push(request.body);
        let rendezvous = self.rendezvous.lock().unwrap().take();
        let choice = *self.choice.lock().unwrap();
        Box::pin(async move {
            if let Some((entered, release)) = rendezvous {
                entered.send(()).unwrap();
                release.await.unwrap();
            }
            let choice = choice.ok_or("private reviewer failure")?;
            let mut answers =
                json!({"progress": {"type": "choice", "choice": "stalled", "confidence": 1}});
            if request_body["questions"].get("criterion_0").is_some() {
                answers["criterion_0"] =
                    json!({"type": "choice", "choice": choice, "confidence": 1});
            }
            if request_body["questions"].get("generality").is_some() {
                answers["generality"] =
                    json!({"type": "choice", "choice": "general", "confidence": 1});
            }
            Ok(DecisionHttpResponse {
                status: 200,
                body: Ok(json!({"model": "retry-fixture", "answers": answers})),
            })
        })
    }
}

struct Fixture {
    parent: PathBuf,
    workspace: PathBuf,
    project: String,
    context: LoopContext,
    tools: MonitoredLoopTools,
    reviewer: Arc<Reviewer>,
    wakes: Arc<AtomicUsize>,
}

impl Fixture {
    fn new() -> Self {
        let parent = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/disposable")
            .join(format!("loop-completion-retry-{}", uuid::Uuid::new_v4()));
        let workspace = parent.join("workspace");
        fs::create_dir_all(&workspace).unwrap();
        let parent = parent.canonicalize().unwrap();
        let workspace = workspace.canonicalize().unwrap();
        let state_dir = parent.join("state");
        fs::create_dir(&state_dir).unwrap();
        init_git(&workspace);

        let db = rusqlite::Connection::open_in_memory().unwrap();
        migrate_database(&db).unwrap();
        db.execute_batch(
            "INSERT INTO users(id,username,password_hash,created_at,updated_at)
             VALUES('owner','owner','fixture','now','now'),('stranger','stranger','fixture','now','now');
             CREATE TABLE rust_chat_terminal_outputs (
                session_id TEXT, owner_id TEXT, terminal_id TEXT, execution_id TEXT,
                status TEXT, output BLOB, exit_code REAL, duration_ms REAL
             );",
        )
        .unwrap();
        let project = ProjectService::new(&db)
            .create(CreateProject {
                user_id: Some("owner".into()),
                title: Some("Completion retry fixture".into()),
                root_path: Some(workspace.to_str().unwrap().into()),
                node_id: Some("gateway".into()),
                ..Default::default()
            })
            .unwrap();
        let session = SessionService::new(&db)
            .create(CreateSession {
                user_id: Some("owner".into()),
                project_id: Some(project.id.clone()),
                project_path: Some(workspace.to_str().unwrap().into()),
                ..Default::default()
            })
            .unwrap();
        for execution in ["first", "second"] {
            db.execute(
                "INSERT INTO rust_chat_terminal_outputs VALUES
                 (?1,'owner','terminal',?2,'completed',X'',0,1)",
                rusqlite::params![session.id, execution],
            )
            .unwrap();
        }
        let context = LoopContext {
            session_id: session.id,
            user_id: Some("owner".into()),
            project_root: Some(workspace.clone()),
            api_keys: Some(HashMap::from([(
                "JEV_API_KEY".into(),
                "fixture-key".into(),
            )])),
            runtime_mode: RuntimeMode::FullAccess,
            ..Default::default()
        };
        let auth = AuthState::new(db, "retry-test-secret".repeat(3)).unwrap();
        let reviewer = Arc::new(Reviewer::default());
        *reviewer.choice.lock().unwrap() = Some("mismatch");
        let wakes = Arc::new(AtomicUsize::new(0));
        let tools = MonitoredLoopTools {
            database: auth.worker(),
            terminal_monitor: BackgroundCommandMonitor::new(),
            runtime: LoopRuntime {
                wake: Some(Arc::new({
                    let wakes = wakes.clone();
                    move |_| {
                        wakes.fetch_add(1, Ordering::SeqCst);
                        Ok(())
                    }
                })),
                ..LoopRuntime::default()
            },
            engine: Arc::new(SystemOne::new(reviewer.clone())),
            gate: Some(Arc::new(LoopGateRunner::new(
                auth,
                ConsentManager::default(),
                LoopGuardStore::new(state_dir),
            ))),
        };
        Self {
            parent,
            workspace,
            project: project.id,
            context,
            tools,
            reviewer,
            wakes,
        }
    }

    fn execute<'a>(
        &'a self,
        name: &'a str,
        input: &'a Value,
        context: &'a LoopContext,
    ) -> Pin<Box<dyn Future<Output = LoopToolResult> + Send + 'a>> {
        // Keep mounted tool state out of the test thread's concurrent fixture futures.
        Box::pin(self.tools.execute(name, input, context, None))
    }

    async fn goal(&self, context: &LoopContext) -> ChatLoop {
        state(
            self.execute(
                "loop.goal",
                &json!({"goal": "Finish the change", "criteria": ["Verify the behavior"]}),
                context,
            )
            .await,
        )
    }

    async fn check(&self, current: &ChatLoop, evidence: &str) -> ChatLoop {
        state(
            self.execute(
                "loop.check",
                &checkpoint(current.revision, evidence),
                &self.context,
            )
            .await,
        )
    }

    async fn saved(&self) -> Value {
        let session_id = self.context.session_id.clone();
        self.tools
            .database
            .run(move |db| {
                let session = SessionService::new(db)
                    .get(&session_id, Some("owner"))?
                    .unwrap();
                let metadata: Value = serde_json::from_str(&session.metadata.unwrap()).unwrap();
                Ok(metadata["loop"].clone())
            })
            .await
            .unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.parent);
    }
}

fn init_git(workspace: &Path) {
    fs::write(workspace.join("tracked.txt"), "source contents stay local").unwrap();
    fs::write(workspace.join(".gitignore"), "*.local\n").unwrap();
    git(workspace, &["init", "--quiet"]);
    git(workspace, &["add", "--", "tracked.txt", ".gitignore"]);
    git(workspace, &["commit", "--quiet", "-m", "Fixture"]);
}

fn git(workspace: &Path, args: &[&str]) {
    let output = Command::new("git")
        .current_dir(workspace)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args([
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn state(result: LoopToolResult) -> ChatLoop {
    assert!(result.ok, "{}", result.message);
    result.data.flatten().unwrap()
}

fn checkpoint(revision: f64, evidence: &str) -> Value {
    json!({
        "revision": revision,
        "outcome": "complete",
        "summary": format!("Completion review at revision {revision}"),
        "evidence": [evidence],
    })
}

#[tokio::test]
async fn repeated_completion_retry_pauses_without_waking_and_resume_clears_the_retry() {
    let fixture = Fixture::new();
    let goal = fixture.goal(&fixture.context).await;
    let first = fixture.check(&goal, "receipt").await;
    assert_eq!(first.status, "running");
    let retry = fixture.saved().await["completionRetry"].clone();
    assert_eq!(retry["fingerprint"].as_str().unwrap().len(), 64);
    assert_eq!(retry.as_object().unwrap().len(), 1);
    let wakes = fixture.wakes.load(Ordering::SeqCst);

    let paused = fixture.check(&first, "  receipt\n").await;
    assert_eq!(paused.status, "paused");
    assert_eq!(paused.monitor.as_ref().unwrap().status, "rejected");
    assert_eq!(paused.revision, first.revision + 1.0);
    assert!(String::from_utf16_lossy(&paused.summary.0).contains("same source and evidence"));
    assert_eq!(fixture.wakes.load(Ordering::SeqCst), wakes);
    let saved = fixture.saved().await;
    assert_eq!(
        saved["completionRetry"]["fingerprint"],
        retry["fingerprint"]
    );
    assert_eq!(saved["completionRetry"]["paused"], true);
    assert!(
        serde_json::to_value(&paused)
            .unwrap()
            .get("completionRetry")
            .is_none()
    );
    for request in fixture.reviewer.requests.lock().unwrap().iter() {
        assert!(!request.contains("source contents stay local"));
        assert!(!request.contains(retry["fingerprint"].as_str().unwrap()));
    }

    let denied = fixture
        .execute(
            "loop.resume",
            &json!({"loopId": paused.id}),
            &LoopContext {
                user_id: Some("stranger".into()),
                ..fixture.context.clone()
            },
        )
        .await;
    assert!(!denied.ok);
    assert_eq!(fixture.saved().await, saved);

    let resumed = state(
        fixture
            .execute(
                "loop.resume",
                &json!({"loopId": paused.id}),
                &fixture.context,
            )
            .await,
    );
    assert_eq!(resumed.status, "running");
    assert!(fixture.saved().await.get("completionRetry").is_none());
    let rejected = fixture.check(&resumed, "receipt").await;
    assert_eq!(rejected.status, "running");

    *fixture.reviewer.choice.lock().unwrap() = Some("passed");
    let completed = fixture.check(&rejected, "receipt").await;
    assert_eq!(completed.status, "completed");
    assert_eq!(completed.monitor.unwrap().status, "accepted");
    assert!(fixture.saved().await.get("completionRetry").is_none());
}

#[tokio::test]
async fn completion_retry_resets_for_source_evidence_and_execution_changes() {
    let fixture = Fixture::new();
    let initial = fixture.goal(&fixture.context).await;
    let first = fixture.check(&initial, "receipt").await;
    let mut previous = fixture.saved().await["completionRetry"]["fingerprint"].clone();
    assert!(previous.is_string());

    fs::write(
        fixture.workspace.join("tracked.txt"),
        "new tracked contents",
    )
    .unwrap();
    let tracked = fixture.check(&first, "receipt").await;
    assert_eq!(tracked.status, "running");
    let mut current = fixture.saved().await["completionRetry"]["fingerprint"].clone();
    assert!(current.is_string());
    assert_ne!(current, previous);
    previous = current;

    fs::write(
        fixture.workspace.join("untracked.txt"),
        "new untracked contents",
    )
    .unwrap();
    let untracked = fixture.check(&tracked, "receipt").await;
    assert_eq!(untracked.status, "running");
    current = fixture.saved().await["completionRetry"]["fingerprint"].clone();
    assert!(current.is_string());
    assert_ne!(current, previous);

    git(
        &fixture.workspace,
        &["add", "--", "untracked.txt", "tracked.txt"],
    );
    let staged = fixture.check(&untracked, "receipt").await;
    assert_eq!(staged.status, "running");
    git(
        &fixture.workspace,
        &["commit", "--quiet", "-m", "New revision"],
    );
    let committed = fixture.check(&staged, "receipt").await;
    assert_eq!(committed.status, "running");

    let new_evidence = fixture.check(&committed, "another receipt").await;
    assert_eq!(new_evidence.status, "running");
    let mut current = new_evidence;
    for execution in ["first", "second"] {
        let mut input = checkpoint(current.revision, "another receipt");
        input["executionRefs"] =
            json!([{"criterion": 0, "terminalId": "terminal", "executionId": execution}]);
        current = state(
            fixture
                .execute("loop.check", &input, &fixture.context)
                .await,
        );
        assert_eq!(current.status, "running");
    }
    let mut repeated = checkpoint(current.revision, "another receipt");
    repeated["executionRefs"] =
        json!([{"criterion": 0, "terminalId": "terminal", "executionId": "second"}]);
    let paused = state(
        fixture
            .execute("loop.check", &repeated, &fixture.context)
            .await,
    );
    assert_eq!(paused.status, "paused");
}

#[tokio::test]
async fn completion_retry_keeps_reviews_when_source_cannot_be_compared() {
    let fixture = Fixture::new();
    let goal = fixture.goal(&fixture.context).await;
    let first = fixture.check(&goal, "receipt").await;
    assert!(fixture.saved().await["completionRetry"].is_object());

    let (entered, release) = fixture.reviewer.hold_next();
    let (changed, ()) = tokio::join!(fixture.check(&first, "receipt"), async {
        tokio::time::timeout(Duration::from_secs(20), entered)
            .await
            .expect("review did not reach the fixture")
            .unwrap();
        fs::write(
            fixture.workspace.join("tracked.txt"),
            "changed during review",
        )
        .unwrap();
        release.send(()).unwrap();
    });
    assert_eq!(changed.status, "running");
    assert_eq!(changed.monitor.unwrap().status, "rejected");
    assert!(fixture.saved().await.get("completionRetry").is_none());

    let outside = fixture.parent.join("outside");
    fs::create_dir(&outside).unwrap();
    init_git(&outside);
    let context = LoopContext {
        project_root: Some(outside),
        ..fixture.context.clone()
    };
    let outside_goal = fixture.goal(&context).await;
    let first = fixture.check(&outside_goal, "receipt").await;
    let second = fixture.check(&first, "receipt").await;
    assert_eq!(second.status, "running");
    assert!(fixture.saved().await.get("completionRetry").is_none());

    let context = LoopContext {
        execution_node_id: Some("paired".into()),
        ..fixture.context.clone()
    };
    let remote_goal = fixture.goal(&context).await;
    let first = fixture.check(&remote_goal, "receipt").await;
    let second = fixture.check(&first, "receipt").await;
    assert_eq!(second.status, "running");
    assert!(fixture.saved().await.get("completionRetry").is_none());

    let local_goal = fixture.goal(&fixture.context).await;
    fs::rename(
        fixture.workspace.join(".git"),
        fixture.parent.join("git-backup"),
    )
    .unwrap();
    *fixture.reviewer.choice.lock().unwrap() = None;
    let first = fixture.check(&local_goal, "receipt").await;
    let second = fixture.check(&first, "receipt").await;
    assert_eq!(second.status, "running");
    assert_eq!(second.monitor.unwrap().status, "unavailable");
    assert!(fixture.saved().await.get("completionRetry").is_none());
}

#[tokio::test]
async fn completion_retry_rejects_stale_or_unauthorized_commits() {
    let fixture = Fixture::new();
    let goal = fixture.goal(&fixture.context).await;
    let input = checkpoint(goal.revision, "receipt");
    let foreign = LoopContext {
        user_id: Some("stranger".into()),
        ..fixture.context.clone()
    };
    assert!(!fixture.execute("loop.check", &input, &foreign).await.ok);
    assert!(fixture.reviewer.requests.lock().unwrap().is_empty());
    assert_eq!(fixture.saved().await["revision"], goal.revision);

    let first = fixture.check(&goal, "receipt").await;
    let input = checkpoint(first.revision, "receipt");
    let (entered, release) = fixture.reviewer.hold_next();
    let (stale, paused) = tokio::join!(
        fixture.execute("loop.check", &input, &fixture.context),
        async {
            tokio::time::timeout(Duration::from_secs(20), entered)
                .await
                .expect("review did not reach the fixture")
                .unwrap();
            let paused = fixture
                .execute(
                    "loop.pause",
                    &json!({"revision": first.revision}),
                    &fixture.context,
                )
                .await;
            release.send(()).unwrap();
            state(paused)
        }
    );
    assert!(!stale.ok);
    assert_eq!(fixture.saved().await["revision"], paused.revision);
    assert!(fixture.saved().await.get("completionRetry").is_none());

    let next = fixture.goal(&fixture.context).await;
    let first = fixture.check(&next, "receipt").await;
    let before = fixture.saved().await;
    let input = checkpoint(first.revision, "receipt");
    let project = fixture.project.clone();
    let (entered, release) = fixture.reviewer.hold_next();
    let (denied, ()) = tokio::join!(
        fixture.execute("loop.check", &input, &fixture.context),
        async {
            tokio::time::timeout(Duration::from_secs(20), entered)
                .await
                .expect("review did not reach the fixture")
                .unwrap();
            fixture
                .tools
                .database
                .run(move |db| {
                    db.execute(
                        "UPDATE projects SET status='archived' WHERE id=?1",
                        [project],
                    )?;
                    Ok(())
                })
                .await
                .unwrap();
            release.send(()).unwrap();
        }
    );
    assert!(!denied.ok);
    assert_eq!(fixture.saved().await, before);
}

#[tokio::test]
async fn completion_retry_compares_gate_results_without_retaining_hidden_output() {
    let fixture = Fixture::new();
    fixture.goal(&fixture.context).await;
    let session_id = fixture.context.session_id.clone();
    let guard = fixture
        .tools
        .gate
        .as_ref()
        .unwrap()
        .capture_guard("owner", &session_id, fixture.workspace.clone())
        .await
        .unwrap();
    let revision = fixture.tools.database.run(move |db| {
        let session = SessionService::new(db).get(&session_id, Some("owner"))?.unwrap();
        let checks = [json!({"command": "printf hidden-output; exit $(cat status.local)", "criterion": 0, "hidden": true})];
        let metadata = configure_user_checks(&session, &checks, "2026-01-01T00:00:00Z").unwrap();
        let metadata = attach_guard(&metadata, &guard).unwrap();
        let value: Value = serde_json::from_str(&metadata).unwrap();
        db.execute("UPDATE sessions SET metadata=?1 WHERE id=?2", rusqlite::params![metadata, session_id])?;
        Ok(value["loop"]["revision"].as_f64().unwrap())
    }).await.unwrap();
    fs::write(fixture.workspace.join("status.local"), "2").unwrap();
    let first = state(
        fixture
            .execute(
                "loop.check",
                &checkpoint(revision, "receipt"),
                &fixture.context,
            )
            .await,
    );
    assert_eq!(first.status, "running");
    let before = fixture.saved().await;
    assert_eq!(before["checkResults"]["results"][0]["exitCode"], 2);
    assert!(before["completionRetry"]["fingerprint"].is_string());

    fs::write(fixture.workspace.join("status.local"), "3").unwrap();
    let changed = fixture.check(&first, "receipt").await;
    assert_eq!(changed.status, "running");
    let changed_save = fixture.saved().await;
    assert_eq!(changed_save["checkResults"]["results"][0]["exitCode"], 3);
    assert_ne!(
        changed_save["completionRetry"]["fingerprint"],
        before["completionRetry"]["fingerprint"]
    );
    let paused = fixture.check(&changed, "receipt").await;
    assert_eq!(paused.status, "paused");
    assert!(
        !serde_json::to_string(&paused)
            .unwrap()
            .contains("hidden-output")
    );
    let saved = fixture.saved().await;
    assert!(!saved["checkResults"].to_string().contains("hidden-output"));
    assert_eq!(saved["completionRetry"].as_object().unwrap().len(), 2);
    assert!(fixture.reviewer.requests.lock().unwrap().is_empty());
}
